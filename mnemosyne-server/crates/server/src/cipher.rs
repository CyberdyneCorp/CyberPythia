//! Encryption of GitHub credentials at rest. Compatible with values the Python release stored.

use anyhow::Context;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE;
use fernet::Fernet;
use hkdf::Hkdf;
use mnemosyne_core::ports::{Cipher, PortResult};
use sha2::Sha256;

pub struct TokenCipher {
    /// `None` when no key is configured, which only development allows.
    fernet: Option<Fernet>,
}

impl TokenCipher {
    /// An empty key is accepted, but then nothing can be encrypted or decrypted.
    pub fn new(key: &str) -> anyhow::Result<Self> {
        if key.is_empty() {
            return Ok(Self { fernet: None });
        }
        let fernet = Fernet::new(key).context("TOKEN_ENCRYPTION_KEY is not a valid Fernet key")?;
        Ok(Self { fernet: Some(fernet) })
    }

    /// A cipher whose key is derived from `key`, so that values of one purpose cannot be used
    /// for another.
    pub fn derived(key: &str, purpose: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(!key.is_empty(), "TOKEN_ENCRYPTION_KEY is not configured");
        let mut derived = [0_u8; 32];
        Hkdf::<Sha256>::new(None, key.as_bytes())
            .expand(purpose.as_bytes(), &mut derived)
            .map_err(|error| anyhow::anyhow!("cannot derive a key: {error}"))?;
        Self::new(&URL_SAFE.encode(derived))
    }

    fn fernet(&self) -> PortResult<&Fernet> {
        self.fernet.as_ref().context("TOKEN_ENCRYPTION_KEY is not configured")
    }
}

impl Cipher for TokenCipher {
    fn encrypt(&self, plaintext: &str) -> PortResult<Vec<u8>> {
        Ok(self.fernet()?.encrypt(plaintext.as_bytes()).into_bytes())
    }

    fn decrypt(&self, ciphertext: &[u8]) -> PortResult<String> {
        let unreadable = "credential cannot be decrypted with this key";
        let token = std::str::from_utf8(ciphertext).context(unreadable)?;
        let plaintext = self.fernet()?.decrypt(token).context(unreadable)?;
        String::from_utf8(plaintext).context(unreadable)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn values_can_be_read_back_only_with_the_same_key() {
        let cipher = TokenCipher::new(&Fernet::generate_key()).unwrap();
        let encrypted = cipher.encrypt("ghp_sécret").unwrap();
        assert_eq!(cipher.decrypt(&encrypted).unwrap(), "ghp_sécret");

        let other = TokenCipher::new(&Fernet::generate_key()).unwrap();
        let error = other.decrypt(&encrypted).unwrap_err();
        assert_eq!(error.to_string(), "credential cannot be decrypted with this key");
        assert!(cipher.decrypt(b"\xff").is_err());
    }

    #[test]
    fn values_encrypted_by_the_python_release_can_be_read() {
        let fixture = include_str!("../../core/tests/fixtures/crypto.json");
        let cases: serde_json::Value = serde_json::from_str(fixture).unwrap();
        let encrypted = cases[0]["encrypted"].as_array().unwrap();
        assert!(!encrypted.is_empty());
        let cipher = TokenCipher::new(cases[0]["key"].as_str().unwrap()).unwrap();
        for case in encrypted {
            let ciphertext = case["ciphertext"].as_str().unwrap();
            let plaintext = cipher.decrypt(ciphertext.as_bytes()).unwrap();
            assert_eq!(plaintext, case["plaintext"].as_str().unwrap());
        }
    }

    #[test]
    fn derived_keys_differ_by_purpose() {
        let key = Fernet::generate_key();
        let one = TokenCipher::derived(&key, "one").unwrap();
        let encrypted = one.encrypt("secret").unwrap();
        let same = TokenCipher::derived(&key, "one").unwrap();
        assert_eq!(same.decrypt(&encrypted).unwrap(), "secret");
        assert!(TokenCipher::derived(&key, "two").unwrap().decrypt(&encrypted).is_err());
        assert!(TokenCipher::new(&key).unwrap().decrypt(&encrypted).is_err());
        assert!(TokenCipher::derived("", "one").is_err());
    }

    #[test]
    fn a_missing_key_fails_on_use_and_an_invalid_one_at_once() {
        assert!(TokenCipher::new("").unwrap().encrypt("x").is_err());
        assert!(TokenCipher::new("not-a-key").is_err());
    }
}
