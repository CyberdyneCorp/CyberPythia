//! Snapshots of raw GitHub payloads in S3-compatible storage (RustFS).

use std::time::Duration;

use anyhow::{Context, ensure};
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::{Body, StatusCode};
use rusty_s3::actions::S3Action;
use rusty_s3::{Bucket, Credentials, UrlStyle};
use tokio::sync::OnceCell;

const REGION: &str = "us-east-1";
const SIGNATURE_LIFETIME: Duration = Duration::from_secs(300);
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(120);

pub struct StorageSettings<'a> {
    /// Host and port.
    pub endpoint: &'a str,
    pub secure: bool,
    pub bucket: &'a str,
    pub access_key: &'a str,
    pub secret_key: &'a str,
}

pub struct ObjectStorage {
    http: reqwest::Client,
    bucket: Bucket,
    credentials: Credentials,
    bucket_exists: OnceCell<()>,
}

impl ObjectStorage {
    pub fn new(http: reqwest::Client, settings: &StorageSettings<'_>) -> anyhow::Result<Self> {
        let scheme = if settings.secure { "https" } else { "http" };
        let endpoint = format!("{scheme}://{}", settings.endpoint)
            .parse()
            .context("MINIO_ENDPOINT is not a valid host")?;
        let name = settings.bucket.to_owned();
        let bucket = Bucket::new(endpoint, UrlStyle::Path, name, REGION)
            .context("MINIO_ENDPOINT or MINIO_BUCKET is not valid")?;
        let credentials = Credentials::new(settings.access_key, settings.secret_key);
        Ok(Self { http, bucket, credentials, bucket_exists: OnceCell::new() })
    }

    /// Store a JSON document given as consecutive pieces.
    pub async fn put_json(&self, key: &str, pieces: Vec<bytes::Bytes>) -> anyhow::Result<()> {
        ensure!(!key.split('/').any(|segment| segment == ".."), "unsafe object key: '{key}'");
        self.ensure_bucket().await?;

        let url = self.bucket.put_object(Some(&self.credentials), key).sign(SIGNATURE_LIFETIME);
        let length: usize = pieces.iter().map(|piece| piece.len()).sum();
        let stream = futures_util::stream::iter(pieces.into_iter().map(Ok::<_, std::io::Error>));
        let request = self
            .http
            .put(url)
            .timeout(UPLOAD_TIMEOUT)
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_LENGTH, length)
            .body(Body::wrap_stream(stream));
        let status = self.send(request).await?;
        ensure!(status.is_success(), "object storage answered {status} to a write");
        Ok(())
    }

    /// Whether the storage can be used. Creates the bucket when it is missing.
    pub async fn check(&self) -> anyhow::Result<()> {
        self.head_or_create_bucket().await
    }

    async fn ensure_bucket(&self) -> anyhow::Result<()> {
        self.bucket_exists.get_or_try_init(|| self.head_or_create_bucket()).await.copied()
    }

    async fn head_or_create_bucket(&self) -> anyhow::Result<()> {
        let head = self.bucket.head_bucket(Some(&self.credentials)).sign(SIGNATURE_LIFETIME);
        let status = self.send(self.http.head(head)).await?;
        if status != StatusCode::NOT_FOUND {
            ensure!(status.is_success(), "object storage answered {status} for the bucket");
            return Ok(());
        }
        let create = self.bucket.create_bucket(&self.credentials).sign(SIGNATURE_LIFETIME);
        let status = self.send(self.http.put(create)).await?;
        // Conflict: another task created it in the meantime.
        let exists = status.is_success() || status == StatusCode::CONFLICT;
        ensure!(exists, "object storage answered {status} to creating the bucket");
        Ok(())
    }

    /// Errors leave out the URL, because it is signed.
    async fn send(&self, request: reqwest::RequestBuilder) -> anyhow::Result<StatusCode> {
        let response = request.send().await.map_err(reqwest::Error::without_url);
        Ok(response.context("object storage cannot be reached")?.status())
    }
}
