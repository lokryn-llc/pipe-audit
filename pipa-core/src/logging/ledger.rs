//! Encrypted hash ledger.
//!
//! The ledger is an AES-256-GCM encrypted list of `<timestamp> <filename> <sha256>`
//! lines, one per sealed audit log. It lives next to the logs it seals
//! (`<logs_dir>/hash_ledger.enc`); the key lives in `config/ledger.key`.
//!
//! Sealing rules, chosen so that sealing cannot launder tampering:
//! - A ledger is started (empty, "genesis") only while there is nothing to
//!   seal yet: by `pipa init`, or by the first write into a fresh log
//!   directory. If the ledger later goes missing, nothing is sealed and
//!   verification keeps reporting the logs as unsealed, instead of silently
//!   starting a new ledger over whatever is on disk.
//! - A log dated on or before the newest sealed log is never sealed late:
//!   a backdated file that appears after the fact stays unsealed.
//! - Ledger writes go to a temp file and are renamed into place, so a crash
//!   or a concurrent reader never sees a half-written ledger.
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use chrono::Utc;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

const LEDGER_FILE: &str = "hash_ledger.enc";
const NONCE_LEN: usize = 12;

/// Why the ledger could not be read or written.
#[derive(Debug)]
pub enum LedgerError {
    /// `config/ledger.key` does not exist.
    MissingKey(PathBuf),
    /// The key file is not 32 bytes.
    BadKey(usize),
    /// The ledger is too short, or does not decrypt with the key
    /// (corrupted, truncated, or encrypted with another key).
    Corrupt(&'static str),
    Io(std::io::Error),
}

impl fmt::Display for LedgerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LedgerError::MissingKey(p) => write!(f, "ledger key not found at {}", p.display()),
            LedgerError::BadKey(n) => write!(f, "ledger key must be 32 bytes, found {n}"),
            LedgerError::Corrupt(why) => write!(f, "ledger is unreadable: {why}"),
            LedgerError::Io(e) => write!(f, "ledger I/O error: {e}"),
        }
    }
}

impl std::error::Error for LedgerError {}

impl From<std::io::Error> for LedgerError {
    fn from(e: std::io::Error) -> Self {
        LedgerError::Io(e)
    }
}

/// One parsed ledger line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntry {
    pub sealed_at: String,
    pub filename: String,
    pub sha256: String,
}

/// Split ledger plaintext into entries and malformed lines.
pub fn parse_ledger(plaintext: &[u8]) -> (Vec<LedgerEntry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut malformed = Vec::new();
    for line in String::from_utf8_lossy(plaintext).lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() == 3 {
            entries.push(LedgerEntry {
                sealed_at: parts[0].to_string(),
                filename: parts[1].to_string(),
                sha256: parts[2].to_string(),
            });
        } else {
            malformed.push(line.to_string());
        }
    }
    (entries, malformed)
}

fn local_config_dir() -> PathBuf {
    PathBuf::from("config")
}

fn ledger_key_path() -> PathBuf {
    local_config_dir().join("ledger.key")
}

/// Path of the ledger that seals the logs in `logs_dir`.
pub fn ledger_path_in(logs_dir: &Path) -> PathBuf {
    logs_dir.join(LEDGER_FILE)
}

/// Ensure the ledger key exists, creating it securely if missing.
/// - 32 random bytes (AES‑256 key)
/// - Stored with 0600 permissions on Unix
/// - On Windows: stored with default ACLs; tighten with Windows APIs if stricter isolation is required.
pub fn ensure_ledger_key_exists() {
    let key_path = ledger_key_path();
    if !key_path.exists() {
        fs::create_dir_all(key_path.parent().unwrap()).expect("cannot create key directory");
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        fs::write(&key_path, key).expect("cannot write ledger key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&key_path).unwrap().permissions();
            perms.set_mode(0o600);
            fs::set_permissions(&key_path, perms).unwrap();
        }
    }
}

/// Write an empty (genesis) ledger for `logs_dir` if none exists yet.
///
/// Called by `pipa init`, so that a ledger that later disappears can be told
/// apart from one that was never created.
pub fn ensure_genesis_ledger(logs_dir: &Path) -> Result<(), LedgerError> {
    if ledger_path_in(logs_dir).exists() {
        return Ok(());
    }
    fs::create_dir_all(logs_dir)?;
    write_ledger_in(logs_dir, b"")
}

fn load_ledger_key() -> Result<Key<Aes256Gcm>, LedgerError> {
    let path = ledger_key_path();
    let key_bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(LedgerError::MissingKey(path));
        }
        Err(e) => return Err(e.into()),
    };
    if key_bytes.len() != 32 {
        return Err(LedgerError::BadKey(key_bytes.len()));
    }
    Ok(*Key::<Aes256Gcm>::from_slice(&key_bytes))
}

/// Compute SHA‑256 hash of a file (used for sealing logs)
pub fn compute_sha256(path: &PathBuf) -> String {
    try_compute_sha256(path).expect("cannot hash log file")
}

fn try_compute_sha256(path: &Path) -> std::io::Result<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Decrypt the ledger for `logs_dir`. `Ok(None)` means no ledger file exists.
pub fn try_read_ledger_in(logs_dir: &Path) -> Result<Option<Vec<u8>>, LedgerError> {
    let path = ledger_path_in(logs_dir);
    let data = match fs::read(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if data.len() < NONCE_LEN {
        return Err(LedgerError::Corrupt("shorter than its nonce"));
    }
    let (nonce_bytes, ciphertext) = data.split_at(NONCE_LEN);
    let cipher = Aes256Gcm::new(&load_ledger_key()?);
    cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
        .map(Some)
        .map_err(|_| LedgerError::Corrupt("decryption failed (tampered, truncated, or wrong key)"))
}

/// Encrypt and atomically replace the ledger for `logs_dir`.
fn write_ledger_in(logs_dir: &Path, plaintext: &[u8]) -> Result<(), LedgerError> {
    let cipher = Aes256Gcm::new(&load_ledger_key()?);
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
        .map_err(|_| LedgerError::Corrupt("encryption failed"))?;

    let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);

    let final_path = ledger_path_in(logs_dir);
    let tmp_path = logs_dir.join(format!(
        ".{LEDGER_FILE}.{}.{:x}.tmp",
        std::process::id(),
        rand::thread_rng().next_u64()
    ));
    fs::write(&tmp_path, out)?;
    if let Err(e) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }
    Ok(())
}

/// Returns true for files that the ledger is responsible for sealing
/// (`audit-YYYY-MM-DD.jsonl`).
pub fn audit_log_date(filename: &str) -> Option<&str> {
    let date = filename.strip_prefix("audit-")?.strip_suffix(".jsonl")?;
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    Some(date)
}

fn has_sealable_logs(logs_dir: &Path, today: &str) -> std::io::Result<bool> {
    if !logs_dir.exists() {
        return Ok(false);
    }
    for entry in fs::read_dir(logs_dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if path.is_file() && audit_log_date(name).is_some_and(|d| d < today) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Seal every audit log in `logs_dir` that is older than `today` and not yet
/// in the ledger, subject to the rules in the module docs. Returns the
/// filenames that were sealed.
pub fn try_seal_unsealed_logs(logs_dir: &Path, today: &str) -> Result<Vec<String>, LedgerError> {
    let plaintext = match try_read_ledger_in(logs_dir)? {
        Some(p) => p,
        None => {
            if has_sealable_logs(logs_dir, today)? {
                // Older logs but no ledger: the ledger was removed (or never set
                // up). Starting a fresh one would seal whatever is on disk now,
                // tampered or not, so leave them unsealed for verify to flag.
                return Err(LedgerError::Corrupt(
                    "ledger file is missing; refusing to start a new one over existing logs \
                     (run `pipa init` to start a new ledger deliberately)",
                ));
            }
            // A fresh log directory: start the ledger now.
            ensure_ledger_key_exists();
            ensure_genesis_ledger(logs_dir)?;
            return Ok(Vec::new());
        }
    };

    let (entries, _) = parse_ledger(&plaintext);
    let newest_sealed = entries
        .iter()
        .filter_map(|e| audit_log_date(&e.filename))
        .max()
        .map(str::to_string);

    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(logs_dir)? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(date) = audit_log_date(fname) else {
            continue;
        };
        if date >= today {
            continue; // still open (or dated in the future)
        }
        if entries.iter().any(|e| e.filename == fname) {
            continue;
        }
        if newest_sealed
            .as_deref()
            .is_some_and(|newest| date <= newest)
        {
            continue; // backdated: leave it for verification to flag
        }
        candidates.push((fname.to_string(), path));
    }
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    candidates.sort();

    let mut ledger = plaintext;
    let mut sealed = Vec::new();
    for (fname, path) in candidates {
        let hash = try_compute_sha256(&path)?;
        let line = format!("{} {} {}\n", Utc::now().to_rfc3339(), fname, hash);
        ledger.extend_from_slice(line.as_bytes());
        sealed.push(fname);
    }
    write_ledger_in(logs_dir, &ledger)?;
    Ok(sealed)
}

/// Seal unsealed logs, warning on stderr instead of failing the caller.
///
/// Logging an event must not crash a validation run, so ledger problems are
/// reported here and surfaced by `pipa logs verify`.
pub fn seal_unsealed_logs(logs_dir: &PathBuf, today: &str) {
    if let Err(e) = try_seal_unsealed_logs(logs_dir, today) {
        eprintln!("⚠️  Audit logs were not sealed: {e}. Run `pipa logs verify` for details.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_log_date_accepts_only_real_daily_logs() {
        assert_eq!(audit_log_date("audit-2025-01-31.jsonl"), Some("2025-01-31"));
        assert_eq!(audit_log_date("audit-2025-02-30.jsonl"), None);
        assert_eq!(audit_log_date("audit-latest.jsonl"), None);
        assert_eq!(audit_log_date("hash_ledger.enc"), None);
        assert_eq!(audit_log_date("xaudit-2025-01-01.jsonl"), None);
        assert_eq!(audit_log_date("audit-2025-01-01.jsonl.bak"), None);
    }

    #[test]
    fn parse_ledger_matches_whole_filenames_and_flags_malformed_lines() {
        let text = b"t audit-2025-01-01.jsonl aa\n\nbroken\nt audit-2025-01-02.jsonl bb extra\n";
        let (entries, malformed) = parse_ledger(text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].filename, "audit-2025-01-01.jsonl");
        assert_eq!(malformed.len(), 2);
    }
}
