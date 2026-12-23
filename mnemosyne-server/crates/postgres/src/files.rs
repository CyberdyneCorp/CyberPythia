//! Source files and their chunks.

use async_trait::async_trait;
use mnemosyne_core::domain::entities::{SourceChunk, SourceFile, Symbol};
use mnemosyne_core::ports::{FileStore, PortResult, SourceChunkStore};
use sqlx::postgres::PgRow;
use uuid::Uuid;

use crate::PgStore;
use crate::rows::{RowExt, all, one};

fn file(row: &PgRow) -> PortResult<SourceFile> {
    Ok(SourceFile {
        id: row.col("id")?,
        repository_id: row.col("repository_id")?,
        path: row.col("path")?,
        extension: row.col("extension")?,
        language: row.col("language")?,
        size_bytes: row.col("size_bytes")?,
        sha: row.col("sha")?,
        is_binary: row.col("is_binary")?,
        is_important: row.col("is_important")?,
        important_kind: row.col("important_kind")?,
        last_seen_at: row.col("last_seen_at")?,
        content: row.col("content")?,
        content_captured: row.col("content_captured")?,
        content_hash: row.col("content_hash")?,
        quarantined: row.col("quarantined")?,
    })
}

#[async_trait]
impl FileStore for PgStore {
    async fn replace_tree(&self, repository_id: Uuid, files: &[SourceFile]) -> PortResult<()> {
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        let shas: Vec<&str> = files.iter().map(|f| f.sha.as_str()).collect();
        let mut tx = self.pool.begin().await?;
        // A changed file gets a new row, which drops its outdated chunks.
        sqlx::query(
            "DELETE FROM source_files f
             WHERE repository_id = $1 AND NOT EXISTS (
                 SELECT FROM unnest($2::text[], $3::text[]) AS seen (path, sha)
                 WHERE seen.path = f.path AND seen.sha = f.sha)",
        )
        .bind(repository_id)
        .bind(paths)
        .bind(shas)
        .execute(&mut *tx)
        .await?;
        for f in files {
            sqlx::query(
                "INSERT INTO source_files (id, repository_id, path, extension, language,
                     size_bytes, sha, is_binary, is_important, important_kind, last_seen_at,
                     content_captured, quarantined)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, false, false)
                 ON CONFLICT (repository_id, path) DO UPDATE SET
                     language = excluded.language, is_important = excluded.is_important,
                     important_kind = excluded.important_kind,
                     last_seen_at = excluded.last_seen_at",
            )
            .bind(f.id)
            .bind(repository_id)
            .bind(&f.path)
            .bind(&f.extension)
            .bind(&f.language)
            .bind(f.size_bytes)
            .bind(&f.sha)
            .bind(f.is_binary)
            .bind(f.is_important)
            .bind(&f.important_kind)
            .bind(f.last_seen_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn list_without_content(&self, repository_id: Uuid) -> PortResult<Vec<SourceFile>> {
        let rows = sqlx::query(
            "SELECT id, repository_id, path, extension, language, size_bytes, sha, is_binary,
                 is_important, important_kind, last_seen_at, NULL::text AS content,
                 content_captured, content_hash, quarantined
             FROM source_files WHERE repository_id = $1 ORDER BY path",
        )
        .bind(repository_id)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, file)
    }

    async fn list_with_content(&self, repository_id: Uuid) -> PortResult<Vec<SourceFile>> {
        let rows = sqlx::query("SELECT * FROM source_files WHERE repository_id = $1 ORDER BY path")
            .bind(repository_id)
            .fetch_all(&self.pool)
            .await?;
        all(&rows, file)
    }

    async fn get(&self, id: Uuid) -> PortResult<Option<SourceFile>> {
        let row = sqlx::query("SELECT * FROM source_files WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        one(row, file)
    }

    async fn get_by_path(&self, repository_id: Uuid, path: &str) -> PortResult<Option<SourceFile>> {
        let row = sqlx::query("SELECT * FROM source_files WHERE repository_id = $1 AND path = $2")
            .bind(repository_id)
            .bind(path)
            .fetch_optional(&self.pool)
            .await?;
        one(row, file)
    }

    async fn save_content(&self, f: &SourceFile) -> PortResult<()> {
        sqlx::query(
            "UPDATE source_files
             SET content = $2, content_captured = $3, content_hash = $4, quarantined = $5
             WHERE id = $1",
        )
        .bind(f.id)
        .bind(&f.content)
        .bind(f.content_captured)
        .bind(&f.content_hash)
        .bind(f.quarantined)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn symbol(row: &PgRow) -> PortResult<Symbol> {
    Ok(Symbol {
        symbol_name: row.col("symbol_name")?,
        chunk_type: row.parsed("chunk_type")?,
        file_id: row.col("file_id")?,
        start_line: row.col("start_line")?,
        end_line: row.col("end_line")?,
    })
}

#[async_trait]
impl SourceChunkStore for PgStore {
    async fn replace_for_file(&self, file_id: Uuid, chunks: &[SourceChunk]) -> PortResult<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM source_chunks WHERE file_id = $1")
            .bind(file_id)
            .execute(&mut *tx)
            .await?;
        for c in chunks {
            sqlx::query(
                "INSERT INTO source_chunks (id, file_id, repository_id, chunk_type, symbol_name,
                     start_line, end_line, content, content_hash)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(c.id)
            .bind(c.file_id)
            .bind(c.repository_id)
            .bind(c.chunk_type.as_str())
            .bind(&c.symbol_name)
            .bind(c.start_line)
            .bind(c.end_line)
            .bind(&c.content)
            .bind(&c.content_hash)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn list_symbols(
        &self,
        repository_id: Uuid,
        name: Option<&str>,
    ) -> PortResult<Vec<Symbol>> {
        let rows = sqlx::query(
            "SELECT symbol_name, chunk_type, file_id, start_line, end_line FROM source_chunks
             WHERE repository_id = $1 AND ($2::text IS NULL OR symbol_name = $2)
             ORDER BY start_line",
        )
        .bind(repository_id)
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        all(&rows, symbol)
    }
}
