//! Keyword relevance for content that has no embedding.

use std::collections::BTreeSet;

use super::text::static_regex;

static_regex!(TOKEN, r"[a-z0-9_+-]{2,}");

const STOPWORDS: [&str; 30] = [
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "how", "i", "in", "is", "it",
    "of", "on", "or", "the", "to", "want", "we", "what", "when", "where", "which", "who", "will",
    "with", "you",
];

pub fn tokenize(text: &str) -> BTreeSet<String> {
    TOKEN
        .find_iter(&text.to_lowercase())
        .map(|found| found.as_str())
        .filter(|token| !STOPWORDS.contains(token))
        .map(str::to_owned)
        .collect()
}

/// Weighted share of the query's terms found in each `(field, weight)`, from 0 to 1.
pub fn keyword_score(query: &str, fields: &[(Option<&str>, f64)]) -> f64 {
    let terms = tokenize(query);
    if terms.is_empty() {
        return 0.0;
    }
    let total: f64 = fields.iter().map(|(_, weight)| weight).sum();
    let mut score = 0.0;
    for (field, weight) in fields {
        let tokens = tokenize(field.unwrap_or_default());
        score += weight * (terms.intersection(&tokens).count() as f64 / terms.len() as f64);
    }
    (score / if total == 0.0 { 1.0 } else { total }).min(1.0)
}
