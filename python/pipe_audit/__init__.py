"""Pipe Audit for Python: bindings to the Rust core that powers the ``pipa`` CLI.

Contracts, results and the audit log are identical to the CLI's, because the
same engine runs underneath.

    import pipe_audit

    problems = pipe_audit.check_contract(open("contracts/users.toml").read())
    results = pipe_audit.validate(df, open("contracts/users.toml").read())
    outcome = pipe_audit.run("users")          # fetch, validate, route, log
    report = pipe_audit.verify_logs()          # check the sealed audit log
"""

from __future__ import annotations

import getpass
import io
import json
import socket
from dataclasses import dataclass, field
from typing import Any

from importlib.metadata import version as _dist_version

from . import _native

__version__: str = _dist_version("pipe-audit")

__all__ = [
    "SPEC_VERSION",
    "ContractError",
    "LogReport",
    "RuleResult",
    "RunOutcome",
    "SpecError",
    "check_contract",
    "init",
    "json_schema",
    "run",
    "validate",
    "validate_bytes",
    "verifier_key",
    "verify_logs",
]

SPEC_VERSION: int = _native.SPEC_VERSION


class ContractError(ValueError):
    """The contract is not valid TOML or breaks contract spec v1."""


@dataclass(frozen=True)
class SpecError:
    """One problem in a contract (see ``check_contract``)."""

    code: str
    path: str
    message: str
    suggestion: str | None = None

    def __str__(self) -> str:
        text = f"{self.path}: {self.message}"
        if self.suggestion:
            text += f" (did you mean `{self.suggestion}`?)"
        return text


@dataclass(frozen=True)
class RuleResult:
    """The outcome of one rule: ``pass``, ``fail`` or ``skipped``."""

    column: str
    rule: str
    result: str
    details: str | None = None


@dataclass(frozen=True)
class RunOutcome:
    passed: bool
    pass_count: int
    fail_count: int
    results: list[RuleResult] = field(default_factory=list)


@dataclass(frozen=True)
class LogReport:
    valid: bool
    verified: int
    mismatched: int
    missing: int
    unsealed: int
    files: list[dict[str, str]]
    error: str | None = None


def _results(items: list[dict[str, Any]]) -> list[RuleResult]:
    return [RuleResult(**r) for r in items]


def check_contract(toml_text: str) -> list[SpecError]:
    """Every problem in a contract, with "did you mean" suggestions.

    An empty list means the contract is valid. Raises ``ContractError`` if
    the text is not valid TOML.
    """
    try:
        raw = _native.check_contract(toml_text)
    except ValueError as e:
        raise ContractError(str(e)) from None
    return [SpecError(**e) for e in json.loads(raw)]


def json_schema() -> dict[str, Any]:
    """The JSON Schema for contract spec v1."""
    schema: dict[str, Any] = json.loads(_native.json_schema())
    return schema


def validate_bytes(data: bytes, extension: str, contract_toml: str) -> list[RuleResult]:
    """Validate CSV or Parquet bytes against contract text. No I/O or logging."""
    try:
        raw = _native.validate_bytes(data, extension, contract_toml)
    except ValueError as e:
        raise ContractError(str(e)) from None
    return _results(json.loads(raw))


def validate(df: Any, contract_toml: str) -> list[RuleResult]:
    """Validate a Polars DataFrame against contract text. No I/O or logging."""
    buf = io.BytesIO()
    df.write_parquet(buf)
    return validate_bytes(buf.getvalue(), "parquet", contract_toml)


def run(contract: str, user: str | None = None, host: str | None = None) -> RunOutcome:
    """Run ``contracts/<contract>.toml`` from the working directory, as ``pipa run``."""
    raw = _native.run_contract(contract, user or getpass.getuser(), host or socket.gethostname())
    d = json.loads(raw)
    return RunOutcome(d["passed"], d["pass_count"], d["fail_count"], _results(d["results"]))


def verify_logs(
    date: str | None = None, vkeys: list[str] | None = None, anchor: str | None = None
) -> LogReport:
    """Verify ``logs/`` against the sealed ledger, as ``pipa logs verify``."""
    return LogReport(**json.loads(_native.verify_logs(date, vkeys or [], anchor)))


def verifier_key() -> str:
    """This project's ledger verifier key (vkey)."""
    key: str = _native.verifier_key()
    return key


def init() -> str:
    """Scaffold a project (contracts/, data/, logs/, keys) here, as ``pipa init``."""
    message: str = _native.init_project()
    return message
