//! Fallback embedding used when no OpenAI key is configured.

use blake2::digest::consts::U8;
use blake2::{Blake2b, Digest};

use super::text::static_regex;

static_regex!(TOKEN, r"[a-z0-9]{2,}");

/// Normalized word-count vector, with each word hashed to a dimension.
pub fn hash_embedding(text: &str, dimensions: usize) -> Vec<f64> {
    let mut vector = vec![0.0; dimensions];
    for token in TOKEN.find_iter(&text.to_lowercase()) {
        let digest = Blake2b::<U8>::digest(token.as_str().as_bytes());
        let bucket = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
        vector[bucket as usize % dimensions] += 1.0;
    }
    let norm = vector.iter().map(|v| v * v).sum::<f64>().sqrt();
    if norm > 0.0 {
        vector.iter_mut().for_each(|v| *v /= norm);
    }
    vector
}
