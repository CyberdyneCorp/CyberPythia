//! Vector search over documents and source code.

use std::sync::Arc;

use async_trait::async_trait;
use mnemosyne_core::domain::entities::SourceChunk;
use mnemosyne_core::domain::text::truncate_chars;
use mnemosyne_core::ports::{
    CodeMatch, DocumentMatch, Embedder, EmbeddingStore, PortResult, SearchScope,
};
use sqlx::PgPool;
use sqlx::postgres::PgRow;
use uuid::Uuid;

use crate::rows::{RowExt, all};

const EXCERPT_CHARS: usize = 400;

pub struct PgEmbeddingStore {
    pool: PgPool,
    embedder: Arc<dyn Embedder>,
}

impl PgEmbeddingStore {
    pub fn new(pool: PgPool, embedder: Arc<dyn Embedder>) -> Self {
        Self { pool, embedder }
    }

    async fn embed(&self, texts: &[&str]) -> PortResult<Vec<Vec<f32>>> {
        let vectors = self.embedder.embed(texts).await?;
        anyhow::ensure!(
            vectors.len() == texts.len(),
            "expected {} embeddings, got {}",
            texts.len(),
            vectors.len()
        );
        Ok(vectors)
    }

    /// Run a search. `sql` takes the query vector, the repositories (or null) and the limit.
    ///
    /// The statement is not kept prepared: after five uses PostgreSQL could switch to a plan
    /// that ignores how many repositories are searched.
    async fn search<T>(
        &self,
        sql: &'static str,
        scope: SearchScope<'_>,
        query: &str,
        limit: i64,
        read: fn(&PgRow) -> PortResult<T>,
    ) -> PortResult<Vec<T>> {
        let vector = self.embed(&[query]).await?.remove(0);
        let repositories = match scope {
            SearchScope::Everything => None,
            SearchScope::Repositories(ids) => Some(ids),
        };
        let rows = sqlx::query(sql)
            .persistent(false)
            .bind(vector)
            .bind(repositories)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        all(&rows, read)
    }
}

/// Cosine similarity. The distance to a vector without direction is NaN and counts as 0.
fn score(row: &PgRow) -> PortResult<f64> {
    Ok(0.0_f64.max(1.0 - row.col::<f64>("distance")?))
}

fn excerpt(row: &PgRow) -> PortResult<String> {
    Ok(truncate_chars(row.col("content")?, EXCERPT_CHARS).to_owned())
}

fn document_match(row: &PgRow) -> PortResult<DocumentMatch> {
    Ok(DocumentMatch {
        repository_id: row.col("repository_id")?,
        document_id: row.col("document_id")?,
        path: row.col("path")?,
        title: row.col("title")?,
        doc_type: row.col("type")?,
        excerpt: excerpt(row)?,
        score: score(row)?,
    })
}

fn code_match(row: &PgRow) -> PortResult<CodeMatch> {
    Ok(CodeMatch {
        repository_id: row.col("repository_id")?,
        chunk_id: row.col("id")?,
        file_id: row.col("file_id")?,
        path: row.col("path")?,
        symbol_name: row.col("symbol_name")?,
        chunk_type: row.col("chunk_type")?,
        start_line: row.col("start_line")?,
        end_line: row.col("end_line")?,
        excerpt: excerpt(row)?,
        score: score(row)?,
    })
}

#[async_trait]
impl EmbeddingStore for PgEmbeddingStore {
    async fn embed_document(
        &self,
        document_id: Uuid,
        repository_id: Uuid,
        chunks: &[String],
    ) -> PortResult<()> {
        if chunks.is_empty() {
            return Ok(());
        }
        let texts: Vec<&str> = chunks.iter().map(String::as_str).collect();
        let vectors = self.embed(&texts).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM document_chunks WHERE document_id = $1")
            .bind(document_id)
            .execute(&mut *tx)
            .await?;
        for (index, (content, vector)) in (0_i32..).zip(chunks.iter().zip(vectors)) {
            sqlx::query(
                "INSERT INTO document_chunks (id, document_id, repository_id, chunk_index,
                     content, embedding)
                 VALUES (gen_random_uuid(), $1, $2, $3, $4, $5::real[]::vector)",
            )
            .bind(document_id)
            .bind(repository_id)
            .bind(index)
            .bind(content)
            .bind(vector)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn embed_source_chunks(&self, chunks: &[SourceChunk]) -> PortResult<()> {
        if chunks.is_empty() {
            return Ok(());
        }
        let texts: Vec<&str> = chunks.iter().map(|c| c.content.as_str()).collect();
        let vectors = self.embed(&texts).await?;
        let mut tx = self.pool.begin().await?;
        for (chunk, vector) in chunks.iter().zip(vectors) {
            sqlx::query("UPDATE source_chunks SET embedding = $2::real[]::vector WHERE id = $1")
                .bind(chunk.id)
                .bind(vector)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn search_documents(
        &self,
        scope: SearchScope<'_>,
        query: &str,
        limit: i64,
    ) -> PortResult<Vec<DocumentMatch>> {
        const SQL: &str = "
            SELECT c.repository_id, c.document_id, d.path, d.title, d.type, c.content,
                c.embedding <=> $1::real[]::vector AS distance
            FROM document_chunks c JOIN documents d ON d.id = c.document_id
            WHERE c.embedding IS NOT NULL AND ($2::uuid[] IS NULL OR c.repository_id = ANY ($2))
            ORDER BY distance LIMIT $3";
        self.search(SQL, scope, query, limit, document_match).await
    }

    async fn search_code(
        &self,
        scope: SearchScope<'_>,
        query: &str,
        limit: i64,
    ) -> PortResult<Vec<CodeMatch>> {
        const SQL: &str = "
            SELECT c.repository_id, c.id, c.file_id, f.path, c.symbol_name, c.chunk_type,
                c.start_line, c.end_line, c.content,
                c.embedding <=> $1::real[]::vector AS distance
            FROM source_chunks c JOIN source_files f ON f.id = c.file_id
            WHERE c.embedding IS NOT NULL AND ($2::uuid[] IS NULL OR c.repository_id = ANY ($2))
            ORDER BY distance LIMIT $3";
        self.search(SQL, scope, query, limit, code_match).await
    }
}
