//! API keys look like `mnem_<43 url-safe characters>`; only their SHA-256 is stored.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;

use super::text::{sha256_hex, truncate_chars};

pub const API_KEY_PREFIX: &str = "mnem_";
const DISPLAY_PREFIX_CHARS: usize = API_KEY_PREFIX.len() + 8;

/// A new random key. Shown once, never stored.
pub fn generate() -> String {
    let mut secret = [0_u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut secret);
    format!("{API_KEY_PREFIX}{}", URL_SAFE_NO_PAD.encode(secret))
}

pub fn hash(key: &str) -> String {
    sha256_hex(key.as_bytes())
}

/// The part of a key that may be shown to identify it.
pub fn display_prefix(key: &str) -> &str {
    truncate_chars(key, DISPLAY_PREFIX_CHARS)
}

#[cfg(test)]
mod tests {
    #[test]
    fn generated_keys_are_unique_and_well_formed() {
        let (a, b) = (super::generate(), super::generate());
        assert_ne!(a, b);
        assert_eq!(a.len(), "mnem_".len() + 43);
    }
}
