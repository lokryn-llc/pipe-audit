use pipa::audit_logging::JsonlLogger;
use pipa::logs::{migrate_ledger, verify_logs_with, FileStatus, VerifyOptions};

/// Verify log integrity for a given date or for all logs.
///
/// Delegates to `pipa::logs::verify_logs(date)`, which performs
/// the actual verification of log files. Prints the engine's
/// summary message, then iterates over each file and displays
/// its verification status with a symbol and label.
///
/// Called from `main.rs` when the user runs:
/// ```bash
/// pipa logs verify --date YYYY-MM-DD
/// pipa logs verify --all
/// ```
pub async fn verify(date: Option<&str>, _all: bool, vkeys: Vec<String>, anchor: Option<String>) {
    // Run verification via engine API
    let logger = JsonlLogger::default();
    let opts = VerifyOptions {
        vkeys,
        anchor: anchor.map(std::path::PathBuf::from),
    };
    let (verification, message) = verify_logs_with(&logger, date, &opts);

    // Print engine-provided summary message
    println!("{}", message);
    if let Some(err) = &verification.error {
        eprintln!("❌ {}", err);
    }

    // Print per-file verification results
    for file in &verification.files {
        let (symbol, status_str) = match file.status {
            FileStatus::Verified => ("✅", "verified"),
            FileStatus::Mismatched => ("❌", "mismatched"),
            FileStatus::Missing => ("❓", "missing"),
            FileStatus::Malformed => ("⚠️", "malformed"),
            FileStatus::Unsealed => ("🕒", "unsealed"),
        };

        println!("{} {} {}", symbol, file.filename, status_str);
    }

    // Exit nonzero when anything is off, so `pipa logs verify` can gate CI
    // and scheduled integrity checks.
    if !verification.valid {
        std::process::exit(1);
    }
}

/// Convert a format-0 ledger to format 1 (`pipa logs migrate`).
pub fn migrate() {
    let logger = JsonlLogger::default();
    let (result, message) = migrate_ledger(&logger);
    println!("{}", message);
    match result {
        Ok(n) => println!("✅ Migrated {n} sealed log(s) to ledger format 1"),
        Err(e) => {
            eprintln!("❌ {e}");
            std::process::exit(1);
        }
    }
}

/// Print the ledger verifier key (`pipa logs vkey`).
pub fn vkey() {
    match pipa::ledger_keys::verifier_key() {
        Ok(k) => println!("{k}"),
        Err(e) => {
            eprintln!("❌ {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_status_verified_symbol() {
        let status = FileStatus::Verified;
        let (symbol, status_str) = match status {
            FileStatus::Verified => ("✅", "verified"),
            FileStatus::Mismatched => ("❌", "mismatched"),
            FileStatus::Missing => ("❓", "missing"),
            FileStatus::Malformed => ("⚠️", "malformed"),
            FileStatus::Unsealed => ("🕒", "unsealed"),
        };

        assert_eq!(symbol, "✅");
        assert_eq!(status_str, "verified");
    }

    #[test]
    fn test_file_status_mismatched_symbol() {
        let status = FileStatus::Mismatched;
        let (symbol, status_str) = match status {
            FileStatus::Verified => ("✅", "verified"),
            FileStatus::Mismatched => ("❌", "mismatched"),
            FileStatus::Missing => ("❓", "missing"),
            FileStatus::Malformed => ("⚠️", "malformed"),
            FileStatus::Unsealed => ("🕒", "unsealed"),
        };

        assert_eq!(symbol, "❌");
        assert_eq!(status_str, "mismatched");
    }

    #[test]
    fn test_file_status_missing_symbol() {
        let status = FileStatus::Missing;
        let (symbol, status_str) = match status {
            FileStatus::Verified => ("✅", "verified"),
            FileStatus::Mismatched => ("❌", "mismatched"),
            FileStatus::Missing => ("❓", "missing"),
            FileStatus::Malformed => ("⚠️", "malformed"),
            FileStatus::Unsealed => ("🕒", "unsealed"),
        };

        assert_eq!(symbol, "❓");
        assert_eq!(status_str, "missing");
    }

    #[test]
    fn test_file_status_malformed_symbol() {
        let status = FileStatus::Malformed;
        let (symbol, status_str) = match status {
            FileStatus::Verified => ("✅", "verified"),
            FileStatus::Mismatched => ("❌", "mismatched"),
            FileStatus::Missing => ("❓", "missing"),
            FileStatus::Malformed => ("⚠️", "malformed"),
            FileStatus::Unsealed => ("🕒", "unsealed"),
        };

        assert_eq!(symbol, "⚠️");
        assert_eq!(status_str, "malformed");
    }

    #[test]
    fn test_file_status_unsealed_symbol() {
        let status = FileStatus::Unsealed;
        let (symbol, status_str) = match status {
            FileStatus::Verified => ("✅", "verified"),
            FileStatus::Mismatched => ("❌", "mismatched"),
            FileStatus::Missing => ("❓", "missing"),
            FileStatus::Malformed => ("⚠️", "malformed"),
            FileStatus::Unsealed => ("🕒", "unsealed"),
        };

        assert_eq!(symbol, "🕒");
        assert_eq!(status_str, "unsealed");
    }
}
