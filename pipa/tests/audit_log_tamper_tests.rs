//! End-to-end tamper scenarios for `pipa logs verify`.
//!
//! Each test builds a real project with `pipa init`, writes audit logs dated
//! in the past, lets pipa seal them (any command that logs an event seals
//! older logs), then tampers with logs, the ledger or the key the way an
//! operator or attacker with disk access could, and checks what `pipa logs
//! verify` reports and that it exits nonzero instead of panicking.

use assert_cmd::Command;
use chrono::{Duration, Utc};
use predicates::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// Exit code of a Rust panic. Verification must fail cleanly, never with this.
const PANIC_EXIT: i32 = 101;

struct Project {
    dir: TempDir,
}

impl Project {
    /// `pipa init`, then three daily logs dated 3, 2 and 1 days ago, sealed.
    fn sealed() -> Self {
        let p = Self::init();
        for days_ago in [3, 2, 1] {
            p.write_log(days_ago, &format!("{{\"event\":\"seed\",\"day\":{days_ago}}}\n"));
        }
        p.pipa(&["health"]).assert().success();
        p.verify().assert().success();
        p
    }

    fn init() -> Self {
        let p = Project { dir: TempDir::new().unwrap() };
        p.pipa(&["init"]).assert().success();
        p
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn pipa(&self, args: &[&str]) -> Command {
        let mut cmd = Command::cargo_bin("pipa").unwrap();
        cmd.current_dir(self.path()).args(args);
        cmd
    }

    fn verify(&self) -> Command {
        self.pipa(&["logs", "verify", "--all"])
    }

    fn verify_date(&self, date: &str) -> Command {
        self.pipa(&["logs", "verify", "--date", date])
    }

    fn log_name(days_ago: i64) -> String {
        format!("audit-{}.jsonl", date(days_ago))
    }

    fn log_path(&self, days_ago: i64) -> PathBuf {
        self.path().join("logs").join(Self::log_name(days_ago))
    }

    fn write_log(&self, days_ago: i64, body: &str) {
        fs::create_dir_all(self.path().join("logs")).unwrap();
        fs::write(self.log_path(days_ago), body).unwrap();
    }

    fn ledger(&self) -> PathBuf {
        self.path().join("logs/ledger.jsonl")
    }

    fn checkpoint(&self) -> PathBuf {
        self.path().join("logs/checkpoint")
    }

    fn key(&self) -> PathBuf {
        self.path().join("config/ledger.skey")
    }

    fn vkey(&self) -> String {
        fs::read_to_string(self.path().join("config/ledger.vkey")).unwrap().trim().to_string()
    }
}

fn date(days_ago: i64) -> String {
    (Utc::now().date_naive() - Duration::days(days_ago)).format("%Y-%m-%d").to_string()
}

/// Verification failed with exit code 1 and printed `needle`.
fn assert_fails_with(cmd: &mut Command, needle: &str) {
    let out = cmd.assert().failure().code(1);
    let o = out.get_output();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(text.contains(needle), "expected {needle:?} in output:\n{text}");
}

// ---------------------------------------------------------------------------
// Baseline
// ---------------------------------------------------------------------------

#[test]
fn fresh_project_verifies() {
    let p = Project::init();
    p.verify().assert().success();
}

#[test]
fn sealed_logs_verify_and_stay_verified_across_commands() {
    let p = Project::sealed();
    for args in [&["health"][..], &["contract", "list"], &["profile", "list"]] {
        p.pipa(args).assert().success();
    }
    p.verify()
        .assert()
        .success()
        .stdout(predicate::str::contains(Project::log_name(1)).and(predicate::str::contains("verified")));
}

#[test]
fn todays_open_log_is_not_reported() {
    let p = Project::sealed();
    p.write_log(0, "{\"event\":\"today\"}\n");
    p.verify().assert().success().stdout(predicate::str::contains(Project::log_name(0)).not());
}

// ---------------------------------------------------------------------------
// Tampering with sealed logs
// ---------------------------------------------------------------------------

#[test]
fn every_kind_of_edit_to_a_sealed_log_is_detected() {
    type Edit = fn(&[u8]) -> Vec<u8>;
    let edits: [(&str, Edit); 6] = [
        ("append a line", |b| [b, b"{\"event\":\"forged\"}\n"].concat()),
        ("flip one byte", |b| {
            let mut v = b.to_vec();
            v[2] ^= 0x01;
            v
        }),
        ("truncate", |b| b[..b.len() - 1].to_vec()),
        ("empty the file", |_| Vec::new()),
        ("add a trailing newline", |b| [b, b"\n"].concat()),
        ("CRLF line endings", |b| String::from_utf8_lossy(b).replace('\n', "\r\n").into_bytes()),
    ];
    for (what, edit) in edits {
        let p = Project::sealed();
        let original = fs::read(p.log_path(2)).unwrap();
        fs::write(p.log_path(2), edit(&original)).unwrap();
        let mut cmd = p.verify();
        let out = cmd.assert().failure().code(1);
        let stdout = String::from_utf8_lossy(&out.get_output().stdout).to_string();
        assert!(
            stdout.contains(&format!("{} mismatched", Project::log_name(2))),
            "{what}: tampering not reported:\n{stdout}"
        );
    }
}

#[test]
fn tampering_stays_detected_after_other_commands_run() {
    let p = Project::sealed();
    fs::write(p.log_path(2), "{\"event\":\"rewritten\"}\n").unwrap();
    p.pipa(&["health"]).assert().success();
    p.pipa(&["contract", "list"]).assert().success();
    assert_fails_with(&mut p.verify(), "mismatched");
}

#[test]
fn restoring_the_original_bytes_verifies_again() {
    let p = Project::sealed();
    let original = fs::read(p.log_path(2)).unwrap();
    fs::write(p.log_path(2), b"tampered\n").unwrap();
    p.verify().assert().failure();
    fs::write(p.log_path(2), original).unwrap();
    p.verify().assert().success();
}

#[test]
fn deleted_sealed_log_is_reported_missing() {
    let p = Project::sealed();
    fs::remove_file(p.log_path(3)).unwrap();
    assert_fails_with(&mut p.verify(), &format!("{} missing", Project::log_name(3)));
}

#[test]
fn renamed_sealed_log_is_reported() {
    let p = Project::sealed();
    fs::rename(p.log_path(3), p.path().join("logs").join(Project::log_name(10))).unwrap();
    let mut cmd = p.verify();
    let out = cmd.assert().failure().code(1);
    let stdout = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    assert!(stdout.contains(&format!("{} missing", Project::log_name(3))), "{stdout}");
    assert!(stdout.contains(&format!("{} unsealed", Project::log_name(10))), "{stdout}");
}

#[test]
fn swapping_two_sealed_logs_is_detected() {
    let p = Project::sealed();
    let a = fs::read(p.log_path(2)).unwrap();
    let b = fs::read(p.log_path(3)).unwrap();
    fs::write(p.log_path(2), &b).unwrap();
    fs::write(p.log_path(3), &a).unwrap();
    assert_fails_with(&mut p.verify(), "mismatched");
}

// ---------------------------------------------------------------------------
// Injected logs must not be laundered by later sealing
// ---------------------------------------------------------------------------

#[test]
fn backdated_injected_log_stays_unsealed() {
    let p = Project::sealed();
    p.write_log(30, "{\"event\":\"backdated\"}\n");

    // Every command that logs an event triggers sealing. None of them may
    // seal a log older than the newest sealed one.
    for _ in 0..2 {
        assert_fails_with(&mut p.verify(), &format!("{} unsealed", Project::log_name(30)));
        p.pipa(&["health"]).assert().success();
    }
    assert_fails_with(&mut p.verify(), &format!("{} unsealed", Project::log_name(30)));
}

#[test]
fn log_injected_between_sealed_days_stays_unsealed() {
    let p = Project::init();
    p.write_log(5, "{\"n\":5}\n");
    p.write_log(1, "{\"n\":1}\n");
    p.pipa(&["health"]).assert().success();
    p.write_log(3, "{\"event\":\"gap filler\"}\n");
    p.pipa(&["health"]).assert().success();
    assert_fails_with(&mut p.verify(), &format!("{} unsealed", Project::log_name(3)));
}

#[test]
fn a_new_days_log_is_sealed_normally() {
    // The backdating guard must not block ordinary day rollover.
    let p = Project::init();
    p.write_log(3, "{\"n\":3}\n");
    p.pipa(&["health"]).assert().success();
    p.write_log(2, "{\"n\":2}\n");
    p.write_log(1, "{\"n\":1}\n");
    p.pipa(&["health"]).assert().success();
    p.verify().assert().success();
}

#[test]
fn non_audit_files_in_logs_dir_are_ignored() {
    let p = Project::sealed();
    for name in ["notes.txt", "audit-latest.jsonl", "audit-2025-02-30.jsonl", ".hash_ledger.enc.tmp"] {
        fs::write(p.path().join("logs").join(name), "x").unwrap();
    }
    p.pipa(&["health"]).assert().success();
    p.verify().assert().success();
}

// ---------------------------------------------------------------------------
// Tampering with the ledger and the key
// ---------------------------------------------------------------------------

#[test]
fn deleting_the_ledger_does_not_reset_trust() {
    let p = Project::sealed();
    fs::write(p.log_path(2), "{\"event\":\"rewritten history\"}\n").unwrap();
    fs::remove_file(p.ledger()).unwrap();

    // Before the fix, the next command started a new ledger over the
    // rewritten log and verification passed from then on.
    for _ in 0..2 {
        p.pipa(&["health"]).assert().success();
        assert_fails_with(&mut p.verify(), "unsealed");
    }
}

#[test]
fn deleting_ledger_and_key_does_not_reset_trust() {
    let p = Project::sealed();
    fs::remove_file(p.ledger()).unwrap();
    fs::remove_file(p.key()).unwrap();
    p.pipa(&["health"]).assert().success();
    assert_fails_with(&mut p.verify(), "unsealed");
}

#[test]
fn rolling_the_ledger_back_without_an_anchor_is_caught_until_the_next_seal() {
    let p = Project::init();
    p.write_log(3, "{\"n\":3}\n");
    p.pipa(&["health"]).assert().success();
    let (old_ledger, old_cp) = (fs::read(p.ledger()).unwrap(), fs::read(p.checkpoint()).unwrap());

    p.write_log(2, "{\"n\":2}\n");
    p.pipa(&["health"]).assert().success();
    p.verify().assert().success();

    // Restore the older, validly signed ledger and checkpoint.
    fs::write(p.ledger(), old_ledger).unwrap();
    fs::write(p.checkpoint(), old_cp).unwrap();
    assert_fails_with(&mut p.verify(), &format!("{} unsealed", Project::log_name(2)));

    // Without an anchor, the next command seals day 2 again, as it would seal
    // a day that had not rolled over yet. The anchor test below closes this.
    p.pipa(&["health"]).assert().success();
    p.verify().assert().success();
}

#[test]
fn anchor_catches_a_rolled_back_ledger_and_blocks_resealing() {
    let anchor = TempDir::new().unwrap();
    let a = anchor.path().to_str().unwrap();
    let p = Project::init();
    let with_anchor = |args: &[&str]| {
        let mut c = p.pipa(args);
        c.env("PIPA_LEDGER_ANCHOR", a);
        c
    };
    p.write_log(3, "{\"n\":3}\n");
    with_anchor(&["health"]).assert().success();
    let (old_ledger, old_cp) = (fs::read(p.ledger()).unwrap(), fs::read(p.checkpoint()).unwrap());
    p.write_log(2, "{\"n\":2}\n");
    with_anchor(&["health"]).assert().success();
    with_anchor(&["logs", "verify", "--all"]).assert().success();

    fs::write(p.ledger(), old_ledger).unwrap();
    fs::write(p.checkpoint(), old_cp).unwrap();
    assert_fails_with(&mut with_anchor(&["logs", "verify", "--all"]), "rolled back");
    // The anchor also stops the next command from resealing over the rollback.
    with_anchor(&["health"])
        .assert()
        .success()
        .stderr(predicate::str::contains("not sealed"));
    assert_fails_with(&mut with_anchor(&["logs", "verify", "--all"]), "rolled back");
    // --anchor works without the environment variable too.
    assert_fails_with(&mut p.pipa(&["logs", "verify", "--all", "--anchor", a]), "rolled back");
}

#[test]
fn corrupted_ledger_fails_cleanly_without_panicking() {
    let cases: [(&str, Option<&[u8]>, &str); 4] = [
        ("random bytes", Some(b"garbage-bytes-that-are-not-json"), "not a ledger record"),
        ("empty file", Some(b""), "rolled back"),
        ("one changed byte", None, "hash chain"),
        ("dropped last record", None, "rolled back"),
    ];
    for (what, bytes, needle) in cases {
        let p = Project::sealed();
        let bytes = match (what, bytes) {
            (_, Some(b)) => b.to_vec(),
            ("one changed byte", None) => fs::read_to_string(p.ledger())
                .unwrap()
                .replacen("\"sha256\":\"", "\"sha256\":\"0", 1)
                .into_bytes(),
            _ => {
                let text = fs::read_to_string(p.ledger()).unwrap();
                let lines: Vec<&str> = text.lines().collect();
                (lines[..lines.len() - 1].join("\n") + "\n").into_bytes()
            }
        };
        fs::write(p.ledger(), bytes).unwrap();

        let out = p.verify().assert().failure();
        let code = out.get_output().status.code();
        assert_eq!(code, Some(1), "{what}: expected clean failure, got {code:?}");
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(stderr.contains(needle), "{what}: {stderr}");

        // Other commands keep working; they warn that sealing was skipped.
        p.pipa(&["health"])
            .assert()
            .success()
            .stderr(predicate::str::contains("not sealed"));
    }
}

#[test]
fn ledger_rewritten_with_another_key_is_not_trusted() {
    let p = Project::sealed();
    let original_vkey = p.vkey();

    // An attacker with disk access rebuilds the whole project with their own
    // key: rewritten day-2 log, fresh ledger, fresh skey and vkey. Everything
    // on disk is self-consistent.
    let forged = Project::init();
    for days_ago in [3, 2, 1] {
        let body = fs::read_to_string(p.log_path(days_ago)).unwrap();
        let body = if days_ago == 2 { "{\"event\":\"rewritten history\"}\n".to_string() } else { body };
        forged.write_log(days_ago, &body);
    }
    forged.pipa(&["health"]).assert().success();
    for rel in ["logs", "config"] {
        fs::remove_dir_all(p.path().join(rel)).unwrap();
        copy_dir(&forged.path().join(rel), &p.path().join(rel));
    }
    p.verify().assert().success();

    // A verifier holding the original vkey out of band is not fooled.
    assert_fails_with(&mut p.pipa(&["logs", "verify", "--all", "--vkey", &original_vkey]), "not trusted");
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

#[test]
fn tampered_checkpoint_is_not_trusted() {
    let p = Project::sealed();
    let note = fs::read_to_string(p.checkpoint()).unwrap();
    fs::write(p.checkpoint(), note.replacen("\n3\n", "\n4\n", 1)).unwrap();
    assert_fails_with(&mut p.verify(), "not trusted");
}

#[test]
fn verify_needs_only_the_public_key() {
    let p = Project::sealed();
    fs::remove_file(p.key()).unwrap();
    p.verify().assert().success();
    // Without the signing key nothing new is sealed, and commands still work.
    p.write_log(0, "{}\n");
    let out = p.pipa(&["health"]).assert().success();
    assert_ne!(out.get_output().status.code(), Some(PANIC_EXIT));
}

#[test]
fn a_replaced_signing_key_cannot_extend_the_ledger() {
    let p = Project::init();
    p.write_log(3, "{\"n\":3}\n");
    p.pipa(&["health"]).assert().success();
    fs::write(
        p.key(),
        "PRIVATE+KEY+lokryn.com/pipe-audit/other+7f4a9d1e+AQcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH\n",
    )
    .unwrap();
    p.write_log(2, "{\"n\":2}\n");
    p.pipa(&["health"]).assert().success().stderr(predicate::str::contains("not sealed"));
    assert_fails_with(&mut p.verify(), &format!("{} unsealed", Project::log_name(2)));
}

#[test]
fn malformed_signing_key_fails_cleanly() {
    let p = Project::sealed();
    fs::write(p.key(), "not a key").unwrap();
    p.write_log(0, "{}\n");
    p.pipa(&["health"]).assert().success().stderr(predicate::str::contains("ledger key is invalid"));
    p.verify().assert().success();
}

#[test]
fn signing_key_from_the_environment_is_used() {
    let p = Project::init();
    let skey = fs::read_to_string(p.key()).unwrap();
    fs::remove_file(p.key()).unwrap();
    p.write_log(2, "{\"n\":2}\n");
    p.pipa(&["health"]).env("PIPA_LEDGER_KEY", skey.trim()).assert().success();
    p.verify().assert().success().stdout(predicate::str::contains("verified"));
}

#[test]
fn vkey_command_prints_the_verifier_key() {
    let p = Project::init();
    p.pipa(&["logs", "vkey"]).assert().success().stdout(predicate::str::contains(p.vkey()));
}

// ---------------------------------------------------------------------------
// --date
// ---------------------------------------------------------------------------

#[test]
fn verify_date_checks_one_day() {
    let p = Project::sealed();
    p.verify_date(&date(2)).assert().success().stdout(predicate::str::contains("verified"));
    fs::write(p.log_path(2), "tampered\n").unwrap();
    assert_fails_with(&mut p.verify_date(&date(2)), "mismatched");
    p.verify_date(&date(3)).assert().success();
}

#[test]
fn verify_date_rejects_invalid_dates() {
    let p = Project::sealed();
    for bad in ["notadate", "2025-13-01", "2025-02-30", "12/01/2025", ""] {
        assert_fails_with(&mut p.verify_date(bad), "invalid date");
    }
}

#[test]
fn verify_date_reports_a_deleted_sealed_log() {
    let p = Project::sealed();
    fs::remove_file(p.log_path(1)).unwrap();
    assert_fails_with(&mut p.verify_date(&date(1)), "missing");
}

#[test]
fn verify_date_on_a_day_without_activity_passes() {
    let p = Project::sealed();
    p.verify_date(&date(20)).assert().success();
}

#[test]
fn verify_date_flags_an_unsealed_log_even_with_an_empty_ledger() {
    let p = Project::init();
    p.write_log(4, "{\"event\":\"never sealed\"}\n");
    assert_fails_with(&mut p.verify_date(&date(4)), "unsealed");
}

// ---------------------------------------------------------------------------
// Concurrency
// ---------------------------------------------------------------------------

#[test]
fn concurrent_runs_do_not_crash_or_corrupt_the_ledger() {
    let p = Project::init();
    for days_ago in 1..=30 {
        p.write_log(days_ago, &format!("{{\"n\":{days_ago}}}\n"));
    }
    let bin = assert_cmd::cargo::cargo_bin("pipa");
    let children: Vec<_> = (0..12)
        .map(|_| {
            std::process::Command::new(&bin)
                .current_dir(p.path())
                .arg("health")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "concurrent run failed with {:?}: {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    p.verify().assert().success();
    let leftovers: Vec<_> = fs::read_dir(p.path().join("logs"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");
}
