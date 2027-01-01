//! Encrypts the GitHub tokens instructors save.
use aes_gcm::{
    aead::{Aead, Generate, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use loco_rs::{Error, Result};
use uuid::Uuid;
use zeroize::Zeroizing;

/// AES-256-GCM. Each token is bound to its owner, so a row copied to another
/// user cannot be decrypted there.
#[derive(Clone)]
pub struct TokenCipher(Aes256Gcm);

/// An encrypted token as the database stores it.
pub struct SealedToken {
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

impl TokenCipher {
    /// # Errors
    /// When `key` is not 32 bytes encoded as base64. The message leaves the key out.
    pub fn from_base64(key: &str) -> Result<Self> {
        let invalid = || {
            Error::Message("the GitHub encryption key must be 32 bytes encoded as base64".into())
        };
        let key = Zeroizing::new(STANDARD.decode(key).map_err(|_| invalid())?);
        Aes256Gcm::new_from_slice(&key)
            .map(Self)
            .map_err(|_| invalid())
    }

    /// # Errors
    /// When encryption fails.
    pub fn seal(&self, owner: Uuid, token: &str) -> Result<SealedToken> {
        let nonce = Nonce::generate();
        let payload = Payload {
            msg: token.as_bytes(),
            aad: owner.as_bytes(),
        };
        let ciphertext = self
            .0
            .encrypt(&nonce, payload)
            .map_err(|_| Error::Message("cannot encrypt the GitHub token".into()))?;
        Ok(SealedToken {
            nonce: nonce.to_vec(),
            ciphertext,
        })
    }

    /// The token, or `None` when the key, the owner or the stored bytes do not
    /// match what it was sealed with.
    #[must_use]
    pub fn open(&self, owner: Uuid, nonce: &[u8], ciphertext: &[u8]) -> Option<Zeroizing<String>> {
        let nonce: [u8; 12] = nonce.try_into().ok()?;
        let payload = Payload {
            msg: ciphertext,
            aad: owner.as_bytes(),
        };
        let token = self.0.decrypt(&Nonce::from(nonce), payload).ok()?;
        String::from_utf8(token).ok().map(Zeroizing::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher(byte: u8) -> TokenCipher {
        TokenCipher::from_base64(&STANDARD.encode([byte; 32])).unwrap()
    }

    #[test]
    fn a_key_is_exactly_32_bytes() {
        assert!(TokenCipher::from_base64("bad key").is_err());
        assert!(TokenCipher::from_base64(&STANDARD.encode([1; 31])).is_err());
        assert!(TokenCipher::from_base64(&STANDARD.encode([1; 33])).is_err());
    }

    #[test]
    fn a_token_opens_only_for_its_owner_key_and_bytes() {
        let owner = Uuid::new_v4();
        let sealed = cipher(1).seal(owner, "fixture").unwrap();
        let SealedToken {
            nonce,
            mut ciphertext,
        } = sealed;
        let open = |byte, owner, nonce: &[u8], text: &[u8]| cipher(byte).open(owner, nonce, text);
        assert_ne!(nonce, cipher(1).seal(owner, "fixture").unwrap().nonce);
        let token = open(1, owner, &nonce, &ciphertext).unwrap();
        assert_eq!(token.as_str(), "fixture");
        assert!(open(1, Uuid::new_v4(), &nonce, &ciphertext).is_none());
        assert!(open(2, owner, &nonce, &ciphertext).is_none());
        assert!(open(1, owner, &nonce[..4], &ciphertext).is_none());
        ciphertext[0] ^= 1;
        assert!(open(1, owner, &nonce, &ciphertext).is_none());
    }
}
