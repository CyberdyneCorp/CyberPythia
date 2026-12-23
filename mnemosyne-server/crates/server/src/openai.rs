//! Embeddings and answers from OpenAI, with local fallbacks when no API key is configured.

use std::time::Duration;

use anyhow::{Context, bail};
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mnemosyne_core::domain::embedding::hash_embedding;
use mnemosyne_core::domain::text::truncate_chars;
use mnemosyne_core::ports::{Answerer, Embedder, PortResult};
use reqwest::header::RETRY_AFTER;
use reqwest::{Response, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::config;

pub const API_URL: &str = "https://api.openai.com/v1";

const ANSWER_MODEL: &str = "gpt-4o-mini";
const SYSTEM_PROMPT: &str = "You answer questions about a software repository using ONLY the \
    provided context blocks. Each block is prefixed with its source path in brackets. Cite sources \
    inline as [path]. If the context does not contain the answer, say so explicitly instead of \
    guessing.";

/// Used when OpenAI refuses a longer input. A token has at least one character and the limit
/// is 8192 tokens, so this always fits.
const SAFE_INPUT_CHARS: usize = 8000;
/// OpenAI accepts at most 300,000 tokens per request.
const MAX_BATCH_CHARS: usize = 250_000;
const MAX_BATCH_INPUTS: usize = 128;

const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_RETRIES: u32 = 2;
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);

pub struct OpenAi {
    http: reqwest::Client,
    api_url: String,
    settings: config::OpenAi,
}

#[derive(Debug, thiserror::Error)]
#[error("OpenAI answered {status}: {message}")]
struct ApiError {
    status: StatusCode,
    message: String,
}

#[derive(Deserialize)]
struct Embeddings {
    data: Vec<Embedding>,
}

#[derive(Deserialize)]
struct Embedding {
    /// Little-endian 32-bit floats.
    embedding: String,
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

impl OpenAi {
    pub fn new(http: reqwest::Client, api_url: &str, settings: config::OpenAi) -> Self {
        Self { http, api_url: api_url.to_owned(), settings }
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: &Value) -> anyhow::Result<T> {
        let mut attempt = 0;
        loop {
            let result = self
                .http
                .post(format!("{}{path}", self.api_url))
                .bearer_auth(&self.settings.api_key)
                .timeout(TIMEOUT)
                .json(body)
                .send()
                .await;
            let may_succeed_later = match &result {
                Ok(response) => is_temporary(response.status()),
                Err(_) => true,
            };
            if attempt == MAX_RETRIES || !may_succeed_later {
                return read(result.context("OpenAI cannot be reached")?).await;
            }
            tokio::time::sleep(retry_delay(result.as_ref().ok(), attempt)).await;
            attempt += 1;
        }
    }

    async fn embed_batch(&self, texts: &[&str]) -> anyhow::Result<Vec<Vec<f32>>> {
        let limit = self.settings.embedding_max_input_chars;
        match self.request_embeddings(texts, limit).await {
            Err(error) if is_input_too_long(&error) => {
                self.request_embeddings(texts, limit.min(SAFE_INPUT_CHARS)).await
            }
            result => result,
        }
    }

    async fn request_embeddings(
        &self,
        texts: &[&str],
        max_chars: usize,
    ) -> anyhow::Result<Vec<Vec<f32>>> {
        let input: Vec<&str> = texts.iter().map(|text| truncate_chars(text, max_chars)).collect();
        let body = json!({
            "model": self.settings.embedding_model,
            "input": input,
            "dimensions": self.settings.embedding_dimensions,
            "encoding_format": "base64",
        });
        let answer: Embeddings = self.post("/embeddings", &body).await?;
        answer.data.iter().map(|item| decode_vector(&item.embedding)).collect()
    }

    /// Consecutive groups of texts that fit in one request.
    fn batches<'a, 'b>(&self, texts: &'a [&'b str]) -> Vec<&'a [&'b str]> {
        let sent_chars = |text: &str| text.len().min(self.settings.embedding_max_input_chars);
        let mut batches = Vec::new();
        let (mut start, mut chars) = (0, 0);
        for (index, text) in texts.iter().enumerate() {
            let is_full =
                index - start == MAX_BATCH_INPUTS || chars + sent_chars(text) > MAX_BATCH_CHARS;
            if is_full && index > start {
                batches.push(&texts[start..index]);
                (start, chars) = (index, 0);
            }
            chars += sent_chars(text);
        }
        if start < texts.len() {
            batches.push(&texts[start..]);
        }
        batches
    }
}

#[async_trait]
impl Embedder for OpenAi {
    async fn embed(&self, texts: &[&str]) -> PortResult<Vec<Vec<f32>>> {
        if self.settings.api_key.is_empty() {
            let dimensions = self.settings.embedding_dimensions;
            let embed = |text: &&str| hash_embedding(text, dimensions);
            let narrow = |vector: Vec<f64>| vector.into_iter().map(|value| value as f32).collect();
            return Ok(texts.iter().map(embed).map(narrow).collect());
        }
        let mut vectors = Vec::with_capacity(texts.len());
        for batch in self.batches(texts) {
            vectors.extend(self.embed_batch(batch).await?);
        }
        Ok(vectors)
    }
}

#[async_trait]
impl Answerer for OpenAi {
    async fn answer(&self, question: &str, context: &[String]) -> PortResult<String> {
        if self.settings.api_key.is_empty() {
            let best = &context[..context.len().min(3)];
            return Ok(format!("Based on the indexed context:\n\n{}", best.join("\n\n")));
        }
        let context = context.join("\n\n");
        let body = json!({
            "model": ANSWER_MODEL,
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": format!("Context:\n{context}\n\nQuestion: {question}")},
            ],
            "temperature": 0.1,
        });
        let answer: Completion = self.post("/chat/completions", &body).await?;
        let choice = answer.choices.into_iter().next().context("OpenAI returned no answer")?;
        Ok(choice.message.content.unwrap_or_default())
    }
}

async fn read<T: DeserializeOwned>(response: Response) -> anyhow::Result<T> {
    let status = response.status();
    if status.is_success() {
        return response.json().await.context("unexpected answer from OpenAI");
    }
    let body: Value = response.json().await.unwrap_or_default();
    let message = body["error"]["message"].as_str().unwrap_or("no details").to_owned();
    bail!(ApiError { status, message })
}

fn is_temporary(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 409 | 429) || status.is_server_error()
}

fn retry_delay(response: Option<&Response>, attempt: u32) -> Duration {
    let requested = response
        .and_then(|r| r.headers().get(RETRY_AFTER)?.to_str().ok()?.parse().ok())
        .map(Duration::from_secs);
    requested.unwrap_or(Duration::from_millis(500) * 2_u32.pow(attempt)).min(MAX_RETRY_DELAY)
}

fn is_input_too_long(error: &anyhow::Error) -> bool {
    error.downcast_ref::<ApiError>().is_some_and(|error| {
        error.status == StatusCode::BAD_REQUEST && error.message.contains("maximum input length")
    })
}

fn decode_vector(text: &str) -> anyhow::Result<Vec<f32>> {
    let bytes = STANDARD.decode(text).context("unexpected embedding from OpenAI")?;
    let (values, rest) = bytes.as_chunks::<4>();
    anyhow::ensure!(rest.is_empty(), "unexpected embedding length from OpenAI");
    Ok(values.iter().map(|value| f32::from_le_bytes(*value)).collect())
}
