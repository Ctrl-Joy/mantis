//! AES-256-GCM encryption of stored credentials (key = SHA-256 of
//! `MANTIS_SECRET_KEY`), session token generation and hashing.

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use mantis_core::{MantisError, Result};
use rand::RngCore;
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct Crypto {
    cipher: Aes256Gcm,
}

impl std::fmt::Debug for Crypto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Crypto(<key>)")
    }
}

impl Crypto {
    pub fn new(secret: &str) -> Self {
        let key = Sha256::digest(secret.as_bytes());
        Self { cipher: Aes256Gcm::new_from_slice(&key).expect("32-byte key") }
    }

    /// Returns (ciphertext, nonce).
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ct = self
            .cipher
            .encrypt(Nonce::from_slice(&nonce), plaintext)
            .map_err(|_| MantisError::Internal("encryption failed".into()))?;
        Ok((ct, nonce.to_vec()))
    }

    pub fn decrypt(&self, ciphertext: &[u8], nonce: &[u8]) -> Result<Vec<u8>> {
        if nonce.len() != 12 {
            return Err(MantisError::Internal("bad nonce length".into()));
        }
        self.cipher
            .decrypt(Nonce::from_slice(nonce), ciphertext)
            .map_err(|_| MantisError::Internal("credential decryption failed (MANTIS_SECRET_KEY changed?)".into()))
    }
}

/// 32 random bytes, hex encoded.
pub fn random_token() -> String {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// Constant-time string comparison.
pub fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_tamper() {
        let c = Crypto::new("k1-0123456789abcdef");
        let (ct, n) = c.encrypt(b"gho_secret").unwrap();
        assert_ne!(ct, b"gho_secret");
        assert_eq!(c.decrypt(&ct, &n).unwrap(), b"gho_secret");
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert!(c.decrypt(&bad, &n).is_err());
        assert!(Crypto::new("other-key-0123456789").decrypt(&ct, &n).is_err());
        assert_eq!(random_token().len(), 64);
        assert!(ct_eq("abc", "abc") && !ct_eq("abc", "abd") && !ct_eq("a", "ab"));
    }
}
