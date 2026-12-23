//! State of the sign-in of MCP clients. Secrets arrive here hashed or encrypted.

use std::time::Duration;

use mnemosyne_core::domain::entities::Timestamp;
use mnemosyne_core::ports::PortResult;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::rows::RowExt;

/// A client that never completed a sign-in is deleted after this time.
const UNUSED_CLIENT_LIFETIME: Duration = Duration::from_secs(30 * 24 * 3600);
/// A second use within this time is taken for a repeated request, and later for theft.
const REPEAT_WINDOW: Duration = Duration::from_secs(60);
/// How long a second use can be noticed.
const USED_TOKEN_LIFETIME: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone)]
pub struct PgOAuthStore {
    pool: PgPool,
}

/// An application that registered itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthClient {
    pub id: Uuid,
    pub name: Option<String>,
    pub redirect_uris: Vec<String>,
    pub scopes: Vec<String>,
}

/// A sign-in in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignIn {
    pub client_id: Uuid,
    pub redirect_uri: String,
    /// Returned to the client as it is.
    pub client_state: Option<String>,
    pub code_challenge: String,
    pub scopes: Vec<String>,
    /// PKCE verifier for the identity provider.
    pub encrypted_verifier: Vec<u8>,
}

/// What identifies a sign-in: a secret in its URLs, and one in a cookie of its browser.
#[derive(Clone, Copy)]
pub struct SignInKey<'a> {
    pub state_hash: &'a [u8],
    pub browser_hash: &'a [u8],
}

/// Access of a client on behalf of a user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub id: Uuid,
    pub client_id: Uuid,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub scopes: Vec<String>,
    /// Tokens of the identity provider.
    pub encrypted_access_token: Vec<u8>,
    pub encrypted_refresh_token: Option<Vec<u8>>,
    pub access_expires_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Code,
    Access,
    Refresh,
}

impl TokenKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Access => "access",
            Self::Refresh => "refresh",
        }
    }
}

/// A code or token to accept from now on.
pub struct NewToken<'a> {
    pub kind: TokenKind,
    pub hash: &'a [u8],
    pub expires_at: Timestamp,
}

const SIGN_IN_COLUMNS: &str =
    "client_id, redirect_uri, client_state, code_challenge, scopes, encrypted_verifier";

fn sign_in(row: &PgRow) -> PortResult<SignIn> {
    Ok(SignIn {
        client_id: row.col("client_id")?,
        redirect_uri: row.col("redirect_uri")?,
        client_state: row.col("client_state")?,
        code_challenge: row.col("code_challenge")?,
        scopes: row.col("scopes")?,
        encrypted_verifier: row.col("encrypted_verifier")?,
    })
}

fn grant(row: &PgRow) -> PortResult<Grant> {
    Ok(Grant {
        id: row.col("id")?,
        client_id: row.col("client_id")?,
        redirect_uri: row.col("redirect_uri")?,
        code_challenge: row.col("code_challenge")?,
        scopes: row.col("scopes")?,
        encrypted_access_token: row.col("encrypted_access_token")?,
        encrypted_refresh_token: row.col("encrypted_refresh_token")?,
        access_expires_at: row.col("access_expires_at")?,
    })
}

impl PgOAuthStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn add_client(&self, client: &OAuthClient) -> PortResult<()> {
        sqlx::query(
            "INSERT INTO oauth_clients (id, name, redirect_uris, scopes) VALUES ($1, $2, $3, $4)",
        )
        .bind(client.id)
        .bind(&client.name)
        .bind(&client.redirect_uris)
        .bind(&client.scopes)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn client(&self, id: Uuid) -> PortResult<Option<OAuthClient>> {
        let row = sqlx::query("SELECT * FROM oauth_clients WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| {
            Ok(OAuthClient {
                id: row.col("id")?,
                name: row.col("name")?,
                redirect_uris: row.col("redirect_uris")?,
                scopes: row.col("scopes")?,
            })
        })
        .transpose()
    }

    /// Also deletes what has expired.
    pub async fn start_sign_in(
        &self,
        key: SignInKey<'_>,
        sign_in: &SignIn,
        lifetime: Duration,
    ) -> PortResult<()> {
        self.delete_expired(sign_in.client_id).await?;
        sqlx::query(
            "INSERT INTO oauth_sign_ins (
                 state_hash, browser_hash, client_id, redirect_uri, client_state, code_challenge,
                 scopes, encrypted_verifier, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now() + $9)",
        )
        .bind(key.state_hash)
        .bind(key.browser_hash)
        .bind(sign_in.client_id)
        .bind(&sign_in.redirect_uri)
        .bind(&sign_in.client_state)
        .bind(&sign_in.code_challenge)
        .bind(&sign_in.scopes)
        .bind(&sign_in.encrypted_verifier)
        .bind(lifetime)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Record that the user agreed. Possible once.
    pub async fn approve_sign_in(&self, key: SignInKey<'_>) -> PortResult<Option<SignIn>> {
        self.change_sign_in(
            key,
            &format!(
                "UPDATE oauth_sign_ins SET approved = true
                 WHERE state_hash = $1 AND browser_hash = $2 AND NOT approved
                     AND expires_at > now()
                 RETURNING {SIGN_IN_COLUMNS}"
            ),
        )
        .await
    }

    /// End a sign-in that the user did not approve.
    pub async fn deny_sign_in(&self, key: SignInKey<'_>) -> PortResult<Option<SignIn>> {
        self.end_sign_in(key, false).await
    }

    /// End a sign-in that the user approved.
    pub async fn finish_sign_in(&self, key: SignInKey<'_>) -> PortResult<Option<SignIn>> {
        self.end_sign_in(key, true).await
    }

    async fn end_sign_in(&self, key: SignInKey<'_>, approved: bool) -> PortResult<Option<SignIn>> {
        self.change_sign_in(
            key,
            &format!(
                "DELETE FROM oauth_sign_ins
                 WHERE state_hash = $1 AND browser_hash = $2 AND approved = {approved}
                     AND expires_at > now()
                 RETURNING {SIGN_IN_COLUMNS}"
            ),
        )
        .await
    }

    async fn change_sign_in(&self, key: SignInKey<'_>, sql: &str) -> PortResult<Option<SignIn>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(key.state_hash)
            .bind(key.browser_hash)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(sign_in).transpose()
    }

    /// Record a completed sign-in, for the client to collect with the code.
    pub async fn add_grant(&self, grant: &Grant, code: NewToken<'_>) -> PortResult<()> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("UPDATE oauth_clients SET signed_in_at = now() WHERE id = $1")
            .bind(grant.client_id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "INSERT INTO oauth_grants (
                 id, client_id, redirect_uri, code_challenge, scopes, encrypted_access_token,
                 encrypted_refresh_token, access_expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(grant.id)
        .bind(grant.client_id)
        .bind(&grant.redirect_uri)
        .bind(&grant.code_challenge)
        .bind(&grant.scopes)
        .bind(&grant.encrypted_access_token)
        .bind(&grant.encrypted_refresh_token)
        .bind(grant.access_expires_at)
        .execute(&mut *transaction)
        .await?;
        add_token(&mut transaction, grant.id, &code).await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Use a code or refresh token, which works once. A later second use means that someone
    /// else has it too, and ends the grant.
    pub async fn redeem(
        &self,
        kind: TokenKind,
        hash: &[u8],
        client_id: Uuid,
    ) -> PortResult<Option<Grant>> {
        let row = sqlx::query(
            "UPDATE oauth_tokens t SET used_at = now(), expires_at = now() + $4
             FROM oauth_grants g
             WHERE g.id = t.grant_id AND g.client_id = $3 AND t.hash = $1 AND t.kind = $2
                 AND t.used_at IS NULL AND t.expires_at > now()
             RETURNING g.*",
        )
        .bind(hash)
        .bind(kind.as_str())
        .bind(client_id)
        .bind(USED_TOKEN_LIFETIME)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(row) = row {
            return Ok(Some(grant(&row)?));
        }
        let ended = sqlx::query(
            "DELETE FROM oauth_grants WHERE client_id = $2 AND id = (
                 SELECT grant_id FROM oauth_tokens WHERE hash = $1 AND used_at < now() - $3)",
        )
        .bind(hash)
        .bind(client_id)
        .bind(REPEAT_WINDOW)
        .execute(&self.pool)
        .await?;
        if ended.rows_affected() > 0 {
            tracing::warn!(%client_id, "a used OAuth token was presented again: grant revoked");
        }
        Ok(None)
    }

    /// Make a token usable again after a failure that was not the client's.
    pub async fn restore(&self, hash: &[u8], expires_at: Timestamp) -> PortResult<()> {
        sqlx::query("UPDATE oauth_tokens SET used_at = NULL, expires_at = $2 WHERE hash = $1")
            .bind(hash)
            .bind(expires_at)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Store the current tokens of the identity provider, and accept `tokens` for the grant.
    /// Returns false if the grant has been revoked.
    pub async fn renew_grant(&self, grant: &Grant, tokens: &[NewToken<'_>]) -> PortResult<bool> {
        let mut transaction = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE oauth_grants SET scopes = $2, encrypted_access_token = $3,
                 encrypted_refresh_token = $4, access_expires_at = $5
             WHERE id = $1",
        )
        .bind(grant.id)
        .bind(&grant.scopes)
        .bind(&grant.encrypted_access_token)
        .bind(&grant.encrypted_refresh_token)
        .bind(grant.access_expires_at)
        .execute(&mut *transaction)
        .await?;
        if updated.rows_affected() == 0 {
            return Ok(false);
        }
        for token in tokens {
            add_token(&mut transaction, grant.id, token).await?;
        }
        transaction.commit().await?;
        Ok(true)
    }

    /// The identity provider's token behind an access token.
    pub async fn encrypted_access_token(&self, hash: &[u8]) -> PortResult<Option<Vec<u8>>> {
        let token = sqlx::query_scalar(
            "SELECT g.encrypted_access_token FROM oauth_tokens t
             JOIN oauth_grants g ON g.id = t.grant_id
             WHERE t.hash = $1 AND t.kind = 'access' AND t.expires_at > now()",
        )
        .bind(hash)
        .fetch_optional(&self.pool)
        .await?;
        Ok(token)
    }

    pub async fn revoke_grant(&self, id: Uuid) -> PortResult<()> {
        sqlx::query("DELETE FROM oauth_grants WHERE id = $1").bind(id).execute(&self.pool).await?;
        Ok(())
    }

    /// Revoke the grant that a token of any kind belongs to.
    pub async fn revoke_token(&self, hash: &[u8], client_id: Uuid) -> PortResult<()> {
        sqlx::query(
            "DELETE FROM oauth_grants WHERE client_id = $2
                 AND id = (SELECT grant_id FROM oauth_tokens WHERE hash = $1)",
        )
        .bind(hash)
        .bind(client_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// `client_id` is in use and stays.
    async fn delete_expired(&self, client_id: Uuid) -> PortResult<()> {
        sqlx::query("DELETE FROM oauth_sign_ins WHERE expires_at <= now()")
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM oauth_tokens WHERE expires_at <= now()")
            .execute(&self.pool)
            .await?;
        sqlx::query(
            "DELETE FROM oauth_grants g
             WHERE NOT EXISTS (SELECT FROM oauth_tokens WHERE grant_id = g.id)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "DELETE FROM oauth_clients
             WHERE signed_in_at IS NULL AND created_at < now() - $1 AND id <> $2",
        )
        .bind(UNUSED_CLIENT_LIFETIME)
        .bind(client_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

async fn add_token(
    transaction: &mut Transaction<'_, Postgres>,
    grant_id: Uuid,
    token: &NewToken<'_>,
) -> PortResult<()> {
    sqlx::query(
        "INSERT INTO oauth_tokens (hash, kind, grant_id, expires_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(token.hash)
    .bind(token.kind.as_str())
    .bind(grant_id)
    .bind(token.expires_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}
