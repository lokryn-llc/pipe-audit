//! The sealing ledger, on Lokryn ledger format 1.
//!
//! Each daily audit log (`audit-YYYY-MM-DD.jsonl`) is sealed once its day is
//! over: its SHA-256 is appended as a record to `<logs_dir>/ledger.jsonl`,
//! records are hash-chained (`record_hash = SHA-256(0x00 || prev || content)`),
//! and the RFC 9162 Merkle root over all records is published as an Ed25519
//! signed C2SP checkpoint in `<logs_dir>/checkpoint`. The format is shared
//! with the `merkle-tree` repository (see `crate::ledger`).
//!
//! Keys:
//! - Signing key (skey, `PRIVATE+KEY+…`): `PIPA_LEDGER_KEY`, else
//!   `config/ledger.skey` (created by `pipa init`; keep it off the log host
//!   in production).
//! - Trusted verifier keys (vkey): `PIPA_LEDGER_VKEY` (one or more,
//!   comma-separated), else `config/ledger.vkey`.
//!
//! Anchor: when `PIPA_LEDGER_ANCHOR` names a directory (ideally on storage
//! the log host cannot rewrite, such as an S3 Object Lock bucket mount),
//! every new checkpoint is also written there as `<size>.note`, never
//! overwritten. Verification then checks the ledger still extends the
//! newest anchored checkpoint, which catches rollback and rewritten history
//! even by someone holding the signing key.
//!
//! Sealing rules, chosen so that sealing cannot launder tampering:
//! - A ledger is started (empty, "genesis") only while there is nothing to
//!   seal yet. If the ledger later goes missing, nothing is sealed.
//! - A log dated on or before the newest sealed log is never sealed late.
//! - Sealing holds an exclusive lock and verifies the existing ledger first;
//!   files are written to a temp file and renamed into place.
use crate::ledger::note::{Checkpoint, Signer, Verifier, open_checkpoint};
use crate::ledger::tree::{GENESIS, Hash, record_hash, root};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use chrono::Utc;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

const LEDGER_FILE: &str = "ledger.jsonl";
const CHECKPOINT_FILE: &str = "checkpoint";
const LOCK_FILE: &str = ".ledger.lock";
const LEGACY_LEDGER_FILE: &str = "hash_ledger.enc";
const CONTENT_TAG: &str = "pipe-audit/seal/1";

/// Why the ledger could not be read, trusted or written.
#[derive(Debug)]
pub enum LedgerError {
    /// No signing key in `PIPA_LEDGER_KEY` or at this path.
    MissingKey(PathBuf),
    /// A key could not be parsed.
    BadKey(String),
    /// No trusted verifier key is configured.
    NoVerifierKey,
    /// The ledger or checkpoint is damaged, or they disagree.
    Corrupt(String),
    /// The checkpoint signature does not verify with a trusted key.
    Untrusted(String),
    /// The ledger no longer extends a checkpoint it once published.
    Rollback(String),
    /// A format-0 encrypted ledger is present; run `pipa logs migrate`.
    Legacy,
    Io(std::io::Error),
}

impl fmt::Display for LedgerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LedgerError::MissingKey(p) => write!(
                f,
                "ledger signing key not found (set PIPA_LEDGER_KEY or create {})",
                p.display()
            ),
            LedgerError::BadKey(why) => write!(f, "ledger key is invalid: {why}"),
            LedgerError::NoVerifierKey => write!(
                f,
                "no trusted verifier key (set PIPA_LEDGER_VKEY or create config/ledger.vkey)"
            ),
            LedgerError::Corrupt(why) => write!(f, "ledger is unreadable: {why}"),
            LedgerError::Untrusted(why) => write!(f, "ledger checkpoint is not trusted: {why}"),
            LedgerError::Rollback(why) => write!(f, "ledger was rolled back or rewritten: {why}"),
            LedgerError::Legacy => write!(
                f,
                "found a format-0 ledger (hash_ledger.enc); run `pipa logs migrate` to convert it"
            ),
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

/// One sealed log, as listed by [`parse_ledger`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntry {
    pub sealed_at: String,
    pub filename: String,
    pub sha256: String,
}

/// One line of `ledger.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Record {
    sealed_at: String,
    file: String,
    sha256: String,
    prev_hash: String,
    record_hash: String,
}

/// Unambiguous record content: each field length-prefixed (u32, big-endian).
fn content(sealed_at: &str, file: &str, sha256: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for field in [CONTENT_TAG, sealed_at, file, sha256] {
        out.extend_from_slice(&(field.len() as u32).to_be_bytes());
        out.extend_from_slice(field.as_bytes());
    }
    out
}

impl Record {
    fn new(prev: &Hash, sealed_at: String, file: String, sha256: String) -> Self {
        let rh = record_hash(prev, &content(&sealed_at, &file, &sha256));
        Record {
            sealed_at,
            file,
            sha256,
            prev_hash: hex::encode(prev),
            record_hash: hex::encode(rh),
        }
    }
}

/// Split a sealed-log listing (`<sealed_at> <filename> <sha256>` per line)
/// into entries and malformed lines.
pub fn parse_ledger(listing: &[u8]) -> (Vec<LedgerEntry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut malformed = Vec::new();
    for line in String::from_utf8_lossy(listing).lines() {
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

// ---------------------------------------------------------------------------
// Keys and configuration
// ---------------------------------------------------------------------------

fn config_dir() -> PathBuf {
    PathBuf::from("config")
}

fn skey_path() -> PathBuf {
    config_dir().join("ledger.skey")
}

fn vkey_path() -> PathBuf {
    config_dir().join("ledger.vkey")
}

fn legacy_key_path() -> PathBuf {
    config_dir().join("ledger.key")
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// The log's origin (and key name) for a newly generated key.
fn default_origin() -> String {
    if let Some(o) = env_nonempty("PIPA_LEDGER_ORIGIN") {
        return o.trim().to_string();
    }
    let host: String = hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .unwrap_or_else(|| "localhost".into())
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '+')
        .collect();
    format!(
        "lokryn.com/pipe-audit/{}/logs",
        if host.is_empty() { "localhost" } else { &host }
    )
}

/// Load the signing key from `PIPA_LEDGER_KEY`, else `config/ledger.skey`.
pub fn load_signer() -> Result<Signer, LedgerError> {
    let skey = match env_nonempty("PIPA_LEDGER_KEY") {
        Some(k) => k,
        None => match fs::read_to_string(skey_path()) {
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(LedgerError::MissingKey(skey_path()));
            }
            Err(e) => return Err(e.into()),
        },
    };
    Signer::from_skey(&skey).map_err(|e| LedgerError::BadKey(e.to_string()))
}

/// Trusted verifier keys from `PIPA_LEDGER_VKEY`, else `config/ledger.vkey`.
pub fn configured_vkeys() -> Result<Vec<String>, LedgerError> {
    let text = match env_nonempty("PIPA_LEDGER_VKEY") {
        Some(v) => v,
        None => match fs::read_to_string(vkey_path()) {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        },
    };
    Ok(text
        .split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

/// The anchor directory from `PIPA_LEDGER_ANCHOR`, if set.
pub fn configured_anchor() -> Option<PathBuf> {
    env_nonempty("PIPA_LEDGER_ANCHOR").map(|p| PathBuf::from(p.trim()))
}

fn parse_vkeys(vkeys: &[String]) -> Result<Vec<Verifier>, LedgerError> {
    if vkeys.is_empty() {
        return Err(LedgerError::NoVerifierKey);
    }
    vkeys
        .iter()
        .map(|k| Verifier::from_vkey(k).map_err(|e| LedgerError::BadKey(e.to_string())))
        .collect()
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Make sure a signing key is available and its verifier key is recorded.
///
/// With `PIPA_LEDGER_KEY` set, nothing is generated. Otherwise a new Ed25519
/// key is written to `config/ledger.skey` (0600 on Unix) if missing.
/// `config/ledger.vkey` is written if missing.
pub fn ensure_ledger_key_exists() {
    if let Err(e) = try_ensure_ledger_key_exists() {
        eprintln!("⚠️  Could not set up the ledger key: {e}");
    }
}

fn try_ensure_ledger_key_exists() -> Result<(), LedgerError> {
    let signer = match load_signer() {
        Ok(s) => s,
        Err(LedgerError::MissingKey(_)) => {
            let s = Signer::generate(&default_origin())
                .map_err(|e| LedgerError::BadKey(e.to_string()))?;
            write_private(&skey_path(), &format!("{}\n", s.signer_key()))?;
            s
        }
        Err(e) => return Err(e),
    };
    if !vkey_path().exists() {
        fs::create_dir_all(config_dir())?;
        fs::write(vkey_path(), format!("{}\n", signer.verifier_key()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// Path of the ledger that seals the logs in `logs_dir`.
pub fn ledger_path_in(logs_dir: &Path) -> PathBuf {
    logs_dir.join(LEDGER_FILE)
}

fn checkpoint_path_in(logs_dir: &Path) -> PathBuf {
    logs_dir.join(CHECKPOINT_FILE)
}

/// Write `bytes` to `path` via a temp file in the same directory and rename.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(
        ".{name}.{}.{:x}.tmp",
        std::process::id(),
        rand::thread_rng().next_u64()
    ));
    fs::write(&tmp, bytes)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Hold the ledger lock for `logs_dir` until the returned file is dropped.
fn lock(logs_dir: &Path) -> Result<File, LedgerError> {
    fs::create_dir_all(logs_dir)?;
    let f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(logs_dir.join(LOCK_FILE))?;
    f.lock()?;
    Ok(f)
}

/// Compute SHA-256 hash of a file (used for sealing logs).
pub fn compute_sha256(path: &PathBuf) -> String {
    try_compute_sha256(path).expect("cannot hash log file")
}

fn try_compute_sha256(path: &Path) -> std::io::Result<String> {
    let mut reader = BufReader::new(File::open(path)?);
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

// ---------------------------------------------------------------------------
// Reading and verifying
// ---------------------------------------------------------------------------

/// A ledger whose chain, signature and anchor have all been checked.
#[derive(Debug)]
struct Verified {
    records: Vec<Record>,
    leaves: Vec<Hash>,
}

fn parse_records(text: &str) -> Result<(Vec<Record>, Vec<Hash>), LedgerError> {
    let mut records = Vec::new();
    let mut leaves = Vec::new();
    let mut prev = GENESIS;
    for (i, line) in text.lines().enumerate() {
        if line.is_empty() {
            return Err(LedgerError::Corrupt(format!("line {} is empty", i + 1)));
        }
        let r: Record = serde_json::from_str(line)
            .map_err(|_| LedgerError::Corrupt(format!("line {} is not a ledger record", i + 1)))?;
        let expect = Record::new(&prev, r.sealed_at.clone(), r.file.clone(), r.sha256.clone());
        if r != expect {
            return Err(LedgerError::Corrupt(format!(
                "record {} ({}) does not match the hash chain",
                i, r.file
            )));
        }
        prev = record_hash(&prev, &content(&r.sealed_at, &r.file, &r.sha256));
        leaves.push(prev);
        records.push(r);
    }
    Ok((records, leaves))
}

/// Highest-size checkpoint in `anchor`, verified with `verifiers`.
fn newest_anchored(
    anchor: &Path,
    verifiers: &[Verifier],
) -> Result<Option<Checkpoint>, LedgerError> {
    let entries = match fs::read_dir(anchor) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut best: Option<Checkpoint> = None;
    for entry in entries {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("note") {
            continue;
        }
        let note = fs::read_to_string(&path)?;
        let cp = open_checkpoint(&note, verifiers).map_err(|e| {
            LedgerError::Untrusted(format!("anchored checkpoint {}: {e}", path.display()))
        })?;
        if best.as_ref().is_none_or(|b| cp.size > b.size) {
            best = Some(cp);
        }
    }
    Ok(best)
}

fn check_against_anchor(
    anchor: &Path,
    verifiers: &[Verifier],
    leaves: &[Hash],
) -> Result<(), LedgerError> {
    let Some(anchored) = newest_anchored(anchor, verifiers)? else {
        return Ok(());
    };
    let n = leaves.len() as u64;
    if anchored.size > n {
        return Err(LedgerError::Rollback(format!(
            "the anchor holds a checkpoint at size {} but the ledger has {} records",
            anchored.size, n
        )));
    }
    if root(&leaves[..anchored.size as usize]) != anchored.root {
        return Err(LedgerError::Rollback(format!(
            "the first {} records differ from the anchored checkpoint",
            anchored.size
        )));
    }
    Ok(())
}

/// Read and fully verify the ledger. `Ok(None)` means there is no ledger.
fn read_verified(
    logs_dir: &Path,
    verifiers: &[Verifier],
    anchor: Option<&Path>,
) -> Result<Option<Verified>, LedgerError> {
    let text = match fs::read(ledger_path_in(logs_dir)) {
        Ok(b) => {
            String::from_utf8(b).map_err(|_| LedgerError::Corrupt("ledger is not UTF-8".into()))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if logs_dir.join(LEGACY_LEDGER_FILE).exists() {
                return Err(LedgerError::Legacy);
            }
            if checkpoint_path_in(logs_dir).exists() {
                return Err(LedgerError::Corrupt(
                    "ledger.jsonl is missing but its signed checkpoint is present".into(),
                ));
            }
            return Ok(None);
        }
        Err(e) => return Err(e.into()),
    };
    let (records, leaves) = parse_records(&text)?;

    let note = match fs::read_to_string(checkpoint_path_in(logs_dir)) {
        Ok(n) => n,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(LedgerError::Corrupt("signed checkpoint is missing".into()));
        }
        Err(e) => return Err(e.into()),
    };
    let cp = open_checkpoint(&note, verifiers).map_err(|e| LedgerError::Untrusted(e.0))?;
    let n = leaves.len() as u64;
    if cp.size > n {
        return Err(LedgerError::Rollback(format!(
            "the signed checkpoint covers {} records but the ledger has {}",
            cp.size, n
        )));
    }
    if cp.size < n {
        return Err(LedgerError::Corrupt(format!(
            "records {}..{} are not covered by the signed checkpoint",
            cp.size, n
        )));
    }
    if root(&leaves) != cp.root {
        return Err(LedgerError::Corrupt(
            "records do not match the signed checkpoint".into(),
        ));
    }
    if let Some(anchor) = anchor {
        check_against_anchor(anchor, verifiers, &leaves)?;
    }
    Ok(Some(Verified { records, leaves }))
}

/// Options for reading the ledger during verification.
#[derive(Debug, Clone, Default)]
pub struct VerifyOptions {
    /// Trusted vkeys; empty means use [`configured_vkeys`].
    pub vkeys: Vec<String>,
    /// Anchor directory; `None` means use [`configured_anchor`].
    pub anchor: Option<PathBuf>,
}

/// Verify the ledger for `logs_dir` and return its sealed-log listing
/// (`<sealed_at> <filename> <sha256>` per line). `Ok(None)` means no ledger.
pub fn try_read_ledger_in(
    logs_dir: &Path,
    opts: &VerifyOptions,
) -> Result<Option<Vec<u8>>, LedgerError> {
    let nothing_here = !ledger_path_in(logs_dir).exists()
        && !checkpoint_path_in(logs_dir).exists()
        && !logs_dir.join(LEGACY_LEDGER_FILE).exists();
    if nothing_here {
        return Ok(None);
    }
    let vkeys = if opts.vkeys.is_empty() {
        configured_vkeys()?
    } else {
        opts.vkeys.clone()
    };
    let verifiers = parse_vkeys(&vkeys)?;
    let anchor = opts.anchor.clone().or_else(configured_anchor);
    Ok(
        read_verified(logs_dir, &verifiers, anchor.as_deref())?.map(|v| {
            let mut listing = String::new();
            for r in v.records {
                listing.push_str(&format!("{} {} {}\n", r.sealed_at, r.file, r.sha256));
            }
            listing.into_bytes()
        }),
    )
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

fn publish(
    logs_dir: &Path,
    signer: &Signer,
    records: &[Record],
    leaves: &[Hash],
    anchor: Option<&Path>,
) -> Result<(), LedgerError> {
    let mut text = String::new();
    for r in records {
        text.push_str(&serde_json::to_string(r).expect("record serializes"));
        text.push('\n');
    }
    let cp = Checkpoint {
        origin: signer.name.clone(),
        size: leaves.len() as u64,
        root: root(leaves),
    };
    let note = signer.sign(&cp);
    write_atomic(&ledger_path_in(logs_dir), text.as_bytes())?;
    write_atomic(&checkpoint_path_in(logs_dir), note.as_bytes())?;
    if let Some(anchor) = anchor {
        fs::create_dir_all(anchor)?;
        let path = anchor.join(format!("{}.note", cp.size));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => std::io::Write::write_all(&mut f, note.as_bytes())?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let existing = fs::read_to_string(&path)?;
                let same = open_checkpoint(
                    &existing,
                    &[Verifier::from_vkey(&signer.verifier_key())
                        .map_err(|e| LedgerError::BadKey(e.0))?],
                )
                .is_ok_and(|c| c == cp);
                if !same {
                    return Err(LedgerError::Rollback(format!(
                        "the anchor already holds a different checkpoint at size {}",
                        cp.size
                    )));
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Write an empty (genesis) ledger for `logs_dir` if none exists yet.
pub fn ensure_genesis_ledger(logs_dir: &Path) -> Result<(), LedgerError> {
    let _lock = lock(logs_dir)?;
    if ledger_path_in(logs_dir).exists() {
        return Ok(());
    }
    if logs_dir.join(LEGACY_LEDGER_FILE).exists() {
        return Err(LedgerError::Legacy);
    }
    let signer = load_signer()?;
    publish(logs_dir, &signer, &[], &[], configured_anchor().as_deref())
}

/// Returns the date of a file the ledger is responsible for sealing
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
    if !logs_dir.exists() {
        return Ok(Vec::new());
    }
    let _lock = lock(logs_dir)?;
    let fresh = !ledger_path_in(logs_dir).exists()
        && !checkpoint_path_in(logs_dir).exists()
        && !logs_dir.join(LEGACY_LEDGER_FILE).exists()
        && !has_sealable_logs(logs_dir, today)?;
    if fresh {
        // A fresh log directory: set up the key if needed and start the ledger.
        try_ensure_ledger_key_exists()?;
    }
    let signer = load_signer()?;
    let own = [Verifier::from_vkey(&signer.verifier_key()).map_err(|e| LedgerError::BadKey(e.0))?];
    let anchor = configured_anchor();

    let Some(Verified {
        mut records,
        mut leaves,
    }) = read_verified(logs_dir, &own, anchor.as_deref())?
    else {
        if has_sealable_logs(logs_dir, today)? {
            // Older logs but no ledger: the ledger was removed (or never set
            // up). Starting a fresh one would seal whatever is on disk now,
            // tampered or not, so leave them unsealed for verify to flag.
            return Err(LedgerError::Corrupt(
                "ledger file is missing; refusing to start a new one over existing logs \
                 (run `pipa init` in a new logs directory to start over deliberately)"
                    .into(),
            ));
        }
        publish(logs_dir, &signer, &[], &[], anchor.as_deref())?;
        return Ok(Vec::new());
    };

    let newest_sealed = records
        .iter()
        .filter_map(|r| audit_log_date(&r.file))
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
        if records.iter().any(|r| r.file == fname) {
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

    let mut sealed = Vec::new();
    for (fname, path) in candidates {
        let sha = try_compute_sha256(&path)?;
        let prev = leaves.last().copied().unwrap_or(GENESIS);
        let r = Record::new(&prev, Utc::now().to_rfc3339(), fname.clone(), sha);
        leaves.push(record_hash(
            &prev,
            &content(&r.sealed_at, &r.file, &r.sha256),
        ));
        records.push(r);
        sealed.push(fname);
    }
    publish(logs_dir, &signer, &records, &leaves, anchor.as_deref())?;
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

// ---------------------------------------------------------------------------
// Migration from format 0
// ---------------------------------------------------------------------------

/// Convert a format-0 ledger (`hash_ledger.enc`, AES-GCM with
/// `config/ledger.key`) into a format-1 ledger. Entries keep their original
/// seal time and hash; the old file is renamed to `hash_ledger.enc.migrated`.
/// Returns the number of entries imported.
pub fn migrate_legacy_ledger(logs_dir: &Path) -> Result<usize, LedgerError> {
    let _lock = lock(logs_dir)?;
    let key_bytes = fs::read(legacy_key_path()).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => LedgerError::MissingKey(legacy_key_path()),
        _ => e.into(),
    })?;
    migrate_with(
        logs_dir,
        &key_bytes,
        &load_signer()?,
        configured_anchor().as_deref(),
    )
}

fn migrate_with(
    logs_dir: &Path,
    key_bytes: &[u8],
    signer: &Signer,
    anchor: Option<&Path>,
) -> Result<usize, LedgerError> {
    if ledger_path_in(logs_dir).exists() {
        return Err(LedgerError::Corrupt(
            "a format-1 ledger already exists; nothing to migrate".into(),
        ));
    }
    let legacy = logs_dir.join(LEGACY_LEDGER_FILE);
    let data = fs::read(&legacy)?;
    if key_bytes.len() != 32 {
        return Err(LedgerError::BadKey(format!(
            "format-0 key must be 32 bytes, found {}",
            key_bytes.len()
        )));
    }
    if data.len() < 12 {
        return Err(LedgerError::Corrupt(
            "format-0 ledger is shorter than its nonce".into(),
        ));
    }
    let (nonce, ciphertext) = data.split_at(12);
    let plaintext = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key_bytes))
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| LedgerError::Corrupt("format-0 ledger does not decrypt".into()))?;
    let (entries, malformed) = parse_ledger(&plaintext);
    if !malformed.is_empty() {
        return Err(LedgerError::Corrupt(format!(
            "format-0 ledger has {} malformed line(s)",
            malformed.len()
        )));
    }

    let mut records = Vec::new();
    let mut leaves = Vec::new();
    for e in entries {
        let prev = leaves.last().copied().unwrap_or(GENESIS);
        let r = Record::new(&prev, e.sealed_at, e.filename, e.sha256);
        leaves.push(record_hash(
            &prev,
            &content(&r.sealed_at, &r.file, &r.sha256),
        ));
        records.push(r);
    }
    publish(logs_dir, signer, &records, &leaves, anchor)?;
    fs::rename(
        &legacy,
        logs_dir.join(format!("{LEGACY_LEDGER_FILE}.migrated")),
    )?;
    Ok(records.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_log_date_accepts_only_real_daily_logs() {
        assert_eq!(audit_log_date("audit-2025-01-31.jsonl"), Some("2025-01-31"));
        assert_eq!(audit_log_date("audit-2025-02-30.jsonl"), None);
        assert_eq!(audit_log_date("audit-latest.jsonl"), None);
        assert_eq!(audit_log_date("ledger.jsonl"), None);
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

    #[test]
    fn content_is_length_prefixed() {
        // A separator inside a field cannot collide with another split.
        assert_ne!(content("a b", "c", "d"), content("a", "b c", "d"));
        assert_eq!(
            &content("t", "f", "h")[..4],
            &(CONTENT_TAG.len() as u32).to_be_bytes()
        );
    }

    fn signer() -> Signer {
        Signer::from_seed("lokryn.com/pipe-audit/test", &[7u8; 32]).unwrap()
    }

    fn sealed_dir(n: usize) -> (tempfile::TempDir, Signer, Vec<Record>, Vec<Hash>) {
        let dir = tempfile::TempDir::new().unwrap();
        let s = signer();
        let mut records = Vec::new();
        let mut leaves = Vec::new();
        for i in 0..n {
            let prev = leaves.last().copied().unwrap_or(GENESIS);
            let r = Record::new(
                &prev,
                format!("t{i}"),
                format!("audit-2025-01-{:02}.jsonl", i + 1),
                "ab".into(),
            );
            leaves.push(record_hash(
                &prev,
                &content(&r.sealed_at, &r.file, &r.sha256),
            ));
            records.push(r);
        }
        publish(dir.path(), &s, &records, &leaves, None).unwrap();
        (dir, s, records, leaves)
    }

    fn vk(s: &Signer) -> Vec<Verifier> {
        vec![Verifier::from_vkey(&s.verifier_key()).unwrap()]
    }

    #[test]
    fn published_ledger_verifies() {
        let (dir, s, records, _) = sealed_dir(3);
        let v = read_verified(dir.path(), &vk(&s), None).unwrap().unwrap();
        assert_eq!(v.records, records);
    }

    #[test]
    fn edited_record_breaks_the_chain() {
        let (dir, s, _, _) = sealed_dir(3);
        let p = ledger_path_in(dir.path());
        let text = fs::read_to_string(&p)
            .unwrap()
            .replacen("\"ab\"", "\"cd\"", 1);
        fs::write(&p, text).unwrap();
        let e = read_verified(dir.path(), &vk(&s), None).unwrap_err();
        assert!(e.to_string().contains("hash chain"), "{e}");
    }

    #[test]
    fn rechained_ledger_without_the_key_fails_the_signature() {
        let (dir, s, mut records, _) = sealed_dir(3);
        records.pop();
        let leaves: Vec<Hash> = records
            .iter()
            .map(|r| crate::ledger::vectors::h(&r.record_hash))
            .collect();
        let other = Signer::from_seed("lokryn.com/pipe-audit/test", &[9u8; 32]).unwrap();
        publish(dir.path(), &other, &records, &leaves, None).unwrap();
        let e = read_verified(dir.path(), &vk(&s), None).unwrap_err();
        assert!(matches!(e, LedgerError::Untrusted(_)), "{e}");
    }

    #[test]
    fn truncated_ledger_with_old_checkpoint_is_a_rollback() {
        let (dir, s, _, _) = sealed_dir(3);
        let p = ledger_path_in(dir.path());
        let text = fs::read_to_string(&p).unwrap();
        let first_two: String = text.lines().take(2).map(|l| format!("{l}\n")).collect();
        fs::write(&p, first_two).unwrap();
        let e = read_verified(dir.path(), &vk(&s), None).unwrap_err();
        assert!(matches!(e, LedgerError::Rollback(_)), "{e}");
    }

    #[test]
    fn anchor_catches_a_validly_signed_rollback() {
        let anchor = tempfile::TempDir::new().unwrap();
        let (dir, s, records, leaves) = sealed_dir(3);
        publish(dir.path(), &s, &records, &leaves, Some(anchor.path())).unwrap();
        // Key holder rolls back to 2 records and re-signs.
        publish(dir.path(), &s, &records[..2], &leaves[..2], None).unwrap();
        assert!(read_verified(dir.path(), &vk(&s), None).is_ok());
        let e = read_verified(dir.path(), &vk(&s), Some(anchor.path())).unwrap_err();
        assert!(matches!(e, LedgerError::Rollback(_)), "{e}");
        // ...and cannot anchor a different checkpoint at an anchored size.
        let mut forked = records.clone();
        forked[2] = Record::new(&leaves[1], "x".into(), records[2].file.clone(), "ff".into());
        let mut fl = leaves.clone();
        fl[2] = crate::ledger::vectors::h(&forked[2].record_hash);
        let e = publish(dir.path(), &s, &forked, &fl, Some(anchor.path())).unwrap_err();
        assert!(matches!(e, LedgerError::Rollback(_)), "{e}");
    }

    #[test]
    fn migrates_a_format_0_ledger() {
        let dir = tempfile::TempDir::new().unwrap();
        let key = [3u8; 32];
        let plain = b"2025-01-01T00:00:00Z audit-2025-01-01.jsonl aa\n2025-01-02T00:00:00Z audit-2025-01-02.jsonl bb\n";
        let nonce = [1u8; 12];
        let ct = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key))
            .encrypt(Nonce::from_slice(&nonce), &plain[..])
            .unwrap();
        fs::write(
            dir.path().join(LEGACY_LEDGER_FILE),
            [&nonce[..], &ct[..]].concat(),
        )
        .unwrap();
        let s = signer();

        assert!(matches!(
            read_verified(dir.path(), &vk(&s), None),
            Err(LedgerError::Legacy)
        ));
        assert!(migrate_with(dir.path(), &[0u8; 32], &s, None).is_err());
        assert_eq!(migrate_with(dir.path(), &key, &s, None).unwrap(), 2);

        let v = read_verified(dir.path(), &vk(&s), None).unwrap().unwrap();
        assert_eq!(v.records[1].file, "audit-2025-01-02.jsonl");
        assert_eq!(v.records[1].sha256, "bb");
        assert!(!dir.path().join(LEGACY_LEDGER_FILE).exists());
        assert!(migrate_with(dir.path(), &key, &s, None).is_err());
    }
}
