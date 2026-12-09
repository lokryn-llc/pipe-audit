//! # Pipa
//!
//! Public API surface for the Pipa data quality engine.
//!
//! This crate is primarily used via the CLI, but the same functionality
//! is available programmatically through the modules below.
//!
//! Internals (engine, connectors, movement, validators, etc.) are kept private
//! so they can evolve without breaking consumers.

// --- Internal modules (not re-exported directly) ---
// These are the building blocks of the engine. They remain private
// so their APIs can change without breaking downstream users.
mod connectors;
mod contracts;
mod drivers;
mod engine;
/// Lokryn ledger format 1: record hashes, RFC 9162 tree and proofs, and
/// C2SP signed checkpoints. Shared with the `merkle-tree` package.
pub mod ledger;
mod logging;
mod movement;
mod profiles;
mod validators;

// -----------------------------
// Public API surface
// -----------------------------
//
// Each public submodule below re-exports a curated set of types and
// functions from the internal engine. This creates a stable, branded
// API for consumers (CLI or programmatic) while insulating them from
// internal refactors.

/// Contract management: list, validate, show, and run contracts.
///
/// Exposes contract-related types and functions from `engine::contracts`.
/// Also re-exports the `Executor` type from logging for contract execution context.
pub mod contract {
    pub use crate::engine::contracts::{
        ContractInfo, ContractList, ContractValidation, ValidationOutcome, get_contract,
        list_contracts, run_contract_validation, validate_contract,
    };
    pub use crate::logging::schema::Executor;
}

/// Profile management: list and test profiles.
///
/// Provides access to profile definitions and testing utilities.
/// Profiles are typically used to parameterize contract runs.
pub mod profile {
    pub use crate::engine::profiles::{
        ProfileList, ProfileTestResult, list_profiles, test_profile,
    };
}

/// Run data validation against contracts.
///
/// Thin wrapper that exposes the core validation runner directly.
/// Useful for programmatic invocation without going through CLI.
pub mod run {
    pub use crate::engine::contracts::run_contract_validation;
}

/// Log management: verify log integrity.
///
/// Surfaces log verification and integrity checking.
/// Includes cryptographic verification of log chains.
pub mod logs {
    pub use crate::engine::logs::{LogVerification, migrate_ledger, verify_logs, verify_logs_with};
    pub use crate::logging::ledger::VerifyOptions;
    pub use crate::logging::verify::FileStatus;
}

/// System health checks.
///
/// Provides system-level diagnostics (e.g., environment, connectors).
/// Useful for pre-flight checks before running validations.
pub mod health {
    pub use crate::engine::system::{HealthStatus, check_system_health, run_health_check};
}

/// Initialize project scaffolding.
///
/// Exposes project initialization helpers (e.g., creating config files,
/// setting up directories). Typically used by `pipa init`.
pub mod init {
    pub use crate::engine::init::init_project;
}

/// Logging infrastructure: pluggable audit logging.
///
/// Provides the `AuditLogger` trait and implementations for different backends.
/// Consumers can use the built-in JSONL logger or implement their own.
pub mod audit_logging {
    pub use crate::logging::{AuditLogger, JsonlLogger, NoOpLogger};
    pub use crate::logging::schema::{AuditLogEntry, Contract, Target, RuleResult, Executor, ProcessSummary};
}

/// Contract spec v1: strict checking and the JSON Schema.
///
/// `check_str` reports every unknown key, unknown or misplaced rule, wrong
/// type and out-of-range value in a contract, with "did you mean"
/// suggestions. `json_schema` returns the same rules as JSON Schema for
/// editors.
pub mod spec {
    pub use crate::contracts::spec::{RULES_JSON, SPEC_VERSION, SpecError, check, json_schema};

    /// Parse TOML text and check it against spec v1.
    ///
    /// Returns `Err` only when the text is not valid TOML.
    pub fn check_str(toml_text: &str) -> Result<Vec<SpecError>, String> {
        let doc: toml::Value = toml::from_str(toml_text).map_err(|e| e.to_string())?;
        Ok(check(&doc))
    }
}

/// The ledger signing and verifier keys of the current project.
pub mod ledger_keys {
    /// The verifier key (vkey) of the configured signing key.
    pub fn verifier_key() -> Result<String, String> {
        crate::logging::ledger::load_signer()
            .map(|s| s.verifier_key())
            .map_err(|e| e.to_string())
    }
}

/// Validate data in memory against contract text, with no I/O, logging or
/// routing. The building block for the Python bindings and for embedding.
pub mod validate {
    pub use crate::logging::schema::RuleResult;

    /// Strictly parse `contract_toml`, load `data` with the driver for
    /// `extension` (`csv` or `parquet`), and return one result per rule.
    pub fn validate_bytes(
        data: &[u8],
        extension: &str,
        contract_toml: &str,
    ) -> Result<Vec<RuleResult>, String> {
        let contracts = crate::contracts::schema::parse_contract_str(contract_toml)?;
        let driver = crate::drivers::get_driver(extension).map_err(|e| e.to_string())?;
        let df = driver.load(data).map_err(|e| e.to_string())?;
        crate::engine::validation::validate_dataframe(&df, &contracts).map_err(|e| e.to_string())
    }
}
