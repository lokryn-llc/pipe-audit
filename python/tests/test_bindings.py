"""The Python bindings run the shared spec v1 conformance suite and the
same end-to-end flow as the CLI."""

from __future__ import annotations

import json
import tomllib
from pathlib import Path

import polars as pl
import pytest

import pipe_audit

SPEC = Path(__file__).parents[2] / "pipa-core" / "spec" / "v1"
CASES = sorted(p for p in (SPEC / "conformance").iterdir() if p.is_dir())


def test_suite_is_present():
    assert len(CASES) >= 25


@pytest.mark.parametrize("case", CASES, ids=lambda p: p.name)
def test_conformance(case: Path):
    contract = (case / "contract.toml").read_text(encoding="utf-8")
    expected = json.loads((case / "expected.json").read_text(encoding="utf-8"))
    if "errors" in expected:
        got = [
            {"code": e.code, "path": e.path, **({"suggestion": e.suggestion} if e.suggestion else {})}
            for e in pipe_audit.check_contract(contract)
        ]
        assert got == expected["errors"]
        if expected["errors"]:
            with pytest.raises(pipe_audit.ContractError):
                pipe_audit.validate_bytes(b"a\n1\n", "csv", contract)
    if "results" in expected:
        results = pipe_audit.validate_bytes((case / "data.csv").read_bytes(), "csv", contract)
        got = [{"column": r.column, "rule": r.rule, "result": r.result} for r in results]
        assert got == expected["results"]


def test_json_schema_matches_checked_in_copy():
    on_disk = json.loads((SPEC / "contract.schema.json").read_text(encoding="utf-8"))
    assert pipe_audit.json_schema() == on_disk


def test_invalid_toml_raises_contract_error():
    with pytest.raises(pipe_audit.ContractError):
        pipe_audit.check_contract("[contract\nname=")


def test_validate_dataframe():
    contract = (CASES[0].parent / "results_column_rules" / "contract.toml").read_text()
    df = pl.read_csv(CASES[0].parent / "results_column_rules" / "data.csv")
    via_df = pipe_audit.validate(df, contract)
    assert {(r.column, r.rule) for r in via_df} >= {("id", "unique"), ("email", "not_null")}
    assert next(r for r in via_df if r.rule == "unique").result == "fail"


CONTRACT = """
[contract]
name = "people"
version = "1.0"

[[columns]]
name = "id"
validation = [{ rule = "unique" }]

[source]
type = "local"
location = "input.csv"

[destination]
type = "local"
location = "out"

[quarantine]
type = "local"
location = "quarantine"
"""


def test_run_routes_and_logs_then_verify(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    pipe_audit.init()
    (tmp_path / "contracts" / "people.toml").write_text(CONTRACT)
    (tmp_path / "input.csv").write_text("id\n1\n2\n")

    outcome = pipe_audit.run("people", user="tester", host="test-host")
    assert outcome.passed and outcome.fail_count == 0
    assert len(list((tmp_path / "out").iterdir())) == 1

    (tmp_path / "input.csv").write_text("id\n1\n1\n")
    outcome = pipe_audit.run("people", user="tester", host="test-host")
    assert not outcome.passed
    assert len(list((tmp_path / "quarantine").iterdir())) == 1

    log = next((tmp_path / "logs").glob("audit-*.jsonl")).read_text()
    assert "movement_quarantine" in log and "tester" in log

    report = pipe_audit.verify_logs()
    assert report.valid, report
    assert pipe_audit.verifier_key() in (tmp_path / "config" / "ledger.vkey").read_text()


def test_verify_logs_flags_an_edited_sealed_log(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    logs = tmp_path / "logs"
    logs.mkdir()
    pipe_audit.verify_logs()  # first logged event starts the ledger
    old = logs / "audit-2000-01-01.jsonl"
    old.write_text('{"event":"x"}\n')
    assert not pipe_audit.verify_logs().valid  # logged before the ledger: never sealed
