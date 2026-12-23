use std::sync::Arc;

use async_trait::async_trait;
use mnemosyne_core::domain::embedding::hash_embedding;
use mnemosyne_core::domain::entities::{Document, SourceChunk};
use mnemosyne_core::domain::enums::ChunkType;
use mnemosyne_core::ports::{
    DocumentStore, Embedder, EmbeddingStore, FileStore, PortResult, SearchScope, SourceChunkStore,
};
use mnemosyne_postgres::{PgEmbeddingStore, PgStore};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use uuid::Uuid;

use crate::{add_repository, document, file};

/// Hashes words, and refuses the word "broken".
struct FakeEmbedder;

#[async_trait]
impl Embedder for FakeEmbedder {
    async fn embed(&self, texts: &[&str]) -> PortResult<Vec<Vec<f32>>> {
        anyhow::ensure!(!texts.is_empty(), "nothing to embed");
        anyhow::ensure!(!texts.contains(&"broken"), "provider is down");
        let vector = |text: &&str| hash_embedding(text, 1536).iter().map(|v| *v as f32).collect();
        Ok(texts.iter().map(vector).collect())
    }
}

fn embeddings(pool: &PgPool) -> PgEmbeddingStore {
    PgEmbeddingStore::new(pool.clone(), Arc::new(FakeEmbedder))
}

async fn add_document(pool: &PgPool, repository_id: Uuid, path: &str, text: &str) -> Document {
    let doc = document(repository_id, path);
    DocumentStore::save(&PgStore::new(pool.clone()), &doc).await.unwrap();
    embeddings(pool).embed_document(doc.id, repository_id, &[text.to_owned()]).await.unwrap();
    doc
}

async fn found(pool: &PgPool, scope: SearchScope<'_>, query: &str) -> Vec<String> {
    let matches = embeddings(pool).search_documents(scope, query, 10).await.unwrap();
    matches.into_iter().map(|m| m.path).collect()
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn documents_are_ranked_by_similarity_within_the_scope(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let a = add_repository(&store, "acme/a").await.id;
    let b = add_repository(&store, "acme/b").await.id;
    let auth = add_document(&pool, a, "auth.md", "login tokens and sessions").await;
    add_document(&pool, a, "deploy.md", "container images").await;
    add_document(&pool, b, "other.md", "login page").await;

    let scope = SearchScope::Repositories(&[a]);
    let matches = embeddings(&pool).search_documents(scope, "login tokens", 10).await.unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!((matches[0].document_id, matches[0].repository_id), (auth.id, a));
    assert_eq!((matches[0].title.as_str(), matches[0].doc_type.as_str()), ("AUTH.MD", "DOCS"));
    assert_eq!(matches[0].excerpt, "login tokens and sessions");
    assert!((matches[0].score - 0.707).abs() < 0.001, "{}", matches[0].score);
    assert_eq!(matches[1].score, 0.0);

    assert_eq!(found(&pool, SearchScope::Everything, "login page").await[0], "other.md");
    assert!(found(&pool, SearchScope::Repositories(&[]), "login").await.is_empty());
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn a_query_without_words_scores_zero(pool: PgPool) {
    let id = add_repository(&PgStore::new(pool.clone()), "acme/a").await.id;
    add_document(&pool, id, "auth.md", "login").await;
    let matches =
        embeddings(&pool).search_documents(SearchScope::Everything, "?", 10).await.unwrap();
    assert_eq!(matches[0].score, 0.0);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn embedding_a_document_again_replaces_its_chunks(pool: PgPool) {
    let id = add_repository(&PgStore::new(pool.clone()), "acme/a").await.id;
    let doc = add_document(&pool, id, "auth.md", "one").await;
    let store = embeddings(&pool);
    store.embed_document(doc.id, id, &["two".to_owned(), "é".repeat(900)]).await.unwrap();
    let matches = store.search_documents(SearchScope::Everything, "two", 10).await.unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].excerpt, "two");
    assert_eq!(matches[1].excerpt.chars().count(), 400);

    // A failing provider leaves the old chunks in place; no chunks means nothing to do.
    assert!(store.embed_document(doc.id, id, &["broken".to_owned()]).await.is_err());
    store.embed_document(doc.id, id, &[]).await.unwrap();
    assert_eq!(found(&pool, SearchScope::Everything, "two").await.len(), 2);
}

#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn code_search_covers_embedded_chunks_only(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let id = add_repository(&store, "acme/a").await.id;
    let source = file(id, "src/gpu.py", "s1");
    store.replace_tree(id, std::slice::from_ref(&source)).await.unwrap();
    let chunk = |name: &str, content: &str, start_line| SourceChunk {
        id: Uuid::new_v4(),
        file_id: source.id,
        repository_id: id,
        chunk_type: ChunkType::Function,
        symbol_name: Some(name.to_owned()),
        start_line,
        end_line: start_line + 4,
        content: content.to_owned(),
        content_hash: "h".to_owned(),
        embedded: false,
    };
    let chunks = [
        chunk("dispatch", "dispatch gpu kernels", 1),
        chunk("parse", "parse config", 6),
        chunk("late", "gpu", 11),
    ];
    store.replace_for_file(source.id, &chunks).await.unwrap();
    embeddings(&pool).embed_source_chunks(&chunks[..2]).await.unwrap();
    embeddings(&pool).embed_source_chunks(&[]).await.unwrap();

    let search = |scope| async move {
        embeddings(&pool).search_code(scope, "gpu kernels", 10).await.unwrap()
    };
    let matches = search(SearchScope::Repositories(&[id])).await;
    let names: Vec<_> = matches.iter().map(|m| m.symbol_name.as_deref().unwrap()).collect();
    assert_eq!(names, ["dispatch", "parse"]);
    assert_eq!((matches[0].path.as_str(), matches[0].chunk_id), ("src/gpu.py", chunks[0].id));
    assert_eq!((matches[0].start_line, matches[0].end_line), (1, 5));
}

/// PostgreSQL may switch a prepared statement to a generic plan after five uses.
#[sqlx::test(migrator = "mnemosyne_postgres::MIGRATOR")]
async fn searches_are_planned_for_their_own_values(
    options: PgPoolOptions,
    database: PgConnectOptions,
) {
    let pool = options.max_connections(1).connect_with(database).await.unwrap();
    let id = add_repository(&PgStore::new(pool.clone()), "acme/a").await.id;
    add_document(&pool, id, "auth.md", "login").await;
    for _ in 0..10 {
        assert_eq!(found(&pool, SearchScope::Repositories(&[id]), "login").await, ["auth.md"]);
    }
    let prepared: Vec<String> = sqlx::query_scalar("SELECT statement FROM pg_prepared_statements")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(prepared.iter().any(|sql| sql.contains("INSERT INTO repositories")));
    assert!(!prepared.iter().any(|sql| sql.contains("<=>")), "{prepared:?}");
}
