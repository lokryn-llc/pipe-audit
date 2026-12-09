//! Ledger sealing + verification
//!
//! - Sealing: decrypt ledger, append hashes for unsealed logs, re-encrypt.
//! - Verification: decrypt ledger, recompute hashes, compare with stored.
//!
//! This ensures logs are tamper-evident: once sealed, any modification
//! or deletion will be detected by verification.
use chrono::{NaiveDate, Utc};
use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::fs;

use crate::logging::ledger::{
    VerifyOptions, audit_log_date, compute_sha256, parse_ledger, try_read_ledger_in,
};

/// Result of verifying a single log file
pub struct FileVerification {
    pub filename: String,
    pub status: FileStatus,
    pub stored_hash: Option<String>,   // hash recorded in ledger
    pub computed_hash: Option<String>, // hash recomputed from file
}

/// Possible verification outcomes for a file
pub enum FileStatus {
    Verified,   // file exists and hash matches ledger
    Mismatched, // file exists but hash differs from ledger
    Missing,    // file referenced in ledger but missing on disk
    Malformed,  // ledger entry malformed (not enough fields)
    Unsealed,   // file exists but not present in ledger
}

/// Aggregated summary across all files checked
pub struct VerificationSummary {
    pub verified: usize,
    pub mismatched: usize,
    pub missing: usize,
    pub malformed: usize,
    pub unsealed: usize,
    pub files: Vec<FileVerification>, // per-file results
    /// Set when verification could not be carried out as asked (unreadable
    /// ledger, invalid date). A summary with an error is never valid.
    pub error: Option<String>,
}

impl VerificationSummary {
    fn new() -> Self {
        VerificationSummary {
            verified: 0,
            mismatched: 0,
            missing: 0,
            malformed: 0,
            unsealed: 0,
            files: Vec::new(),
            error: None,
        }
    }
}

/// Returns true for files that the ledger is responsible for sealing
/// (`audit-YYYY-MM-DD.jsonl`). Other files in `logs/`, such as the encrypted
/// ledger itself, are not audit logs and must not be reported as unsealed.
fn is_audit_log(filename: &str) -> bool {
    audit_log_date(filename).is_some()
}

/// Verify all sealed logs in the encrypted ledger
pub fn verify_all(opts: &VerifyOptions) -> VerificationSummary {
    let today = Utc::now().format("%Y-%m-%d").to_string();
    verify_all_at(Path::new("logs"), &today, opts)
}

/// Verify every audit log in `logs_dir`, reading its ledger from disk.
///
/// An unreadable ledger (corrupted, wrong key, key missing) is reported in
/// `error`, and every log is then listed as unsealed.
pub fn verify_all_at(logs_dir: &Path, today: &str, opts: &VerifyOptions) -> VerificationSummary {
    match try_read_ledger_in(logs_dir, opts) {
        Ok(ledger) => verify_all_in(logs_dir, &ledger.unwrap_or_default(), today),
        Err(e) => {
            let mut summary = verify_all_in(logs_dir, b"", today);
            summary.error = Some(e.to_string());
            summary
        }
    }
}

/// Verify every audit log in `logs_dir` against a decrypted ledger.
///
/// Today's log is still being appended to and is only sealed once the day
/// rolls over, so it is skipped rather than reported as unsealed.
pub fn verify_all_in(logs_dir: &Path, ledger_plaintext: &[u8], today: &str) -> VerificationSummary {
    let mut summary = VerificationSummary::new();
    let active_log = format!("audit-{}.jsonl", today);

    // 1. Read all sealed files from the ledger into a HashMap for quick lookups.
    // The map will store: filename -> stored_hash
    let mut sealed_files: HashMap<String, String> = HashMap::new();
    let (entries, malformed) = parse_ledger(ledger_plaintext);
    for line in malformed {
        summary.malformed += 1;
        summary.files.push(FileVerification {
            filename: line,
            status: FileStatus::Malformed,
            stored_hash: None,
            computed_hash: None,
        });
    }
    for entry in entries {
        sealed_files.insert(entry.filename, entry.sha256);
    }

    // 2. If the logs directory doesn't exist, we can't find any files.
    // Any files in the ledger at this point must be missing.
    if !logs_dir.exists() {
        for (filename, stored_hash) in sealed_files {
            summary.missing += 1;
            summary.files.push(FileVerification {
                filename,
                status: FileStatus::Missing,
                stored_hash: Some(stored_hash),
                computed_hash: None,
            });
        }
        return summary;
    }

    // 3. Iterate through all log files on disk.
    for entry in fs::read_dir(logs_dir).expect("cannot read logs dir") {
        let path = entry.expect("bad dir entry").path();
        if path.is_file() {
            let filename = path.file_name().unwrap().to_string_lossy().to_string();
            if !is_audit_log(&filename) {
                continue;
            }

            // Check if this file was in our ledger map.
            if let Some(stored_hash) = sealed_files.get(&filename) {
                // The file is sealed. Now, verify the hash.
                let computed_hash = compute_sha256(&path);
                if *stored_hash == computed_hash {
                    summary.verified += 1;
                    summary.files.push(FileVerification {
                        filename: filename.clone(),
                        status: FileStatus::Verified,
                        stored_hash: Some(stored_hash.clone()),
                        computed_hash: Some(computed_hash),
                    });
                } else {
                    summary.mismatched += 1;
                    summary.files.push(FileVerification {
                        filename: filename.clone(),
                        status: FileStatus::Mismatched,
                        stored_hash: Some(stored_hash.clone()),
                        computed_hash: Some(computed_hash),
                    });
                }
                // Remove the file from the map since we've processed it.
                sealed_files.remove(&filename);
            } else if filename == active_log {
                // Today's log is still open; it gets sealed once the day rolls over.
                continue;
            } else {
                // The file exists on disk but was not in the ledger. It's unsealed.
                summary.unsealed += 1;
                summary.files.push(FileVerification {
                    filename,
                    status: FileStatus::Unsealed,
                    stored_hash: None,
                    computed_hash: Some(compute_sha256(&path)), // Still useful to compute hash
                });
            }
        }
    }

    // 4. Any files left in our map were in the ledger but not found on disk.
    // These are missing files.
    for (filename, stored_hash) in sealed_files {
        summary.missing += 1;
        summary.files.push(FileVerification {
            filename,
            status: FileStatus::Missing,
            stored_hash: Some(stored_hash),
            computed_hash: None,
        });
    }

    summary
}
/// Verify logs for a specific date (YYYY-MM-DD). Defaults to yesterday if None.
pub fn verify_date(date: Option<&str>, opts: &VerifyOptions) -> VerificationSummary {
    let target_date = match date {
        Some(d) => d.to_string(),
        None => (Utc::now().date_naive() - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string(),
    };
    let logs_dir = Path::new("logs");
    match try_read_ledger_in(logs_dir, opts) {
        Ok(ledger) => verify_date_in(logs_dir, &ledger.unwrap_or_default(), &target_date),
        Err(e) => {
            let mut summary = verify_date_in(logs_dir, b"", &target_date);
            summary.error = Some(e.to_string());
            summary
        }
    }
}

/// Verify the audit log for `date` in `logs_dir` against a decrypted ledger.
///
/// A day with neither a log nor a ledger entry had no activity and verifies
/// as empty. An invalid date is an error, not an empty success.
pub fn verify_date_in(logs_dir: &Path, ledger_plaintext: &[u8], date: &str) -> VerificationSummary {
    let mut summary = VerificationSummary::new();

    let target_date = match NaiveDate::parse_from_str(date, "%Y-%m-%d") {
        Ok(d) => d.format("%Y-%m-%d").to_string(),
        Err(_) => {
            summary.error = Some(format!("invalid date '{date}', expected YYYY-MM-DD"));
            return summary;
        }
    };

    let log_filename = format!("audit-{}.jsonl", target_date);
    let log_path: PathBuf = logs_dir.join(&log_filename);

    let (entries, _) = parse_ledger(ledger_plaintext);
    let stored_hash = entries
        .iter()
        .rev()
        .find(|e| e.filename == log_filename)
        .map(|e| e.sha256.clone());

    match (log_path.exists(), stored_hash) {
        (false, None) => {}
        (false, Some(stored)) => {
            summary.missing += 1;
            summary.files.push(FileVerification {
                filename: log_filename,
                status: FileStatus::Missing,
                stored_hash: Some(stored),
                computed_hash: None,
            });
        }
        (true, None) => {
            let today = Utc::now().format("%Y-%m-%d").to_string();
            if target_date != today {
                summary.unsealed += 1;
                summary.files.push(FileVerification {
                    filename: log_filename,
                    status: FileStatus::Unsealed,
                    stored_hash: None,
                    computed_hash: Some(compute_sha256(&log_path)),
                });
            }
        }
        (true, Some(stored)) => {
            let computed = compute_sha256(&log_path);
            let status = if stored == computed {
                summary.verified += 1;
                FileStatus::Verified
            } else {
                summary.mismatched += 1;
                FileStatus::Mismatched
            };
            summary.files.push(FileVerification {
                filename: log_filename,
                status,
                stored_hash: Some(stored),
                computed_hash: Some(computed),
            });
        }
    }

    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        fs::write(&p, body).unwrap();
        compute_sha256(&p)
    }

    #[test]
    fn sealed_logs_verify_and_non_audit_files_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let h = write(dir.path(), "audit-2025-01-01.jsonl", "{\"a\":1}\n");
        write(dir.path(), "hash_ledger.enc", "ciphertext");
        write(dir.path(), "audit-2025-01-03.jsonl", "today, still open");
        let ledger = format!("2025-01-02T00:00:00Z audit-2025-01-01.jsonl {h}\n");

        let s = verify_all_in(dir.path(), ledger.as_bytes(), "2025-01-03");
        assert_eq!(s.verified, 1);
        assert_eq!(s.unsealed, 0, "ledger file and the active log must not count as unsealed");
        assert_eq!(s.mismatched + s.missing + s.malformed, 0);
    }

    #[test]
    fn detects_tampered_missing_unsealed_and_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let h = write(dir.path(), "audit-2025-01-01.jsonl", "original\n");
        write(dir.path(), "audit-2025-01-01.jsonl", "tampered\n");
        write(dir.path(), "audit-2025-01-02.jsonl", "never sealed\n");
        let ledger = format!(
            "t audit-2025-01-01.jsonl {h}\nt audit-2024-12-31.jsonl deadbeef\nbroken-line\n"
        );

        let s = verify_all_in(dir.path(), ledger.as_bytes(), "2025-01-05");
        assert_eq!(s.mismatched, 1);
        assert_eq!(s.missing, 1);
        assert_eq!(s.unsealed, 1);
        assert_eq!(s.malformed, 1);
        assert_eq!(s.verified, 0);
    }

    #[test]
    fn missing_logs_dir_reports_every_sealed_file_missing() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("nope");
        let s = verify_all_in(&gone, b"t audit-2025-01-01.jsonl abc\n", "2025-01-05");
        assert_eq!(s.missing, 1);
    }

    mod properties {
        //! Model-based property tests: build a random set of sealed daily logs,
        //! apply a random mix of tampering, and check that the verifier's
        //! counts match exactly what was done.
        use super::*;
        use proptest::prelude::*;

        #[derive(Debug, Clone)]
        enum Fate {
            Intact,
            Modified(Vec<u8>),
            Deleted,
        }

        fn fate() -> impl Strategy<Value = Fate> {
            prop_oneof![
                3 => Just(Fate::Intact),
                1 => proptest::collection::vec(any::<u8>(), 0..64).prop_map(Fate::Modified),
                1 => Just(Fate::Deleted),
            ]
        }

        fn day(i: usize) -> String {
            (NaiveDate::from_ymd_opt(2025, 1, 1).unwrap() + chrono::Duration::days(i as i64))
                .format("%Y-%m-%d")
                .to_string()
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(128))]

            #[test]
            fn verify_counts_match_the_tampering_applied(
                logs in proptest::collection::vec(
                    (proptest::collection::vec(any::<u8>(), 0..256), fate()), 0..12),
                unsealed in 0usize..4,
                malformed in proptest::collection::vec("[a-z]{1,8}( [a-z]{1,8})?", 0..3),
            ) {
                let dir = tempfile::tempdir().unwrap();
                let mut ledger = String::new();
                let (mut ok, mut mismatched, mut missing) = (0, 0, 0);

                for (i, (body, fate)) in logs.iter().enumerate() {
                    let name = format!("audit-{}.jsonl", day(i));
                    let path = dir.path().join(&name);
                    fs::write(&path, body).unwrap();
                    ledger.push_str(&format!("t {name} {}\n", compute_sha256(&path)));
                    match fate {
                        Fate::Intact => ok += 1,
                        Fate::Modified(new) => {
                            fs::write(&path, new).unwrap();
                            if new == body { ok += 1 } else { mismatched += 1 }
                        }
                        Fate::Deleted => {
                            fs::remove_file(&path).unwrap();
                            missing += 1;
                        }
                    }
                }
                for j in 0..unsealed {
                    let name = format!("audit-{}.jsonl", day(100 + j));
                    fs::write(dir.path().join(name), b"never sealed").unwrap();
                }
                for line in &malformed {
                    ledger.push_str(line);
                    ledger.push('\n');
                }

                let s = verify_all_in(dir.path(), ledger.as_bytes(), "2030-01-01");
                prop_assert_eq!(s.verified, ok);
                prop_assert_eq!(s.mismatched, mismatched);
                prop_assert_eq!(s.missing, missing);
                prop_assert_eq!(s.unsealed, unsealed);
                prop_assert_eq!(s.malformed, malformed.len());
                prop_assert_eq!(s.files.len(), ok + mismatched + missing + unsealed + malformed.len());
                prop_assert!(s.error.is_none());
            }

            #[test]
            fn any_single_byte_change_to_a_sealed_log_is_detected(
                body in proptest::collection::vec(any::<u8>(), 1..512),
                pos in any::<prop::sample::Index>(),
                flip in 1u8..=255,
            ) {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("audit-2025-01-01.jsonl");
                fs::write(&path, &body).unwrap();
                let ledger = format!("t audit-2025-01-01.jsonl {}\n", compute_sha256(&path));

                let mut tampered = body.clone();
                let i = pos.index(tampered.len());
                tampered[i] ^= flip;
                fs::write(&path, &tampered).unwrap();

                let all = verify_all_in(dir.path(), ledger.as_bytes(), "2030-01-01");
                prop_assert_eq!(all.mismatched, 1);
                let one = verify_date_in(dir.path(), ledger.as_bytes(), "2025-01-01");
                prop_assert_eq!(one.mismatched, 1);
            }

            #[test]
            fn verify_date_agrees_with_verify_all(
                logs in proptest::collection::vec(
                    (proptest::collection::vec(any::<u8>(), 0..64), fate()), 1..8),
                pick in any::<prop::sample::Index>(),
            ) {
                let dir = tempfile::tempdir().unwrap();
                let mut ledger = String::new();
                for (i, (body, fate)) in logs.iter().enumerate() {
                    let name = format!("audit-{}.jsonl", day(i));
                    let path = dir.path().join(&name);
                    fs::write(&path, body).unwrap();
                    ledger.push_str(&format!("t {name} {}\n", compute_sha256(&path)));
                    match fate {
                        Fate::Intact => {}
                        Fate::Modified(new) => fs::write(&path, new).unwrap(),
                        Fate::Deleted => fs::remove_file(&path).unwrap(),
                    }
                }
                let i = pick.index(logs.len());
                let name = format!("audit-{}.jsonl", day(i));
                let all = verify_all_in(dir.path(), ledger.as_bytes(), "2030-01-01");
                let from_all = all.files.iter().find(|f| f.filename == name).map(|f| status_name(&f.status));
                let one = verify_date_in(dir.path(), ledger.as_bytes(), &day(i));
                let from_one = one.files.first().map(|f| status_name(&f.status));
                prop_assert_eq!(from_all, from_one);
            }

            #[test]
            fn ledger_parsing_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
                let dir = tempfile::tempdir().unwrap();
                let _ = verify_all_in(dir.path(), &bytes, "2030-01-01");
                let _ = verify_date_in(dir.path(), &bytes, "2025-01-01");
            }

            #[test]
            fn verify_date_never_panics_on_arbitrary_input(date in ".{0,24}") {
                let dir = tempfile::tempdir().unwrap();
                let s = verify_date_in(dir.path(), b"", &date);
                if NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_err() {
                    prop_assert!(s.error.is_some());
                }
            }
        }

        fn status_name(s: &FileStatus) -> &'static str {
            match s {
                FileStatus::Verified => "verified",
                FileStatus::Mismatched => "mismatched",
                FileStatus::Missing => "missing",
                FileStatus::Malformed => "malformed",
                FileStatus::Unsealed => "unsealed",
            }
        }
    }
}
