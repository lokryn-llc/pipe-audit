//! Log verification functions for the engine

use crate::engine::log_action;
use crate::logging::AuditLogger;
use crate::logging::ledger::VerifyOptions;
use crate::logging::verify::{FileVerification, verify_all, verify_date};

/// Result of log verification
pub struct LogVerification {
    pub valid: bool,
    pub verified: usize,
    pub mismatched: usize,
    pub missing: usize,
    pub malformed: usize,
    pub unsealed: usize,
    pub files: Vec<FileVerification>,
    /// Why verification could not be carried out, if it could not.
    pub error: Option<String>,
}

/// Verify logs for a specific date or all logs
pub fn verify_logs<L: AuditLogger>(logger: &L, date: Option<&str>) -> (LogVerification, String) {
    verify_logs_with(logger, date, &VerifyOptions::default())
}

/// Verify logs with explicit trusted keys and anchor.
///
/// Empty `opts.vkeys` falls back to `PIPA_LEDGER_VKEY` / `config/ledger.vkey`;
/// no `opts.anchor` falls back to `PIPA_LEDGER_ANCHOR`.
pub fn verify_logs_with<L: AuditLogger>(
    logger: &L,
    date: Option<&str>,
    opts: &VerifyOptions,
) -> (LogVerification, String) {
    let summary = if let Some(date) = date {
        verify_date(Some(date), opts)
    } else {
        verify_all(opts)
    };

    let all_valid = summary.error.is_none()
        && summary.mismatched == 0
        && summary.missing == 0
        && summary.malformed == 0
        && summary.unsealed == 0;

    let mut details = format!(
        "valid={}, verified={}, mismatched={}, missing={}, malformed={}, unsealed={}",
        all_valid,
        summary.verified,
        summary.mismatched,
        summary.missing,
        summary.malformed,
        summary.unsealed
    );
    if let Some(err) = &summary.error {
        details.push_str(&format!(", error={err}"));
    }

    let message = log_action(logger, "logs_verified", Some(&details), None, None, None);

    (
        LogVerification {
            valid: all_valid,
            verified: summary.verified,
            mismatched: summary.mismatched,
            missing: summary.missing,
            malformed: summary.malformed,
            unsealed: summary.unsealed,
            files: summary.files,
            error: summary.error,
        },
        message,
    )
}

/// Convert a format-0 ledger (`hash_ledger.enc`) in `logs/` to format 1.
/// Returns the number of sealed logs carried over.
pub fn migrate_ledger<L: AuditLogger>(logger: &L) -> (Result<usize, String>, String) {
    let result = crate::logging::ledger::migrate_legacy_ledger(std::path::Path::new("logs"))
        .map_err(|e| e.to_string());
    let details = match &result {
        Ok(n) => format!("migrated={n}"),
        Err(e) => format!("error={e}"),
    };
    let message = log_action(logger, "ledger_migrated", Some(&details), None, None, None);
    (result, message)
}
