//! Against the S3 store at `TEST_S3_ENDPOINT`.

use bytes::Bytes;
use mnemosyne_server::object_storage::{ObjectStorage, StorageSettings};
use rusty_s3::actions::S3Action;
use rusty_s3::{Bucket, Credentials, UrlStyle};
use std::time::Duration;
use uuid::Uuid;

use crate::http;

fn endpoint() -> String {
    std::env::var("TEST_S3_ENDPOINT").unwrap()
}

fn storage(bucket: &str, secret_key: &str) -> ObjectStorage {
    let endpoint = endpoint();
    let settings = StorageSettings {
        endpoint: &endpoint,
        secure: false,
        bucket,
        access_key: "mnemosyne",
        secret_key,
    };
    ObjectStorage::new(http(), &settings).unwrap()
}

async fn read(bucket: &str, key: &str) -> String {
    let url = format!("http://{}", endpoint()).parse().unwrap();
    let bucket = Bucket::new(url, UrlStyle::Path, bucket.to_owned(), "us-east-1").unwrap();
    let credentials = Credentials::new("mnemosyne", "mnemosyne-secret");
    let url = bucket.get_object(Some(&credentials), key).sign(Duration::from_secs(60));
    http().get(url).send().await.unwrap().error_for_status().unwrap().text().await.unwrap()
}

#[tokio::test]
async fn documents_are_stored_in_a_bucket_created_on_demand() {
    let bucket = format!("mnemosyne-test-{}", Uuid::new_v4().simple());
    let storage = storage(&bucket, "mnemosyne-secret");
    let key = "raw/github/repos/cyberdyne/a b%20é/issues.json";
    let pieces = ["[", "{\"n\":1}", ",", "{\"n\":2}", "]"];
    storage
        .put_json(key, pieces.map(|piece| Bytes::from_static(piece.as_bytes())).to_vec())
        .await
        .unwrap();
    assert_eq!(read(&bucket, key).await, r#"[{"n":1},{"n":2}]"#);

    storage.put_json(key, vec![Bytes::from_static(b"[]")]).await.unwrap();
    assert_eq!(read(&bucket, key).await, "[]");
    storage.check().await.unwrap();
}

#[tokio::test]
async fn tasks_can_create_the_bucket_at_the_same_time() {
    let bucket = format!("mnemosyne-test-{}", Uuid::new_v4().simple());
    let (a, b) = (storage(&bucket, "mnemosyne-secret"), storage(&bucket, "mnemosyne-secret"));
    let (a, b) = tokio::join!(a.check(), b.check());
    a.unwrap();
    b.unwrap();
}

#[tokio::test]
async fn keys_that_leave_their_prefix_are_refused() {
    let storage = storage("mnemosyne-test", "mnemosyne-secret");
    for key in ["raw/github/repos/../../etc/passwd.json", "../x", "raw/.."] {
        let error = storage.put_json(key, vec![]).await.unwrap_err();
        assert!(error.to_string().starts_with("unsafe object key"), "{key}");
    }
}

#[tokio::test]
async fn failures_do_not_reveal_the_signed_url() {
    let refused = storage("mnemosyne-test", "wrong").check().await.unwrap_err();
    assert!(!format!("{refused:#}").contains("X-Amz"), "{refused:#}");

    let settings = StorageSettings {
        endpoint: "127.0.0.1:1",
        secure: false,
        bucket: "b",
        access_key: "k",
        secret_key: "s",
    };
    let unreachable = ObjectStorage::new(http(), &settings).unwrap().check().await.unwrap_err();
    assert!(!format!("{unreachable:#}").contains("X-Amz"), "{unreachable:#}");
}
