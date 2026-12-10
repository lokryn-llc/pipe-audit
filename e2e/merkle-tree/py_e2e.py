"""Python-only joint e2e: the pipe-audit bindings seal a project, and the
merkle_tree package verifies it. Uses whatever pipe_audit and merkle_tree are
installed, so it runs against PyPI releases as well as local builds, on any
OS (no pipa binary, Go or bash needed).

Usage: python py_e2e.py [merkle-tree checkout | -]
"""

from __future__ import annotations

import datetime as dt
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import pipe_audit

HERE = Path(__file__).resolve().parent
MT = sys.argv[1] if len(sys.argv) > 1 else "-"
if MT != "-":
    MT = str(Path(MT).resolve())  # the script changes directory below


def log_name(days_ago: int) -> str:
    day = dt.datetime.now(dt.timezone.utc).date() - dt.timedelta(days=days_ago)
    return f"audit-{day:%Y-%m-%d}.jsonl"


def check(project: Path, anchor: Path, out: Path) -> int:
    cmd = [sys.executable, str(HERE / "check.py"), str(project), str(anchor), MT, str(out)]
    return subprocess.run(cmd).returncode


# ignore_cleanup_errors: on Windows the native module can still hold a log open.
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
    work = Path(tmp)
    project, anchor = work / "project", work / "anchor"
    project.mkdir()
    anchor.mkdir()
    os.environ["PIPA_LEDGER_ANCHOR"] = str(anchor)
    os.chdir(project)

    print("pipe_audit", getattr(pipe_audit, "__version__", "?"), "from", pipe_audit.__file__)
    pipe_audit.init()
    for days_ago in (6, 5, 4, 3, 2, 1):
        (project / "logs" / log_name(days_ago)).write_text(f'{{"event":"e2e","ago":{days_ago}}}\n')
        outcome = pipe_audit.run("example")  # logs an event, which seals the older log
        assert outcome.passed, outcome
    print("anchored:", sorted(p.name for p in anchor.iterdir()))

    report = pipe_audit.verify_logs(anchor=str(anchor))
    assert report.valid and report.verified == 6 and not report.mismatched, report
    assert pipe_audit.verifier_key() == (project / "config/ledger.vkey").read_text().strip()

    assert check(project, anchor, work / "interop.json") == 0, "merkle_tree rejected pipa's ledger"

    tampered = work / "tampered"
    shutil.copytree(project, tampered)
    with open(tampered / "logs" / log_name(4), "a") as f:
        f.write('{"event":"forged"}\n')
    os.chdir(tampered)
    report = pipe_audit.verify_logs(anchor=str(anchor))
    assert not report.valid and report.mismatched == 1, report
    assert check(tampered, anchor, work / "x.json") != 0, "merkle_tree missed an edited sealed log"
    os.chdir(HERE)  # leave the temp dir so it can be removed (Windows)

print("PASS: bindings sealed, merkle_tree verified, tampering caught")
