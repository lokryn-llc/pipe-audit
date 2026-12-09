use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::TempDir;

#[test]
fn test_cli_help() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("--help").assert().success();
}

#[test]
fn test_health_command_runs() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("health").assert().success();
}

#[test]
fn test_contract_list_command_runs() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("contract").arg("list").assert().success();
}

#[test]
fn test_profile_list_command_runs() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("profile").arg("list").assert().success();
}

#[test]
fn test_run_without_args_fails() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("run")
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "Must specify either contract name or --all",
        ));
}

#[test]
fn test_run_with_both_contract_and_all_fails() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("run")
        .arg("my_contract")
        .arg("--all")
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "Cannot specify both contract name and --all",
        ));
}

#[test]
fn test_no_command_shows_message() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.assert()
        .success()
        .stdout(predicates::str::contains("No command specified"));
}

#[test]
fn test_verbose_flag_accepted() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("-v").arg("health").assert().success();
}

#[test]
fn test_contract_validate_requires_file() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("contract").arg("validate").assert().failure();
}

#[test]
fn test_contract_show_requires_name() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("contract").arg("show").assert().failure();
}

#[test]
fn test_profile_test_requires_name() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("profile").arg("test").assert().failure();
}

#[test]
fn test_logs_verify_accepts_date() {
    // Run in an empty directory so the test never writes logs into the repo.
    let temp_dir = TempDir::new().unwrap();
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.current_dir(&temp_dir)
        .arg("logs")
        .arg("verify")
        .arg("--date")
        .arg("2025-01-15")
        .assert()
        .success();
}

#[test]
fn test_logs_verify_accepts_all() {
    // Run in an empty directory so the test never writes logs into the repo.
    let temp_dir = TempDir::new().unwrap();
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.current_dir(&temp_dir)
        .arg("logs")
        .arg("verify")
        .arg("--all")
        .assert()
        .success();
}

#[test]
fn test_init_command_creates_structure() {
    let temp_dir = TempDir::new().unwrap();
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.current_dir(&temp_dir).arg("init").assert().success();

    // Verify that init created expected directories
    assert!(temp_dir.path().join("contracts").exists());
}

#[test]
fn test_run_single_contract_not_found() {
    let temp_dir = TempDir::new().unwrap();
    let mut cmd = Command::cargo_bin("pipa").unwrap();

    // Create contracts directory but no contract file
    fs::create_dir_all(temp_dir.path().join("contracts")).unwrap();

    cmd.current_dir(&temp_dir)
        .arg("run")
        .arg("nonexistent")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("not found"));
}

#[test]
fn test_run_all_without_contracts_fails() {
    let temp_dir = TempDir::new().unwrap();
    Command::cargo_bin("pipa")
        .unwrap()
        .current_dir(&temp_dir)
        .args(["run", "--all"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("No contracts found"));
}

#[test]
fn test_run_reports_validation_exit_status() {
    for (command, values, expected_code) in [
        ("test", "1\n2\n", 0),
        ("test", "1\n1\n", 1),
        ("--all", "1\n2\n", 0),
        ("--all", "1\n1\n", 1),
    ] {
        let temp_dir = TempDir::new().unwrap();
        fs::create_dir(temp_dir.path().join("contracts")).unwrap();
        fs::write(temp_dir.path().join("profiles.toml"), "").unwrap();
        fs::write(temp_dir.path().join("input.csv"), format!("id\n{}", values)).unwrap();
        fs::write(
            temp_dir.path().join("contracts/test.toml"),
            r#"[contract]
name = "test"
version = "1.0"
tags = []

[source]
type = "local"
location = "input.csv"

[[columns]]
name = "id"
validation = [{ rule = "unique" }]
"#,
        )
        .unwrap();

        if command == "--all" {
            fs::write(temp_dir.path().join("valid.csv"), "id\n1\n2\n").unwrap();
            let contract = fs::read_to_string(temp_dir.path().join("contracts/test.toml"))
                .unwrap()
                .replace("name = \"test\"", "name = \"zzz_valid\"")
                .replace("input.csv", "valid.csv");
            fs::write(temp_dir.path().join("contracts/zzz_valid.toml"), contract).unwrap();
        }

        Command::cargo_bin("pipa")
            .unwrap()
            .current_dir(&temp_dir)
            .args(["run", command])
            .assert()
            .code(expected_code)
            .stdout(
                predicate::str::contains("Validation passed")
                    .or(predicate::str::contains("Validation failed")),
            )
            .stdout(predicate::str::contains(if command == "--all" {
                "zzz_valid"
            } else {
                "test"
            }));

        if expected_code == 0 {
            fs::remove_file(temp_dir.path().join("profiles.toml")).unwrap();
            Command::cargo_bin("pipa")
                .unwrap()
                .current_dir(&temp_dir)
                .args(["run", command])
                .assert()
                .code(1)
                .stderr(
                    predicate::str::contains("could not run")
                        .and(predicate::str::contains("profiles.toml")),
                );
        }
    }
}

#[test]
fn test_contract_validate_with_file() {
    let temp_dir = TempDir::new().unwrap();
    let contracts_dir = temp_dir.path().join("contracts");
    fs::create_dir_all(&contracts_dir).unwrap();

    // Create a minimal valid test contract file
    let contract_file = contracts_dir.join("test.toml");
    let contract_content = r#"[contract]
name = "test"
version = "1.0"
tags = []

[[columns]]
name = "id"
validation = []
"#;
    fs::write(&contract_file, contract_content).unwrap();

    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.current_dir(&temp_dir)
        .arg("contract")
        .arg("validate")
        .arg("contracts/test.toml")
        .assert()
        .success();
}

#[test]
fn test_contract_show_existing() {
    let temp_dir = TempDir::new().unwrap();
    let contracts_dir = temp_dir.path().join("contracts");
    fs::create_dir_all(&contracts_dir).unwrap();

    // Create a minimal valid test contract file
    let contract_content = r#"[contract]
name = "test"
version = "1.0"
tags = []

[[columns]]
name = "id"
validation = []
"#;
    fs::write(contracts_dir.join("test.toml"), contract_content).unwrap();

    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.current_dir(&temp_dir)
        .arg("contract")
        .arg("show")
        .arg("test")
        .assert()
        .success();
}

#[test]
fn test_verbose_flag_with_different_commands() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("--verbose")
        .arg("contract")
        .arg("list")
        .assert()
        .success();
}

#[test]
fn test_short_verbose_flag_with_different_commands() {
    let mut cmd = Command::cargo_bin("pipa").unwrap();
    cmd.arg("-v").arg("contract").arg("list").assert().success();
}

#[test]
fn test_run_all_continues_past_malformed_contract() {
    let temp_dir = TempDir::new().unwrap();
    fs::create_dir(temp_dir.path().join("contracts")).unwrap();
    fs::write(temp_dir.path().join("profiles.toml"), "").unwrap();
    fs::write(temp_dir.path().join("valid.csv"), "id\n1\n2\n").unwrap();
    fs::write(
        temp_dir.path().join("contracts/aaa_broken.toml"),
        "this is = = not toml",
    )
    .unwrap();
    fs::write(
        temp_dir.path().join("contracts/zzz_valid.toml"),
        r#"[contract]
name = "zzz_valid"
version = "1.0"
tags = []

[source]
type = "local"
location = "valid.csv"

[[columns]]
name = "id"
validation = [{ rule = "unique" }]
"#,
    )
    .unwrap();

    Command::cargo_bin("pipa")
        .unwrap()
        .current_dir(&temp_dir)
        .args(["run", "--all"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("zzz_valid"))
        .stderr(predicate::str::contains("panicked").not());
}

#[test]
fn test_logs_verify_all_passes_on_fresh_project() {
    // Writing today's log and the encrypted ledger must not make a clean
    // project fail verification.
    let temp_dir = TempDir::new().unwrap();
    Command::cargo_bin("pipa")
        .unwrap()
        .current_dir(&temp_dir)
        .arg("init")
        .assert()
        .success();
    for _ in 0..2 {
        Command::cargo_bin("pipa")
            .unwrap()
            .current_dir(&temp_dir)
            .args(["logs", "verify", "--all"])
            .assert()
            .success();
    }
}

#[test]
fn test_logs_verify_detects_tampering() {
    let temp_dir = TempDir::new().unwrap();
    Command::cargo_bin("pipa")
        .unwrap()
        .current_dir(&temp_dir)
        .arg("init")
        .assert()
        .success();
    let old_log = temp_dir.path().join("logs/audit-2000-01-01.jsonl");
    fs::write(&old_log, "{\"event\":\"original\"}\n").unwrap();

    // Any command that writes an audit event seals logs from earlier days.
    Command::cargo_bin("pipa")
        .unwrap()
        .current_dir(&temp_dir)
        .args(["contract", "list"])
        .assert()
        .success();
    Command::cargo_bin("pipa")
        .unwrap()
        .current_dir(&temp_dir)
        .args(["logs", "verify", "--all"])
        .assert()
        .success();

    fs::write(&old_log, "{\"event\":\"edited\"}\n").unwrap();
    Command::cargo_bin("pipa")
        .unwrap()
        .current_dir(&temp_dir)
        .args(["logs", "verify", "--all"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("mismatched"));
}
