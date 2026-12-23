//! An RSA key made for this test run.

use std::sync::LazyLock;

use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::signature::KeyPair as _;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};

pub static KEY: LazyLock<TestKey> = LazyLock::new(TestKey::generate);

pub struct TestKey {
    pub pem: String,
    modulus: String,
    exponent: String,
}

impl TestKey {
    pub fn generate() -> Self {
        let pair = KeyPair::generate(KeySize::Rsa2048).unwrap();
        let der: Pkcs8V1Der<'_> = pair.as_der().unwrap();
        let label = "PRIVATE KEY";
        let body = STANDARD.encode(der.as_ref());
        let encode = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
        Self {
            pem: format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----\n"),
            modulus: encode(pair.public_key().modulus().big_endian_without_leading_zero()),
            exponent: encode(pair.public_key().exponent().big_endian_without_leading_zero()),
        }
    }

    pub fn jwk(&self, kid: &str) -> Value {
        json!({
            "kty": "RSA", "use": "sig", "alg": "RS256",
            "kid": kid, "n": self.modulus, "e": self.exponent,
        })
    }
}
