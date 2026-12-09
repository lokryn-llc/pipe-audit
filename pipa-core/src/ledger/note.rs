//! C2SP signed notes and tlog checkpoints with Ed25519 log keys.
//!
//! - Checkpoint text is exactly three lines (origin, size, base64 root);
//!   extension lines are rejected.
//! - Signature line: `— <key name> <base64(key_id || signature)>`.
//! - `key_id = SHA-256(name || "\n" || 0x01 || public_key)[..4]`.
//! - Verifier key (vkey): `name+<key_id hex>+base64(0x01 || public_key)`.
//! - Signer key (skey), as Go's `sumdb/note`:
//!   `PRIVATE+KEY+name+<key_id hex>+base64(0x01 || seed)`.

use super::tree::Hash;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signature, Signer as _, SigningKey, Verifier as _, VerifyingKey};
use sha2::{Digest, Sha256};
use std::fmt;

const ED25519: u8 = 0x01;
const MAX_SIGNATURES: usize = 16;

/// A malformed checkpoint, note or key, or no trusted signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteError(pub String);

impl fmt::Display for NoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoteError {}

fn err<T>(msg: impl Into<String>) -> Result<T, NoteError> {
    Err(NoteError(msg.into()))
}

fn b64decode(text: &str) -> Result<Vec<u8>, NoteError> {
    let raw = B64
        .decode(text)
        .map_err(|_| NoteError(format!("invalid base64: {text:?}")))?;
    if B64.encode(&raw) != text {
        return err(format!("non-canonical base64: {text:?}"));
    }
    Ok(raw)
}

fn check_key_name(name: &str) -> Result<(), NoteError> {
    if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c == '+') {
        return err(format!("invalid key name: {name:?}"));
    }
    Ok(())
}

fn key_id(name: &str, public_key: &[u8; 32]) -> [u8; 4] {
    let mut h = Sha256::new();
    h.update(name.as_bytes());
    h.update(b"\n");
    h.update([ED25519]);
    h.update(public_key);
    let d = h.finalize();
    [d[0], d[1], d[2], d[3]]
}

/// A log's tree head: origin, record count and Merkle root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub origin: String,
    pub size: u64,
    pub root: Hash,
}

impl Checkpoint {
    /// The three-line note text, ending in a newline.
    pub fn text(&self) -> String {
        format!(
            "{}\n{}\n{}\n",
            self.origin,
            self.size,
            B64.encode(self.root)
        )
    }

    /// Parse checkpoint note text. Extension lines are rejected.
    pub fn parse(text: &str) -> Result<Self, NoteError> {
        let Some(body) = text.strip_suffix('\n') else {
            return err("checkpoint text must end with a newline");
        };
        let lines: Vec<&str> = body.split('\n').collect();
        if lines.len() != 3 {
            return err(format!("expected 3 lines, got {}", lines.len()));
        }
        let (origin, size, root) = (lines[0], lines[1], lines[2]);
        if origin.is_empty() || origin.trim() != origin {
            return err(format!("invalid origin: {origin:?}"));
        }
        if size.is_empty()
            || !size.bytes().all(|b| b.is_ascii_digit())
            || (size != "0" && size.starts_with('0'))
        {
            return err(format!("invalid size: {size:?}"));
        }
        let size: u64 = size
            .parse()
            .map_err(|_| NoteError(format!("invalid size: {size:?}")))?;
        let raw = b64decode(root)?;
        let root: Hash = raw
            .try_into()
            .map_err(|_| NoteError("root is not 32 bytes".into()))?;
        Ok(Checkpoint {
            origin: origin.to_string(),
            size,
            root,
        })
    }
}

/// An Ed25519 log key that signs checkpoints.
pub struct Signer {
    pub name: String,
    key: SigningKey,
    key_id: [u8; 4],
}

impl fmt::Debug for Signer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signer({})", self.verifier_key())
    }
}

impl Signer {
    pub fn from_seed(name: &str, seed: &[u8; 32]) -> Result<Self, NoteError> {
        check_key_name(name)?;
        let key = SigningKey::from_bytes(seed);
        let key_id = key_id(name, key.verifying_key().as_bytes());
        Ok(Signer {
            name: name.to_string(),
            key,
            key_id,
        })
    }

    /// A new random key.
    pub fn generate(name: &str) -> Result<Self, NoteError> {
        let mut seed = [0u8; 32];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut seed);
        Self::from_seed(name, &seed)
    }

    /// Parse an skey: `PRIVATE+KEY+name+keyid+base64(0x01||seed)`.
    pub fn from_skey(skey: &str) -> Result<Self, NoteError> {
        let Some(rest) = skey.trim().strip_prefix("PRIVATE+KEY+") else {
            return err("signing key must start with PRIVATE+KEY+");
        };
        let parts: Vec<&str> = rest.splitn(3, '+').collect();
        if parts.len() != 3 {
            return err("signing key must be PRIVATE+KEY+<name>+<key id>+<key>");
        }
        let raw = b64decode(parts[2])?;
        if raw.len() != 33 || raw[0] != ED25519 {
            return err("signing key is not an Ed25519 key");
        }
        let seed: [u8; 32] = raw[1..].try_into().unwrap();
        let signer = Self::from_seed(parts[0], &seed)?;
        if hex::encode(signer.key_id) != parts[1] {
            return err("signing key id does not match the key");
        }
        Ok(signer)
    }

    /// The skey string; keep it secret.
    pub fn signer_key(&self) -> String {
        let mut raw = vec![ED25519];
        raw.extend_from_slice(self.key.as_bytes());
        format!(
            "PRIVATE+KEY+{}+{}+{}",
            self.name,
            hex::encode(self.key_id),
            B64.encode(raw)
        )
    }

    /// The vkey string verifiers configure.
    pub fn verifier_key(&self) -> String {
        let mut raw = vec![ED25519];
        raw.extend_from_slice(self.key.verifying_key().as_bytes());
        format!(
            "{}+{}+{}",
            self.name,
            hex::encode(self.key_id),
            B64.encode(raw)
        )
    }

    /// Sign a checkpoint as a C2SP signed note.
    pub fn sign(&self, checkpoint: &Checkpoint) -> String {
        let text = checkpoint.text();
        let mut raw = self.key_id.to_vec();
        raw.extend_from_slice(&self.key.sign(text.as_bytes()).to_bytes());
        format!("{text}\n— {} {}\n", self.name, B64.encode(raw))
    }
}

/// A trusted verifier key.
#[derive(Debug, Clone)]
pub struct Verifier {
    pub name: String,
    key_id: [u8; 4],
    key: VerifyingKey,
}

impl Verifier {
    /// Parse a vkey: `name+keyid+base64(0x01||public_key)`.
    pub fn from_vkey(vkey: &str) -> Result<Self, NoteError> {
        let parts: Vec<&str> = vkey.trim().splitn(3, '+').collect();
        if parts.len() != 3 {
            return err(format!("invalid verifier key: {vkey:?}"));
        }
        let (name, id_hex, material) = (parts[0], parts[1], parts[2]);
        check_key_name(name)?;
        let raw = b64decode(material)?;
        if id_hex.len() != 8 || raw.len() != 33 || raw[0] != ED25519 {
            return err(format!("invalid verifier key: {vkey:?}"));
        }
        let public: [u8; 32] = raw[1..].try_into().unwrap();
        let id: [u8; 4] = hex::decode(id_hex)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| NoteError(format!("invalid key id: {id_hex:?}")))?;
        if id != key_id(name, &public) {
            return err("verifier key id does not match the key");
        }
        let key = VerifyingKey::from_bytes(&public)
            .map_err(|_| NoteError("invalid Ed25519 public key".into()))?;
        Ok(Verifier {
            name: name.to_string(),
            key_id: id,
            key,
        })
    }
}

/// Verify a signed note and return its text.
///
/// Signed-note rules: signatures from unknown keys are ignored, a failing
/// signature from a known key rejects the note, and at least one known key
/// must have signed it.
pub fn open_note(note: &str, verifiers: &[Verifier]) -> Result<String, NoteError> {
    if note.chars().any(|c| (c as u32) < 0x20 && c != '\n') {
        return err("note contains control characters");
    }
    if !note.ends_with('\n') {
        return err("note must end with a newline");
    }
    let Some(split) = note.rfind("\n\n") else {
        return err("note has no signature block");
    };
    let (text, sig_block) = (&note[..split + 1], &note[split + 2..]);
    let sig_lines: Vec<&str> = sig_block[..sig_block.len() - 1].split('\n').collect();
    if sig_lines.is_empty() || sig_lines.len() > MAX_SIGNATURES {
        return err("note must carry 1 to 16 signatures");
    }
    let mut verified = false;
    for line in sig_lines {
        let Some(rest) = line.strip_prefix("— ") else {
            return err(format!("malformed signature line: {line:?}"));
        };
        let fields: Vec<&str> = rest.split(' ').collect();
        if fields.len() != 2 {
            return err(format!("malformed signature line: {line:?}"));
        }
        let (name, b64) = (fields[0], fields[1]);
        check_key_name(name)?;
        let raw = b64decode(b64)?;
        if raw.len() < 5 {
            return err("signature too short");
        }
        let Some(v) = verifiers
            .iter()
            .find(|v| v.name == name && v.key_id[..] == raw[..4])
        else {
            continue;
        };
        let ok = Signature::from_slice(&raw[4..])
            .map(|sig| v.key.verify(text.as_bytes(), &sig).is_ok())
            .unwrap_or(false);
        if !ok {
            return err(format!("signature by {name} does not verify"));
        }
        verified = true;
    }
    if !verified {
        return err("no signature from a trusted key");
    }
    Ok(text.to_string())
}

/// Verify a signed checkpoint note and return the checkpoint.
pub fn open_checkpoint(note: &str, verifiers: &[Verifier]) -> Result<Checkpoint, NoteError> {
    Checkpoint::parse(&open_note(note, verifiers)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::tree::root;
    use crate::ledger::vectors::{Vectors, h};

    fn vector_signer(v: &Vectors) -> Signer {
        let seed: [u8; 32] = hex::decode(&v.signer.ed25519_private_key_hex)
            .unwrap()
            .try_into()
            .unwrap();
        Signer::from_seed(&v.signer.origin, &seed).unwrap()
    }

    #[test]
    fn vkey_matches_vectors() {
        let v = Vectors::load();
        assert_eq!(vector_signer(&v).verifier_key(), v.signer.vkey);
    }

    #[test]
    fn signs_vector_checkpoints_byte_for_byte() {
        // Ed25519 is deterministic, so our notes must equal the reference's.
        let v = Vectors::load();
        let s = vector_signer(&v);
        let leaves = v.leaves();
        for c in &v.checkpoints {
            let cp = Checkpoint {
                origin: v.signer.origin.clone(),
                size: c.size,
                root: h(&c.root),
            };
            assert_eq!(cp.root, root(&leaves[..c.size as usize]));
            assert_eq!(s.sign(&cp), c.note, "size {}", c.size);
        }
    }

    #[test]
    fn opens_vector_checkpoints() {
        let v = Vectors::load();
        let vk = Verifier::from_vkey(&v.signer.vkey).unwrap();
        for c in &v.checkpoints {
            let cp = open_checkpoint(&c.note, &[vk.clone()]).unwrap();
            assert_eq!(cp.size, c.size);
            assert_eq!(cp.root, h(&c.root));
        }
    }

    #[test]
    fn rejects_tampering_unknown_keys_and_extensions() {
        let v = Vectors::load();
        let vk = Verifier::from_vkey(&v.signer.vkey).unwrap();
        let note = &v.checkpoints[1].note;

        let tampered = note.replacen("\n7\n", "\n8\n", 1);
        assert!(open_checkpoint(&tampered, &[vk.clone()]).is_err());

        let other = Signer::generate("lokryn.com/other").unwrap();
        let ok = Verifier::from_vkey(&other.verifier_key()).unwrap();
        assert!(
            open_checkpoint(note, &[ok])
                .unwrap_err()
                .0
                .contains("no signature")
        );

        let text = open_note(note, &[vk.clone()]).unwrap();
        assert!(Checkpoint::parse(&format!("{text}extra\n")).is_err());
    }

    #[test]
    fn skey_round_trips() {
        let s = Signer::generate("lokryn.com/pipe-audit/test").unwrap();
        let back = Signer::from_skey(&s.signer_key()).unwrap();
        assert_eq!(back.verifier_key(), s.verifier_key());
        assert!(Signer::from_skey("PRIVATE+KEY+x+00000000+AAAA").is_err());
    }
}
