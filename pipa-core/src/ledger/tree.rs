//! Lokryn ledger format 1: record hashes and the RFC 9162 Merkle tree.
//!
//! Spec: `merkle-tree` repository, `SPEC.md` at commit
//! d647ca8cf73301e206e4dec0b276e0707362b343. Test vectors from that commit
//! are vendored in `spec/ledger/vectors.json`.

use sha2::{Digest, Sha256};

/// A 32-byte SHA-256 hash.
pub type Hash = [u8; 32];

/// `prev_hash` of the first record.
pub const GENESIS: Hash = [0u8; 32];

/// `record_hash[i] = SHA-256(0x00 || prev_hash[i] || content[i])`
pub fn record_hash(prev: &Hash, content: &[u8]) -> Hash {
    let mut h = Sha256::new();
    h.update([0x00]);
    h.update(prev);
    h.update(content);
    h.finalize().into()
}

/// Interior node: `SHA-256(0x01 || left || right)`.
fn node(left: &Hash, right: &Hash) -> Hash {
    let mut h = Sha256::new();
    h.update([0x01]);
    h.update(left);
    h.update(right);
    h.finalize().into()
}

/// `MTH({}) = SHA-256("")`
pub fn empty_root() -> Hash {
    Sha256::digest(b"").into()
}

/// Largest power of two strictly smaller than `n` (n >= 2).
fn split(n: usize) -> usize {
    debug_assert!(n >= 2);
    1 << (usize::BITS - 1 - (n - 1).leading_zeros())
}

/// RFC 9162 Merkle tree hash over leaf hashes.
pub fn root(leaves: &[Hash]) -> Hash {
    match leaves.len() {
        0 => empty_root(),
        1 => leaves[0],
        n => {
            let k = split(n);
            node(&root(&leaves[..k]), &root(&leaves[k..]))
        }
    }
}

/// RFC 9162 section 2.1.3.1 audit path for leaf `index` in `leaves`.
pub fn inclusion_proof(index: usize, leaves: &[Hash]) -> Option<Vec<Hash>> {
    if index >= leaves.len() {
        return None;
    }
    fn path(m: usize, d: &[Hash]) -> Vec<Hash> {
        if d.len() <= 1 {
            return Vec::new();
        }
        let k = split(d.len());
        if m < k {
            let mut p = path(m, &d[..k]);
            p.push(root(&d[k..]));
            p
        } else {
            let mut p = path(m - k, &d[k..]);
            p.push(root(&d[..k]));
            p
        }
    }
    Some(path(index, leaves))
}

/// RFC 9162 section 2.1.3.2: does `proof` show `leaf` at `index` in a tree
/// of `size` with `root`?
pub fn verify_inclusion(index: u64, size: u64, leaf: &Hash, proof: &[Hash], root: &Hash) -> bool {
    if index >= size {
        return false;
    }
    let (mut fn_, mut sn) = (index, size - 1);
    let mut r = *leaf;
    for p in proof {
        if sn == 0 {
            return false;
        }
        if fn_ & 1 == 1 || fn_ == sn {
            r = node(p, &r);
            if fn_ & 1 == 0 {
                while fn_ & 1 == 0 && fn_ != 0 {
                    fn_ >>= 1;
                    sn >>= 1;
                }
            }
        } else {
            r = node(&r, p);
        }
        fn_ >>= 1;
        sn >>= 1;
    }
    sn == 0 && r == *root
}

/// RFC 9162 section 2.1.4.1 consistency proof from the first `old` leaves to
/// all of `leaves`.
pub fn consistency_proof(old: usize, leaves: &[Hash]) -> Option<Vec<Hash>> {
    if old > leaves.len() {
        return None;
    }
    if old == 0 || old == leaves.len() {
        return Some(Vec::new());
    }
    fn subproof(m: usize, d: &[Hash], whole: bool) -> Vec<Hash> {
        let n = d.len();
        if m == n {
            return if whole { Vec::new() } else { vec![root(d)] };
        }
        let k = split(n);
        if m <= k {
            let mut p = subproof(m, &d[..k], whole);
            p.push(root(&d[k..]));
            p
        } else {
            let mut p = subproof(m - k, &d[k..], false);
            p.push(root(&d[..k]));
            p
        }
    }
    Some(subproof(old, leaves, true))
}

/// RFC 9162 section 2.1.4.2: does `proof` show the tree of `old_size` with
/// `old_root` is a prefix of the tree of `new_size` with `new_root`?
pub fn verify_consistency(
    old_size: u64,
    new_size: u64,
    old_root: &Hash,
    new_root: &Hash,
    proof: &[Hash],
) -> bool {
    if old_size > new_size {
        return false;
    }
    if old_size == new_size {
        return proof.is_empty() && old_root == new_root;
    }
    if old_size == 0 {
        return proof.is_empty();
    }
    let mut proof: Vec<Hash> = proof.to_vec();
    if old_size.is_power_of_two() {
        proof.insert(0, *old_root);
    }
    if proof.is_empty() {
        return false;
    }
    let (mut fn_, mut sn) = (old_size - 1, new_size - 1);
    while fn_ & 1 == 1 {
        fn_ >>= 1;
        sn >>= 1;
    }
    let (mut fr, mut sr) = (proof[0], proof[0]);
    for c in &proof[1..] {
        if sn == 0 {
            return false;
        }
        if fn_ & 1 == 1 || fn_ == sn {
            fr = node(c, &fr);
            sr = node(c, &sr);
            if fn_ & 1 == 0 {
                while fn_ & 1 == 0 && fn_ != 0 {
                    fn_ >>= 1;
                    sn >>= 1;
                }
            }
        } else {
            sr = node(&sr, c);
        }
        fn_ >>= 1;
        sn >>= 1;
    }
    sn == 0 && fr == *old_root && sr == *new_root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::vectors::{Vectors, h};

    #[test]
    fn records_match_vectors() {
        let v = Vectors::load();
        let mut prev = GENESIS;
        for r in &v.records {
            assert_eq!(h(&r.prev_hash), prev);
            let rh = record_hash(&prev, &hex::decode(&r.content_hex).unwrap());
            assert_eq!(rh, h(&r.record_hash));
            prev = rh;
        }
    }

    #[test]
    fn roots_match_vectors() {
        let v = Vectors::load();
        let leaves = v.leaves();
        assert_eq!(
            root(&[]),
            h("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        for (size, want) in &v.roots {
            let n: usize = size.parse().unwrap();
            assert_eq!(root(&leaves[..n]), h(want), "size {n}");
        }
    }

    #[test]
    fn inclusion_proofs_match_vectors_and_verify() {
        let v = Vectors::load();
        let leaves = v.leaves();
        for c in &v.inclusion {
            let d = &leaves[..c.tree_size];
            let want: Vec<Hash> = c.path.iter().map(|x| h(x)).collect();
            assert_eq!(inclusion_proof(c.index, d).unwrap(), want);
            let r = root(d);
            assert!(verify_inclusion(
                c.index as u64,
                c.tree_size as u64,
                &d[c.index],
                &want,
                &r
            ));
            // a tampered path fails
            if let Some(first) = want.first() {
                let mut bad = want.clone();
                bad[0] = node(first, first);
                assert!(!verify_inclusion(
                    c.index as u64,
                    c.tree_size as u64,
                    &d[c.index],
                    &bad,
                    &r
                ));
            }
        }
    }

    #[test]
    fn consistency_proofs_match_vectors_and_verify() {
        let v = Vectors::load();
        let leaves = v.leaves();
        for c in &v.consistency {
            let want: Vec<Hash> = c.path.iter().map(|x| h(x)).collect();
            let d = &leaves[..c.new_size];
            assert_eq!(consistency_proof(c.old_size, d).unwrap(), want);
            let (o, n) = (root(&leaves[..c.old_size]), root(d));
            assert!(verify_consistency(
                c.old_size as u64,
                c.new_size as u64,
                &o,
                &n,
                &want
            ));
            if c.old_size != c.new_size {
                assert!(!verify_consistency(
                    c.old_size as u64,
                    c.new_size as u64,
                    &n,
                    &o,
                    &want
                ));
            }
        }
    }

    #[test]
    fn every_size_pair_round_trips() {
        let leaves: Vec<Hash> = (0..33u8).map(|i| record_hash(&GENESIS, &[i])).collect();
        for n in 0..=leaves.len() {
            let d = &leaves[..n];
            let r = root(d);
            for i in 0..n {
                let p = inclusion_proof(i, d).unwrap();
                assert!(
                    verify_inclusion(i as u64, n as u64, &d[i], &p, &r),
                    "incl {i}/{n}"
                );
            }
            for m in 0..=n {
                let p = consistency_proof(m, d).unwrap();
                assert!(
                    verify_consistency(m as u64, n as u64, &root(&leaves[..m]), &r, &p),
                    "cons {m}/{n}"
                );
            }
        }
    }
}
