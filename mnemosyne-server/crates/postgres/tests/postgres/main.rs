//! Tests against a real PostgreSQL with pgvector. Each test gets its own database.
#![allow(clippy::unwrap_used)]

mod queue;
mod schema;
mod search;
mod stores;

use mnemosyne_core::domain::entities::{Document, GitHubConnection, Repository, SourceFile, now};
use mnemosyne_core::domain::enums::{
    ConnectionKind, ConnectionStatus, DocumentType, EmbeddingStatus,
};
use mnemosyne_core::domain::org_scope::unrestricted;
use mnemosyne_core::ports::{ConnectionStore, RepositoryStore};
use mnemosyne_core::testing;
use mnemosyne_postgres::PgStore;
use uuid::Uuid;

fn connection(owner: &str) -> GitHubConnection {
    GitHubConnection {
        id: Uuid::new_v4(),
        owner: owner.to_owned(),
        owner_type: "Organization".to_owned(),
        kind: ConnectionKind::Pat,
        encrypted_token: Some(b"ciphertext".to_vec()),
        token_hint: "ab12".to_owned(),
        app_id: None,
        installation_id: None,
        encrypted_private_key: None,
        encrypted_webhook_secret: None,
        permissions: vec!["contents".to_owned(), "issues".to_owned()],
        status: ConnectionStatus::Active,
        created_at: Some(now()),
        updated_at: Some(now()),
    }
}

/// Store a repository, with a connection of its own.
async fn add_repository(store: &PgStore, full_name: &str) -> Repository {
    let owner = connection(full_name);
    ConnectionStore::save(store, &owner).await.unwrap();
    let repository = Repository { connection_id: owner.id, ..testing::repository(full_name) };
    unrestricted(RepositoryStore::save(store, &repository)).await.unwrap();
    repository
}

fn document(repository_id: Uuid, path: &str) -> Document {
    Document {
        id: Uuid::new_v4(),
        repository_id,
        path: path.to_owned(),
        kind: DocumentType::Docs,
        title: path.to_uppercase(),
        content: Some("text".to_owned()),
        content_hash: "h1".to_owned(),
        last_commit_sha: None,
        quarantined: false,
        embedding_status: EmbeddingStatus::Pending,
        captured_at: Some(now()),
    }
}

fn file(repository_id: Uuid, path: &str, sha: &str) -> SourceFile {
    SourceFile { sha: sha.to_owned(), ..testing::source_file(repository_id, path) }
}
