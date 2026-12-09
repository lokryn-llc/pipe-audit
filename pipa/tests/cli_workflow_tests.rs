//! CLI workflows a new user hits first: init, validate a contract, run it.

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::TempDir;

fn project() -> TempDir {
    let dir = TempDir::new().unwrap();
    pipa(&dir, &["init"]).assert().success();
    dir
}

fn pipa(dir: &TempDir, args: &[&str]) -> Command {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.current_dir(dir.path()).args(args);
    cmd
}

fn write_contract(dir: &TempDir, name: &str, body: &str) {
    fs::write(dir.path().join("contracts").join(format!("{name}.toml")), body).unwrap();
}

const ORDERS_CSV: &str = "id,ordered_on,status,amount\n\
1,2024-01-05,shipped,10.5\n\
2,2024-02-29,pending,99\n\
3,2024-12-31,shipped,0\n";

fn orders_contract(extra_rules: &str) -> String {
    format!(
        r#"[contract]
name = "orders"
version = "1.0.0"
tags = []

[[columns]]
name = "id"
validation = [{{ rule = "not_null" }}, {{ rule = "unique" }}]

[[columns]]
name = "ordered_on"
validation = [{{ rule = "date_format", format = "%Y-%m-%d" }}]

[[columns]]
name = "status"
validation = [{{ rule = "in_set", values = ["pending", "shipped"] }}]

{extra_rules}

[source]
type = "local"
location = "data/orders.csv"
"#
    )
}

#[test]
fn init_then_run_all_passes_out_of_the_box() {
    // Regression: the generated example contract was invalid TOML and its
    // row_count limit was below the generated sample's size.
    let dir = project();
    pipa(&dir, &["contract", "validate", "example"]).assert().success();
    pipa(&dir, &["run", "--all"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Validation passed"));
}

#[test]
fn init_is_idempotent() {
    let dir = project();
    pipa(&dir, &["init"])
        .assert()
        .success()
        .stdout(predicate::str::contains("already initialized"));
}

#[test]
fn contract_validate_accepts_name_file_or_path() {
    let dir = project();
    for arg in ["example", "example.toml", "contracts/example.toml"] {
        pipa(&dir, &["contract", "validate", arg]).assert().success();
    }
}

#[test]
fn contract_validate_fails_for_a_missing_contract() {
    let dir = project();
    pipa(&dir, &["contract", "validate", "nope"])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("not found"))
        .stdout(predicate::str::contains("✅").not());
}

#[test]
fn contract_validate_fails_for_invalid_toml_and_says_why() {
    let dir = project();
    write_contract(&dir, "broken", "[contract]\nname = \"oops\nversion = \"1\"\n");
    pipa(&dir, &["contract", "validate", "broken"])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("invalid"));
}

#[test]
fn contract_validate_fails_for_a_missing_required_field() {
    let dir = project();
    write_contract(&dir, "no_version", "[contract]\nname = \"x\"\n");
    pipa(&dir, &["contract", "validate", "no_version"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("version"));
}

#[test]
fn contract_tags_are_optional() {
    // Matches the Python package, which never required them.
    let dir = project();
    write_contract(&dir, "no_tags", "[contract]\nname = \"x\"\nversion = \"1\"\n");
    pipa(&dir, &["contract", "validate", "no_tags"]).assert().success();
}

#[test]
fn run_reports_why_a_contract_could_not_run() {
    // Regression: the CLI said "Check logs for details" but logged nothing.
    let dir = project();
    write_contract(&dir, "no_source", "[contract]\nname = \"x\"\nversion = \"1\"\ntags = []\n");
    pipa(&dir, &["run", "no_source"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("source"));
}

#[test]
fn run_passes_a_clean_dataset_with_date_rules() {
    // Regression: date-only formats failed every row.
    let dir = project();
    fs::write(dir.path().join("data/orders.csv"), ORDERS_CSV).unwrap();
    write_contract(&dir, "orders", &orders_contract(""));
    pipa(&dir, &["run", "orders"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Validation passed for 'orders'"));
}

#[test]
fn run_fails_and_says_so_when_a_rule_fails() {
    let dir = project();
    let bad = ORDERS_CSV.replace("2024-02-29", "2023-02-29").replace("pending", "lost");
    fs::write(dir.path().join("data/orders.csv"), bad).unwrap();
    write_contract(&dir, "orders", &orders_contract(""));
    pipa(&dir, &["run", "orders"])
        .assert()
        .failure()
        .code(1)
        .stdout(
            predicate::str::contains("Validation failed for 'orders'")
                .and(predicate::str::contains("Validation passed").not()),
        );
}

#[test]
fn run_writes_rule_results_to_the_audit_log() {
    let dir = project();
    fs::write(dir.path().join("data/orders.csv"), ORDERS_CSV).unwrap();
    write_contract(&dir, "orders", &orders_contract(""));
    pipa(&dir, &["run", "orders"]).assert().success();

    let logs: String = fs::read_dir(dir.path().join("logs"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect();
    let entries: Vec<serde_json::Value> = logs
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad JSONL line {l:?}: {e}")))
        .collect();
    for e in &entries {
        assert!(e["timestamp"].is_string() && e["executor"]["user"].is_string(), "{e}");
    }
    let results: Vec<&serde_json::Value> =
        entries.iter().filter_map(|e| e.get("results")).collect();
    assert_eq!(results.len(), 1, "expected one results entry:\n{logs}");
    let rules: Vec<(String, String)> = results[0]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["column"].as_str().unwrap().to_string(), r["result"].as_str().unwrap().to_string()))
        .collect();
    assert_eq!(rules.len(), 4, "{rules:?}");
    assert!(rules.iter().all(|(_, res)| res == "pass"), "{rules:?}");
}

#[test]
fn run_never_prints_completion_twice() {
    let dir = project();
    let out = pipa(&dir, &["run", "example"]).assert().success();
    let stdout = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    assert_eq!(stdout.matches("Validation passed").count(), 1, "{stdout}");
}

#[test]
fn boolean_and_pattern_rules_match_the_python_package() {
    // Shared semantics: `pattern` matches anywhere (anchor with ^...$),
    // `boolean` accepts true/false/1/0/t/f/yes/no/y/n in any case, or `values`.
    let dir = project();
    fs::write(dir.path().join("data/flags.csv"), "code,flag,ja\nxabc,Yes,Ja\nabc,n,nein\n").unwrap();
    write_contract(
        &dir,
        "flags",
        r#"[contract]
name = "flags"
version = "1"

[[columns]]
name = "code"
validation = [{ rule = "pattern", pattern = "abc" }]

[[columns]]
name = "flag"
validation = [{ rule = "boolean" }]

[[columns]]
name = "ja"
validation = [{ rule = "boolean", values = ["ja", "nein"] }]

[source]
type = "local"
location = "data/flags.csv"
"#,
    );
    pipa(&dir, &["run", "flags"]).assert().success();
}

#[test]
fn contract_validate_reports_every_typo_with_a_suggestion() {
    let dir = project();
    write_contract(
        &dir,
        "typos",
        "[contract]\nname = \"x\"\nversion = \"1\"\n\
         [[columns]]\nname = \"a\"\nvalidation = [{ rule = \"not_nul\" }]\n\
         [destinaton]\ntype = \"local\"\n",
    );
    pipa(&dir, &["contract", "validate", "typos"])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("did you mean `not_null`?"))
        .stderr(predicate::str::contains("did you mean `destination`?"));
}

#[test]
fn contract_schema_prints_json_schema() {
    let dir = TempDir::new().unwrap();
    let out = pipa(&dir, &["contract", "schema"]).assert().success();
    let schema: serde_json::Value =
        serde_json::from_slice(&out.get_output().stdout).expect("valid JSON");
    assert_eq!(schema["additionalProperties"], serde_json::json!(false));
    assert!(schema["properties"]["destination"].is_object());
}
