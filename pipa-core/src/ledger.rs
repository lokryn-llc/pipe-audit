//! Lokryn ledger format 1 (shared with the `merkle-tree` repository).
//!
//! - `tree`: record hashes, RFC 9162 Merkle tree, inclusion and consistency proofs.
//! - `note`: C2SP signed notes and tlog checkpoints with Ed25519 keys.
pub mod note;
pub mod tree;

#[cfg(test)]
pub(crate) mod vectors {
    //! The format 1 test vectors, pinned to merkle-tree commit d647ca8.
    use super::tree::Hash;
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[derive(Deserialize)]
    pub struct Record {
        pub content_hex: String,
        pub prev_hash: String,
        pub record_hash: String,
    }
    #[derive(Deserialize)]
    pub struct Inclusion {
        pub index: usize,
        pub tree_size: usize,
        pub path: Vec<String>,
    }
    #[derive(Deserialize)]
    pub struct Consistency {
        pub old_size: usize,
        pub new_size: usize,
        pub path: Vec<String>,
    }
    #[derive(Deserialize)]
    pub struct SignerDef {
        pub origin: String,
        pub ed25519_private_key_hex: String,
        pub vkey: String,
    }
    #[derive(Deserialize)]
    pub struct CheckpointDef {
        pub size: u64,
        pub root: String,
        pub note: String,
    }
    #[derive(Deserialize)]
    pub struct Vectors {
        pub format: u32,
        pub records: Vec<Record>,
        pub roots: BTreeMap<String, String>,
        pub inclusion: Vec<Inclusion>,
        pub consistency: Vec<Consistency>,
        pub signer: SignerDef,
        pub checkpoints: Vec<CheckpointDef>,
    }

    impl Vectors {
        pub fn load() -> Self {
            let v: Vectors =
                serde_json::from_str(include_str!("../spec/ledger/vectors.json")).unwrap();
            assert_eq!(v.format, 1);
            v
        }
        pub fn leaves(&self) -> Vec<Hash> {
            self.records.iter().map(|r| h(&r.record_hash)).collect()
        }
    }

    pub fn h(hex_str: &str) -> Hash {
        hex::decode(hex_str).unwrap().try_into().unwrap()
    }
}
