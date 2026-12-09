//! Native module behind the `pipe_audit` Python package.
//!
//! Every function returns JSON text that the Python wrapper decodes, which
//! keeps this layer thin and independent of PyO3's object API.

use pipa::audit_logging::JsonlLogger;
use pipa::contract::{Executor, run_contract_validation};
use pipa::logs::{FileStatus, VerifyOptions, verify_logs_with};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use serde_json::json;

fn results_json(results: &[pipa::validate::RuleResult]) -> serde_json::Value {
    json!(results
        .iter()
        .map(|r| json!({"column": r.column, "rule": r.rule, "result": r.result, "details": r.details}))
        .collect::<Vec<_>>())
}

/// Check contract TOML against spec v1; JSON list of problems.
#[pyfunction]
fn check_contract(toml_text: &str) -> PyResult<String> {
    let errors = pipa::spec::check_str(toml_text).map_err(PyValueError::new_err)?;
    Ok(serde_json::to_string(&errors).expect("serializes"))
}

/// The spec v1 JSON Schema, as JSON text.
#[pyfunction]
fn json_schema() -> String {
    pipa::spec::json_schema().to_string()
}

/// Validate data bytes (`csv` or `parquet`) against contract TOML.
#[pyfunction]
fn validate_bytes(py: Python<'_>, data: &[u8], extension: &str, contract_toml: &str) -> PyResult<String> {
    let data = data.to_vec();
    let (ext, contract) = (extension.to_string(), contract_toml.to_string());
    let results = py
        .detach(move || pipa::validate::validate_bytes(&data, &ext, &contract))
        .map_err(PyValueError::new_err)?;
    Ok(results_json(&results).to_string())
}

/// Run `contracts/<name>.toml` end to end from the working directory:
/// fetch, validate, route, and write the audit log.
#[pyfunction]
fn run_contract(py: Python<'_>, name: &str, user: &str, host: &str) -> PyResult<String> {
    let (name, executor) = (
        name.to_string(),
        Executor { user: user.to_string(), host: host.to_string() },
    );
    py.detach(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        let logger = JsonlLogger::default();
        let (outcome, _msg) = rt
            .block_on(run_contract_validation(&logger, &name, &executor, false))
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        Ok(json!({
            "passed": outcome.passed,
            "pass_count": outcome.pass_count,
            "fail_count": outcome.fail_count,
            "results": results_json(&outcome.results),
        })
        .to_string())
    })
}

/// Verify the audit logs in `logs/` against the sealed ledger.
#[pyfunction]
#[pyo3(signature = (date=None, vkeys=Vec::new(), anchor=None))]
fn verify_logs(date: Option<String>, vkeys: Vec<String>, anchor: Option<String>) -> String {
    let opts = VerifyOptions { vkeys, anchor: anchor.map(Into::into) };
    let (v, _msg) = verify_logs_with(&JsonlLogger::default(), date.as_deref(), &opts);
    let files: Vec<_> = v
        .files
        .iter()
        .map(|f| {
            let status = match f.status {
                FileStatus::Verified => "verified",
                FileStatus::Mismatched => "mismatched",
                FileStatus::Missing => "missing",
                FileStatus::Malformed => "malformed",
                FileStatus::Unsealed => "unsealed",
            };
            json!({"filename": f.filename, "status": status})
        })
        .collect();
    json!({
        "valid": v.valid,
        "verified": v.verified,
        "mismatched": v.mismatched,
        "missing": v.missing,
        "unsealed": v.unsealed,
        "files": files,
        "error": v.error,
    })
    .to_string()
}

/// The ledger verifier key (vkey) of the configured signing key.
#[pyfunction]
fn verifier_key() -> PyResult<String> {
    pipa::ledger_keys::verifier_key().map_err(PyRuntimeError::new_err)
}

/// Scaffold a project in the working directory, as `pipa init`.
#[pyfunction]
fn init_project() -> PyResult<String> {
    pipa::init::init_project().map_err(|e| PyRuntimeError::new_err(e.to_string()))
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("SPEC_VERSION", pipa::spec::SPEC_VERSION)?;
    m.add("RULES_JSON", pipa::spec::RULES_JSON)?;
    m.add_function(wrap_pyfunction!(check_contract, m)?)?;
    m.add_function(wrap_pyfunction!(json_schema, m)?)?;
    m.add_function(wrap_pyfunction!(validate_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(run_contract, m)?)?;
    m.add_function(wrap_pyfunction!(verify_logs, m)?)?;
    m.add_function(wrap_pyfunction!(verifier_key, m)?)?;
    m.add_function(wrap_pyfunction!(init_project, m)?)?;
    Ok(())
}
