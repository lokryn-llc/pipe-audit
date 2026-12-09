//! Runs the shared spec v1 conformance suite in `spec/v1/conformance/`.
//!
//! Each case directory holds `contract.toml`, an optional `data.csv` and
//! `expected.json`. `expected.json` is either `{"errors": [...]}`, checked
//! against the spec checker, or `{"results": [...]}`, checked against the
//! validation engine on `data.csv`. The Python package runs the same cases.

use super::spec::{SpecError, check};
use crate::contracts::parse_contract_str;
use crate::drivers::get_driver;
use crate::engine::validation::validate_dataframe;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize, PartialEq)]
struct ExpectedError {
    code: String,
    path: String,
    #[serde(default)]
    suggestion: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct ExpectedResult {
    column: String,
    rule: String,
    result: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    errors: Option<Vec<ExpectedError>>,
    results: Option<Vec<ExpectedResult>>,
}

fn cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("spec/v1/conformance");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("conformance dir")
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(dirs.len() >= 20, "conformance suite looks truncated");
    dirs
}

fn run_case(dir: &Path) -> Result<(), String> {
    let toml_text = std::fs::read_to_string(dir.join("contract.toml")).unwrap();
    let expected: Expected =
        serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap())
            .map_err(|e| format!("expected.json: {e}"))?;

    if let Some(want) = expected.errors {
        let doc: toml::Value = toml::from_str(&toml_text).map_err(|e| e.to_string())?;
        let got: Vec<ExpectedError> = check(&doc)
            .into_iter()
            .map(
                |SpecError {
                     code,
                     path,
                     suggestion,
                     ..
                 }| ExpectedError {
                    code,
                    path,
                    suggestion,
                },
            )
            .collect();
        if got != want {
            return Err(format!("errors\n  want {want:?}\n  got  {got:?}"));
        }
        // A contract with no spec errors must also deserialize.
        if want.is_empty() {
            parse_contract_str(&toml_text)?;
        } else if parse_contract_str(&toml_text).is_ok() {
            return Err("contract with spec errors was accepted by the loader".into());
        }
    }

    if let Some(want) = expected.results {
        let contracts = parse_contract_str(&toml_text)?;
        let data = std::fs::read(dir.join("data.csv")).map_err(|e| e.to_string())?;
        let df = get_driver("csv")
            .unwrap()
            .load(&data)
            .map_err(|e| e.to_string())?;
        let got: Vec<ExpectedResult> = validate_dataframe(&df, &contracts)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| ExpectedResult {
                column: r.column,
                rule: r.rule,
                result: r.result,
            })
            .collect();
        if got != want {
            let diff: Vec<String> = want
                .iter()
                .zip(got.iter())
                .filter(|(w, g)| w != g)
                .map(|(w, g)| format!("want {w:?} got {g:?}"))
                .collect();
            return Err(format!(
                "results (want {} got {})\n  {}",
                want.len(),
                got.len(),
                diff.join("\n  ")
            ));
        }
    }
    Ok(())
}

#[test]
fn conformance_suite() {
    let failures: Vec<String> = cases()
        .iter()
        .filter_map(|d| {
            run_case(d)
                .err()
                .map(|e| format!("{}: {}", d.file_name().unwrap().to_string_lossy(), e))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn checked_in_json_schema_is_current() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("spec/v1/contract.schema.json");
    let on_disk: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        on_disk,
        super::spec::json_schema(),
        "run `pipa contract schema > pipa-core/spec/v1/contract.schema.json`"
    );
}
