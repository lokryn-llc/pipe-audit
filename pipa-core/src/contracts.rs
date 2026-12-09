// Submodules that define different contract domains
pub mod column; // Column-level constraints (type, nullability, length, etc.)
pub mod compound; // Multi-column constraints (e.g., uniqueness across fields)
pub mod file; // File-level constraints (row counts, completeness)
#[cfg(test)]
mod conformance;
pub mod spec; // Spec v1: strict key/rule checking, JSON Schema
pub mod schema; // Schema definitions and contract orchestration
pub mod types; // Shared enums and type definitions for contracts

// Curated re-exports: the stable API surface for contracts
pub use schema::{SchemaContracts, load_contract_for_file};
#[cfg(test)]
pub use schema::parse_contract_str;
pub use types::ContractType;
