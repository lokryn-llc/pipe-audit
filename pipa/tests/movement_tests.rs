//! Routing after validation: a passing file is written to `[destination]`, a
//! failing one to `[quarantine]`, and the audit log records where each went
//! and the SHA-256 of the bytes written, so the sealed ledger covers it.

use assert_cmd::Command;
use chrono::{Duration, Utc};
use predicates::prelude::*;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn project() -> TempDir {
    let dir = TempDir::new().unwrap();
    pipa(&dir, &["init"]).assert().success();
    // Only our contracts should run.
    for entry in fs::read_dir(dir.path().join("contracts")).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    fs::create_dir_all(dir.path().join("data")).unwrap();
    dir
}

fn pipa(dir: &TempDir, args: &[&str]) -> Command {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.current_dir(dir.path()).args(args);
    cmd
}

const GOOD_CSV: &str = "id,name\n1,a\n2,b\n";
const BAD_CSV: &str = "id,name\n1,a\n1,b\n";

/// A contract on `data/{name}.csv` requiring `id` to be unique, with the given
/// sink sections appended.
fn write_case(dir: &TempDir, name: &str, csv: &str, sinks: &str) {
    fs::write(dir.path().join("data").join(format!("{name}.csv")), csv).unwrap();
    let contract = format!(
        r#"[contract]
name = "{name}"
version = "1.0.0"

[[columns]]
name = "id"
validation = [{{ rule = "unique" }}]

[source]
type = "local"
location = "data/{name}.csv"

{sinks}
"#
    );
    fs::write(
        dir.path().join("contracts").join(format!("{name}.toml")),
        contract,
    )
    .unwrap();
}

const LOCAL_SINKS: &str = r#"[destination]
type = "local"
location = "out"

[quarantine]
type = "local"
location = "quarantine"
"#;

fn files_in(dir: &Path) -> Vec<PathBuf> {
    match fs::read_dir(dir) {
        Ok(rd) => {
            let mut v: Vec<PathBuf> = rd.map(|e| e.unwrap().path()).collect();
            v.sort();
            v
        }
        Err(_) => Vec::new(),
    }
}

fn today_log(dir: &TempDir) -> PathBuf {
    dir.path()
        .join("logs")
        .join(format!("audit-{}.jsonl", Utc::now().format("%Y-%m-%d")))
}

fn events(dir: &TempDir, event: &str) -> Vec<serde_json::Value> {
    fs::read_to_string(today_log(dir))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|v| v["event"] == event)
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Pull `key=value` out of a details string.
fn detail<'a>(details: &'a str, key: &str) -> &'a str {
    details
        .split_whitespace()
        .find_map(|kv| kv.strip_prefix(&format!("{key}=")))
        .unwrap_or_else(|| panic!("no {key}= in {details:?}"))
}

#[test]
fn passing_file_goes_to_destination_only() {
    let dir = project();
    write_case(&dir, "good", GOOD_CSV, LOCAL_SINKS);

    pipa(&dir, &["run", "good"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Data written to destination"));

    let out = files_in(&dir.path().join("out"));
    assert_eq!(out.len(), 1, "{out:?}");
    let name = out[0].file_name().unwrap().to_string_lossy().to_string();
    assert!(
        name.starts_with("good_") && name.ends_with(".csv"),
        "{name}"
    );
    assert_eq!(fs::read_to_string(&out[0]).unwrap(), GOOD_CSV);
    assert!(files_in(&dir.path().join("quarantine")).is_empty());
    // The source stays where it was: routing copies, it does not delete.
    assert!(dir.path().join("data/good.csv").exists());
}

#[test]
fn failing_file_goes_to_quarantine_only() {
    let dir = project();
    write_case(&dir, "bad", BAD_CSV, LOCAL_SINKS);

    pipa(&dir, &["run", "bad"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("Data quarantined"));

    let q = files_in(&dir.path().join("quarantine"));
    assert_eq!(q.len(), 1, "{q:?}");
    let name = q[0].file_name().unwrap().to_string_lossy().to_string();
    assert!(
        name.starts_with("bad_") && name.ends_with("_quarantine.csv"),
        "{name}"
    );
    assert_eq!(fs::read_to_string(&q[0]).unwrap(), BAD_CSV);
    assert!(files_in(&dir.path().join("out")).is_empty());
}

#[test]
fn run_all_routes_each_contract_by_its_own_result() {
    let dir = project();
    write_case(&dir, "good", GOOD_CSV, LOCAL_SINKS);
    write_case(&dir, "bad", BAD_CSV, LOCAL_SINKS);

    pipa(&dir, &["run", "--all"]).assert().code(1);

    let out = files_in(&dir.path().join("out"));
    let q = files_in(&dir.path().join("quarantine"));
    assert_eq!(out.len(), 1);
    assert_eq!(q.len(), 1);
    assert!(out[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("good_"));
    assert!(q[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("bad_"));
}

#[test]
fn audit_log_records_location_and_hash_of_what_was_written() {
    let dir = project();
    write_case(&dir, "good", GOOD_CSV, LOCAL_SINKS);
    write_case(&dir, "bad", BAD_CSV, LOCAL_SINKS);
    pipa(&dir, &["run", "--all"]).assert().code(1);

    for (event, sink, contract) in [
        ("movement_success", "out", "good"),
        ("movement_quarantine", "quarantine", "bad"),
    ] {
        let evs = events(&dir, event);
        assert_eq!(evs.len(), 1, "{event}: {evs:?}");
        assert_eq!(evs[0]["contract"]["name"], contract);
        let details = evs[0]["details"].as_str().unwrap();
        let written = &files_in(&dir.path().join(sink))[0];
        let bytes = fs::read(dir.path().join(detail(details, "location"))).unwrap();
        assert_eq!(&bytes, &fs::read(written).unwrap());
        assert_eq!(detail(details, "bytes"), bytes.len().to_string());
        assert_eq!(detail(details, "sha256"), sha256_hex(&bytes));
    }
}

#[test]
fn movement_records_are_sealed_and_tampering_with_them_is_detected() {
    let dir = project();
    write_case(&dir, "good", GOOD_CSV, LOCAL_SINKS);
    write_case(&dir, "bad", BAD_CSV, LOCAL_SINKS);
    pipa(&dir, &["run", "--all"]).assert().code(1);

    // Make today's log yesterday's so the next command seals it.
    let yesterday = dir.path().join("logs").join(format!(
        "audit-{}.jsonl",
        (Utc::now().date_naive() - Duration::days(1)).format("%Y-%m-%d")
    ));
    fs::rename(today_log(&dir), &yesterday).unwrap();
    pipa(&dir, &["health"]).assert().success();
    pipa(&dir, &["logs", "verify", "--all"]).assert().success();

    // Point the quarantine record at different bytes.
    let log = fs::read_to_string(&yesterday).unwrap();
    let sha = log
        .lines()
        .find(|l| l.contains("movement_quarantine"))
        .map(|l| {
            detail(
                serde_json::from_str::<serde_json::Value>(l).unwrap()["details"]
                    .as_str()
                    .unwrap(),
                "sha256",
            )
            .to_string()
        })
        .unwrap();
    fs::write(
        &yesterday,
        log.replace(&sha, &sha256_hex(b"something else")),
    )
    .unwrap();

    pipa(&dir, &["logs", "verify", "--all"]).assert().code(1);
}

#[test]
fn format_override_writes_parquet_bytes() {
    let dir = project();
    write_case(
        &dir,
        "good",
        GOOD_CSV,
        r#"[destination]
type = "local"
location = "out"
format = "parquet"
"#,
    );
    pipa(&dir, &["run", "good"]).assert().success();
    let out = files_in(&dir.path().join("out"));
    assert_eq!(out.len(), 1);
    assert!(out[0].to_string_lossy().ends_with(".parquet"));
    let bytes = fs::read(&out[0]).unwrap();
    assert_eq!(&bytes[..4], b"PAR1");
}

#[test]
fn parquet_source_is_written_as_parquet_by_default() {
    // Regression: the filename took the source extension but the bytes
    // defaulted to CSV, producing CSV text in a `.parquet` file.
    let dir = project();
    write_case(
        &dir,
        "seed",
        GOOD_CSV,
        r#"[destination]
type = "local"
location = "parquet_src"
format = "parquet"
"#,
    );
    pipa(&dir, &["run", "seed"]).assert().success();
    let parquet = files_in(&dir.path().join("parquet_src")).remove(0);
    fs::copy(&parquet, dir.path().join("data/orders.parquet")).unwrap();
    fs::write(
        dir.path().join("contracts/orders.toml"),
        r#"[contract]
name = "orders"
version = "1.0.0"

[[columns]]
name = "id"
validation = [{ rule = "unique" }]

[source]
type = "local"
location = "data/orders.parquet"

[destination]
type = "local"
location = "out"
"#,
    )
    .unwrap();

    pipa(&dir, &["run", "orders"]).assert().success();
    let out = files_in(&dir.path().join("out"));
    assert_eq!(out.len(), 1);
    assert!(out[0].to_string_lossy().ends_with(".parquet"));
    assert_eq!(&fs::read(&out[0]).unwrap()[..4], b"PAR1");
}

#[test]
fn no_sinks_means_nothing_is_written() {
    let dir = project();
    write_case(&dir, "good", GOOD_CSV, "");
    write_case(&dir, "bad", BAD_CSV, "");
    pipa(&dir, &["run", "--all"]).assert().code(1);
    assert!(events(&dir, "movement_success").is_empty());
    assert!(events(&dir, "movement_quarantine").is_empty());
}

#[test]
fn not_moved_sinks_write_nothing() {
    let dir = project();
    let sinks = r#"[destination]
type = "not_moved"

[quarantine]
type = "not_moved"
"#;
    write_case(&dir, "good", GOOD_CSV, sinks);
    write_case(&dir, "bad", BAD_CSV, sinks);
    pipa(&dir, &["run", "--all"]).assert().code(1);
    assert!(events(&dir, "movement_success").is_empty());
    assert!(events(&dir, "movement_quarantine").is_empty());
}

#[test]
fn sink_without_location_is_an_error_not_a_panic() {
    let dir = project();
    write_case(
        &dir,
        "good",
        GOOD_CSV,
        r#"[destination]
type = "local"
"#,
    );
    pipa(&dir, &["run", "good"])
        .assert()
        .stderr(predicate::str::contains("panicked").not());
    let errs = events(&dir, "movement_error");
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0]["details"].as_str().unwrap().contains("no location"));
}

#[test]
fn passing_file_with_only_a_quarantine_is_not_moved() {
    let dir = project();
    write_case(
        &dir,
        "good",
        GOOD_CSV,
        r#"[quarantine]
type = "local"
location = "quarantine"
"#,
    );
    pipa(&dir, &["run", "good"]).assert().success();
    assert!(files_in(&dir.path().join("quarantine")).is_empty());
}
