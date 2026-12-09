# E2E with merkle-tree

`run.sh` is the release gate for Lokryn ledger format 1 across pipe-audit and
[merkle-tree](https://github.com/lokryn-llc/merkle-tree). It:

1. builds `pipa`, runs `pipa init` and the example contract;
2. seals six daily logs one at a time, with `PIPA_LEDGER_ANCHOR` set, so the
   anchor holds a signed checkpoint at every size from 0 to 6;
3. runs the Python bindings (`pipe_audit.run`, `verify_logs`, `verifier_key`)
   on the same project;
4. `check.py` recomputes every record hash, the Merkle roots, and inclusion
   and consistency proofs with merkle-tree's Python package, verifies each
   checkpoint signature, and checks both repos pin identical vectors;
5. merkle-tree's Go checker (`golang.org/x/mod/sumdb/{note,tlog}`) verifies
   pipa's signed checkpoints against those proofs;
6. edits a sealed log and rolls the ledger back, and checks that `pipa` and
   `check.py` both catch it.

```bash
git clone https://github.com/lokryn-llc/merkle-tree ../merkle-tree
python -m venv .venv && . .venv/bin/activate
pip install maturin "../merkle-tree[sign]" && (cd python && maturin develop)
PYTHON=python e2e/merkle-tree/run.sh ../merkle-tree
```

CI runs it on every PR (`.github/workflows/e2e.yml`) against the merkle-tree
commit whose vectors pipe-audit pins.

`py_e2e.py` is the same check using only Python: the `pipe_audit` bindings
seal the project and the installed `merkle_tree` verifies it, so it runs on
any OS against local builds or PyPI releases. `.github/workflows/pypi-smoke.yml`
runs it, the bindings tests and the conformance suite against the packages
installed from PyPI after each release, weekly, and on demand.
