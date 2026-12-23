//! Signed, stateless CSRF state for the GitHub App onboarding redirects.
//!
//! The token is not secret; the signature and the expiry protect it.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;

use super::entities::Timestamp;

const KEY_LABEL: &[u8] = b"mnemosyne/signed-state/v1";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct State {
    #[serde(rename = "org")]
    pub organization: String,
    #[serde(rename = "sub")]
    pub subject: String,
    #[serde(rename = "exp")]
    pub expires_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidState {
    #[error("malformed state")]
    Malformed,
    #[error("bad signature")]
    BadSignature,
    #[error("undecodable state")]
    Undecodable,
    #[error("expired state")]
    Expired,
}

/// The signing key, derived so that it differs from the encryption key it comes from.
pub fn derive_secret(token_encryption_key: &str) -> String {
    let mut derived = [0_u8; 32];
    Hkdf::<Sha256>::new(None, token_encryption_key.as_bytes())
        .expand(KEY_LABEL, &mut derived)
        .expect("32 bytes is a valid HKDF-SHA256 length");
    hex::encode(derived)
}

pub fn sign(secret: &str, organization: &str, subject: &str, expires_at: Timestamp) -> String {
    let payload = format!(
        r#"{{"exp":{},"org":{},"sub":{}}}"#,
        expires_at.timestamp(),
        ascii_json(organization),
        ascii_json(subject)
    );
    let body = URL_SAFE_NO_PAD.encode(payload);
    let signature = URL_SAFE_NO_PAD.encode(mac(secret, &body).finalize().into_bytes());
    format!("{body}.{signature}")
}

pub fn verify(secret: &str, token: &str, now: Timestamp) -> Result<State, InvalidState> {
    let (body, signature) = token.split_once('.').ok_or(InvalidState::Malformed)?;
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| InvalidState::BadSignature)?;
    mac(secret, body).verify_slice(&signature).map_err(|_| InvalidState::BadSignature)?;
    let payload = URL_SAFE_NO_PAD.decode(body).map_err(|_| InvalidState::Undecodable)?;
    let state: State = serde_json::from_slice(&payload).map_err(|_| InvalidState::Undecodable)?;
    if state.expires_at < now.timestamp() { Err(InvalidState::Expired) } else { Ok(state) }
}

fn mac(secret: &str, body: &str) -> Hmac<Sha256> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(body.as_bytes());
    mac
}

/// A JSON string with everything but printable ASCII escaped, as Python's `json.dumps` writes it.
fn ascii_json(text: &str) -> String {
    let mut escaped = String::new();
    for c in serde_json::Value::from(text).to_string().chars() {
        if matches!(c, ' '..='~') {
            escaped.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                escaped.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_timestamp(seconds, 0).unwrap()
    }

    #[test]
    fn rejects_tampered_expired_and_malformed_tokens() {
        let token = sign("key", "acme", "ana", at(100));
        assert_eq!(verify("key", &token, at(100)).unwrap().organization, "acme");
        assert_eq!(verify("key", &token, at(101)), Err(InvalidState::Expired));
        assert_eq!(verify("other", &token, at(1)), Err(InvalidState::BadSignature));
        assert_eq!(verify("key", &format!("x{token}"), at(1)), Err(InvalidState::BadSignature));
        assert_eq!(verify("key", "no-dot", at(1)), Err(InvalidState::Malformed));
    }
}
