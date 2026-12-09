use serde::Deserialize;
use std::path::Path;

use crate::logging::error::ValidationError;

use super::{column::ColumnContracts, compound::CompoundUnique, file::FileContracts};

/// High-level metadata about a contract.
///
/// - `name` and `version` identify the contract.
/// - `tags` can be used for grouping or filtering, but are currently unused.
#[derive(Debug, Deserialize)]
pub struct Contract {
    pub name: String,
    pub version: String,
    /// Contract spec version. Omitted means 1.
    #[allow(dead_code)]
    #[serde(default)]
    pub spec: Option<i64>,
    #[allow(dead_code)]
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Input source definition for a contract.
///
/// - `type`: connector type (e.g., "s3", "local").
/// - `location`: path/URI to the data.
/// - `profile`: optional profile name for credentials/config.
#[derive(Debug, Deserialize)]
pub struct Source {
    #[serde(rename = "type")]
    pub r#type: String,
    pub location: Option<String>,
    pub profile: Option<String>,
}

/// Output destination definition.
///
/// Similar to `Source`, but may include a `format` override
/// (e.g., force output as CSV even if input was Parquet).
#[derive(Debug, Deserialize, Clone)]
pub struct Destination {
    #[serde(rename = "type")]
    pub r#type: String,
    pub location: Option<String>,
    pub profile: Option<String>,
    pub format: Option<String>,
}

/// Quarantine sink definition.
///
/// Used to redirect invalid rows/files. Mirrors `Destination`
/// but semantically distinct.
#[derive(Debug, Deserialize, Clone)]
pub struct Quarantine {
    #[serde(rename = "type")]
    pub r#type: String,
    pub location: Option<String>,
    pub profile: Option<String>,
    pub format: Option<String>,
}

/// The full schema contract definition.
///
/// This is the top-level structure deserialized from a TOML file.
/// It aggregates all contract components:
/// - `contract`: metadata
/// - `file`: file-level rules
/// - `columns`: column-level rules
/// - `compound_unique`: multi-column uniqueness rules
/// - `source`, `destination`, `quarantine`: I/O configuration
#[derive(Debug, Deserialize)]
pub struct SchemaContracts {
    pub contract: Contract,
    pub file: Option<FileContracts>,
    #[serde(default)]
    pub columns: Vec<ColumnContracts>,
    pub compound_unique: Option<Vec<CompoundUnique>>,
    pub source: Option<Source>,
    pub destination: Option<Destination>,
    pub quarantine: Option<Quarantine>,
}

/// Load the TOML contract file that matches the data filename.
///
/// - Derives the contract filename from the data file stem.
/// - Reads `contracts/{stem}.toml`.
/// - Returns an error if the file is missing or is not a valid contract, so a
///   single bad contract cannot abort a `run --all` batch.
///
/// Example:
/// ```ignore
/// let schema = load_contract_for_file(Path::new("people.csv"));
/// // loads "contracts/people.toml"
/// ```
pub fn load_contract_for_file(path: &Path) -> Result<SchemaContracts, ValidationError> {
    let stem = path.file_stem().and_then(|s| s.to_str()).ok_or_else(|| {
        ValidationError::ContractParse(format!("invalid contract path: {}", path.display()))
    })?;
    let contract_path = format!("contracts/{}.toml", stem);

    let toml_str = std::fs::read_to_string(&contract_path)
        .map_err(|e| ValidationError::ContractParse(format!("{}: {}", contract_path, e)))?;

    parse_contract_str(&toml_str)
        .map_err(|e| ValidationError::ContractParse(format!("{}: {}", contract_path, e)))
}

/// Parse and strictly check a contract from TOML text.
///
/// The document is first checked against spec v1 (unknown keys, unknown
/// rules, misplaced rules, wrong types, bad values). Every problem is
/// reported at once, one per line, before typed deserialization runs.
pub fn parse_contract_str(toml_str: &str) -> Result<SchemaContracts, String> {
    let doc: toml::Value = toml::from_str(toml_str).map_err(|e| e.to_string())?;
    let problems = super::spec::check(&doc);
    if !problems.is_empty() {
        let lines: Vec<String> = problems.iter().map(|p| p.to_string()).collect();
        return Err(format!(
            "{} problem(s) in contract:\n  {}",
            problems.len(),
            lines.join("\n  ")
        ));
    }
    doc.try_into().map_err(|e: toml::de::Error| e.to_string())
}
