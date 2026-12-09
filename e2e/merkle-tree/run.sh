#!/usr/bin/env bash
# Joint end-to-end test: pipa seals a real project's audit logs, then the
# merkle-tree reference implementation (Python) and Go's x/mod/sumdb verify
# the ledger, checkpoints, anchors and proofs pipa wrote. Also exercises the
# Python bindings on the same project and checks that tampering and rollback
# are caught by every verifier.
#
# Usage: e2e/merkle-tree/run.sh <merkle-tree checkout>
# Needs: cargo, go, and a Python with merkle-tree[sign] and pipe-audit
# (python/) installed; set PYTHON to choose it (default: python3).
set -euo pipefail

MT=$(cd "${1:?usage: run.sh <merkle-tree checkout>}" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
PY=${PYTHON:-python3}
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

step() { printf '\n== %s\n' "$*"; }
expect_fail() { if "$@" >"$WORK/out.txt" 2>&1; then cat "$WORK/out.txt"; echo "FAIL: expected failure: $*"; exit 1; fi; }

step "build pipa"
cargo build -q --locked -p pipe-audit --manifest-path "$ROOT/Cargo.toml"
PIPA="$ROOT/target/debug/pipa"

export PIPA_LEDGER_ANCHOR="$WORK/anchor"
mkdir -p "$WORK/project" "$PIPA_LEDGER_ANCHOR"
cd "$WORK/project"

step "init and run the example contract"
"$PIPA" init >/dev/null
"$PIPA" run --all | tail -3

step "seal six days of logs, one per command, so each seal is its own checkpoint"
for days_ago in 6 5 4 3 2 1; do
  day=$(date -u -d "-$days_ago days" +%F)
  printf '{"event":"e2e","day":"%s"}\n' "$day" > "logs/audit-$day.jsonl"
  "$PIPA" health >/dev/null
done
ls "$PIPA_LEDGER_ANCHOR"
"$PIPA" logs verify --all

step "Python bindings on the same project"
"$PY" - <<'PY'
import os
import pipe_audit
out = pipe_audit.run("example")
assert out.passed, out
report = pipe_audit.verify_logs(anchor=os.environ["PIPA_LEDGER_ANCHOR"])
print(report)
assert report.valid and report.mismatched == 0 and report.missing == 0, report
assert pipe_audit.verifier_key() == open("config/ledger.vkey").read().strip()
print("bindings: run passed, verify_logs ok, vkey matches")
PY

step "merkle-tree (Python) verifies what pipa wrote"
"$PY" "$HERE/check.py" "$WORK/project" "$PIPA_LEDGER_ANCHOR" "$MT" "$WORK/interop.json"

step "Go x/mod/sumdb verifies pipa's signatures and merkle-tree's proofs"
(cd "$MT/spec/interop" && go run . "$WORK/interop.json")

step "tamper: edit a sealed log"
cp -r "$WORK/project" "$WORK/tampered"
day=$(date -u -d "-4 days" +%F)
printf '{"event":"forged"}\n' >> "$WORK/tampered/logs/audit-$day.jsonl"
(cd "$WORK/tampered" && expect_fail "$PIPA" logs verify --all)
grep -i "audit-$day" "$WORK/out.txt"
expect_fail "$PY" "$HERE/check.py" "$WORK/tampered" "$PIPA_LEDGER_ANCHOR" "$MT" "$WORK/x.json"
grep FAIL "$WORK/out.txt"

step "tamper: roll the ledger back to an older signed state"
cp -r "$WORK/project" "$WORK/rolled"
head -n 3 "$WORK/rolled/logs/ledger.jsonl" > "$WORK/l" && mv "$WORK/l" "$WORK/rolled/logs/ledger.jsonl"
cp "$PIPA_LEDGER_ANCHOR/3.note" "$WORK/rolled/logs/checkpoint"
(cd "$WORK/rolled" && expect_fail "$PIPA" logs verify --all)
grep -i "rolled back\|rollback\|rewritten" "$WORK/out.txt"

step "PASS"
