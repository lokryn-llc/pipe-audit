"""Verify a pipa-sealed ledger with the merkle-tree reference implementation.

Usage: python check.py <pipa project dir> <anchor dir> <merkle-tree checkout | -> <out.json>

With "-" instead of a checkout (e.g. merkle-tree installed from PyPI), the
vectors are not compared file to file, only replayed through merkle_tree.

Everything here is recomputed with merkle_tree (Python) from what pipa wrote
on disk; nothing is taken from pipa's own verifier. It also writes an
interop file in merkle-tree's spec/vectors.json shape, so the Go checker in
merkle-tree/spec/interop (golang.org/x/mod/sumdb/{note,tlog}) can verify the
same signatures and proofs independently.

Record content, from pipe-audit's ledger format 1: the fields
["pipe-audit/seal/1", sealed_at, file, sha256], each as a big-endian u32
byte length followed by its UTF-8 bytes.
"""

from __future__ import annotations

import hashlib
import json
import struct
import sys
from pathlib import Path

from merkle_tree import Hasher
from merkle_tree.checkpoint import CheckpointError, Verifier, open_checkpoint

GENESIS = "0" * 64
TAG = "pipe-audit/seal/1"

project, anchor, out = (Path(a) for a in (sys.argv[1], sys.argv[2], sys.argv[4]))
mt = Path(sys.argv[3]) if sys.argv[3] != "-" else "-"
failures: list[str] = []


def check(ok: bool, what: str) -> None:
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        failures.append(what)


def content(sealed_at: str, file: str, sha256: str) -> bytes:
    buf = b""
    for field in (TAG, sealed_at, file, sha256):
        raw = field.encode()
        buf += struct.pack(">I", len(raw)) + raw
    return buf


# 1. Both repos pin the same format 1 test vectors.
ours = json.loads((Path(__file__).parents[2] / "pipa-core/spec/ledger/vectors.json").read_text(encoding="utf-8"))
if mt != "-":
    theirs = json.loads((Path(mt) / "spec/vectors.json").read_text(encoding="utf-8"))
    check(ours == theirs, "pipe-audit and merkle-tree carry identical format 1 vectors")

# 1b. The merkle_tree in use reproduces pipe-audit's pinned vectors.
v_hashes = [r["record_hash"] for r in ours["records"]]
check(
    all(Hasher.leaf_hash(r["prev_hash"], bytes.fromhex(r["content_hex"])) == r["record_hash"] for r in ours["records"]),
    "vectors: record hashes reproduce",
)
check(
    all(Hasher.compute_merkle_root(v_hashes[: int(n)]) == root for n, root in ours["roots"].items()),
    "vectors: roots reproduce",
)
check(
    all(Hasher.inclusion_proof(v_hashes[: p["tree_size"]], p["index"]) == p["path"] for p in ours["inclusion"]),
    "vectors: inclusion proofs reproduce",
)
check(
    all(Hasher.consistency_proof(v_hashes[: p["new_size"]], p["old_size"]) == p["path"] for p in ours["consistency"] if 0 < p["old_size"] < p["new_size"]),
    "vectors: consistency proofs reproduce",
)
v_verifier = Verifier(ours["signer"]["vkey"])
check(
    all(open_checkpoint(c["note"], [v_verifier]).root == c["root"] for c in ours["checkpoints"]),
    "vectors: signed checkpoints open",
)

# 2. Hash chain: recompute every record_hash from its content.
logs = project / "logs"
records = [json.loads(line) for line in (logs / "ledger.jsonl").read_text(encoding="utf-8").splitlines() if line]
check(len(records) >= 3, f"ledger has {len(records)} records")
prev = GENESIS
for i, r in enumerate(records):
    check(r["prev_hash"] == prev, f"record {i} links to the previous record")
    want = Hasher.leaf_hash(r["prev_hash"], content(r["sealed_at"], r["file"], r["sha256"]))
    check(r["record_hash"] == want, f"record {i} hash matches merkle_tree.Hasher.leaf_hash")
    log = logs / r["file"]
    check(hashlib.sha256(log.read_bytes()).hexdigest() == r["sha256"], f"record {i} seals {r['file']} as it is on disk")
    prev = r["record_hash"]
hashes = [r["record_hash"] for r in records]

# 3. The live checkpoint: signature, size and root.
vkey = (project / "config/ledger.vkey").read_text(encoding="utf-8").strip()
verifier = Verifier(vkey)
cp = open_checkpoint((logs / "checkpoint").read_text(encoding="utf-8"), [verifier])
check(cp.size == len(records), f"checkpoint size {cp.size} == ledger length")
check(cp.root == Hasher.compute_merkle_root(hashes), "checkpoint root == merkle_tree root over the ledger")

# 4. Every anchored checkpoint verifies and is consistent with the live one.
notes = sorted(anchor.glob("*.note"), key=lambda p: int(p.stem))
check(len(notes) >= 2, f"{len(notes)} anchored checkpoints")
anchored = {}
for p in notes:
    a = open_checkpoint(p.read_text(encoding="utf-8"), [verifier])
    anchored[a.size] = (a, p.read_text(encoding="utf-8"))
    check(a.size == int(p.stem), f"anchor {p.name} has size {a.size}")
    want = Hasher.compute_merkle_root(hashes[: a.size]) if a.size else hashlib.sha256(b"").hexdigest()
    check(a.root == want, f"anchor {a.size} root matches the ledger prefix")
    if 0 < a.size < cp.size:
        proof = Hasher.consistency_proof(hashes, a.size)
        check(Hasher.verify_consistency(a.size, cp.size, a.root, cp.root, proof), f"consistency {a.size} -> {cp.size}")

# 5. Inclusion of every record against the live root.
for i, h in enumerate(hashes):
    proof = Hasher.inclusion_proof(hashes, i)
    check(Hasher.verify_inclusion(h, i, cp.size, proof, cp.root), f"inclusion of record {i} in tree {cp.size}")

# 6. Negative controls: a forged field or signature must not verify.
forged = dict(records[0], sha256="00" * 32)
check(
    Hasher.leaf_hash(forged["prev_hash"], content(forged["sealed_at"], forged["file"], forged["sha256"]))
    != records[0]["record_hash"],
    "forged sha256 changes the record hash",
)
bad = (logs / "checkpoint").read_text(encoding="utf-8").replace(f"\n{cp.size}\n", f"\n{cp.size + 1}\n", 1)
try:
    open_checkpoint(bad, [verifier])
    check(False, "altered checkpoint is rejected")
except CheckpointError:
    check(True, "altered checkpoint is rejected")

# 7. Interop file for the Go checker (x/mod/sumdb).
sizes = sorted(set(anchored) | {cp.size})
roots = {str(s): (anchored[s][0].root if s in anchored else cp.root) for s in sizes}
interop = {
    "signer": {"vkey": vkey},
    "checkpoints": [{"size": s, "note": anchored[s][1]} for s in sorted(anchored)]
    + [{"size": cp.size, "note": (logs / "checkpoint").read_text(encoding="utf-8")}],
    "records": [{"record_hash": h} for h in hashes],
    "roots": roots,
    "inclusion": [
        {"index": i, "tree_size": s, "path": Hasher.inclusion_proof(hashes[:s], i)}
        for s in sizes if s for i in range(s)
    ],
    "consistency": [
        {"old_size": o, "new_size": n, "path": Hasher.consistency_proof(hashes[:n], o)}
        for o in sizes for n in sizes if 0 < o < n
    ],
}
out.write_text(json.dumps(interop, indent=1))

print(f"\n{len(failures)} failure(s)")
sys.exit(1 if failures else 0)
