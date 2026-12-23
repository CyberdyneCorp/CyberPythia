-- Sign-in of MCP clients. Codes and tokens are stored as SHA-256 hashes. What belongs to the
-- identity provider is encrypted.
CREATE TABLE oauth_clients (
    id uuid PRIMARY KEY,
    name text,
    redirect_uris text[] NOT NULL,
    scopes text[] NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    -- Clients that never complete a sign-in are deleted after some time.
    signed_in_at timestamptz
);

-- Sign-ins in progress.
CREATE TABLE oauth_sign_ins (
    state_hash bytea PRIMARY KEY,
    -- The browser that started the sign-in is the only one that can continue it.
    browser_hash bytea NOT NULL,
    client_id uuid NOT NULL REFERENCES oauth_clients (id) ON DELETE CASCADE,
    redirect_uri text NOT NULL,
    client_state text,
    code_challenge text NOT NULL,
    scopes text[] NOT NULL,
    encrypted_verifier bytea NOT NULL,
    approved boolean NOT NULL DEFAULT false,
    expires_at timestamptz NOT NULL
);
CREATE INDEX oauth_sign_ins_client_id ON oauth_sign_ins (client_id);

-- What a user granted to a client. Exists as long as it has tokens.
CREATE TABLE oauth_grants (
    id uuid PRIMARY KEY,
    client_id uuid NOT NULL REFERENCES oauth_clients (id) ON DELETE CASCADE,
    redirect_uri text NOT NULL,
    code_challenge text NOT NULL,
    scopes text[] NOT NULL,
    encrypted_access_token bytea NOT NULL,
    encrypted_refresh_token bytea,
    access_expires_at timestamptz NOT NULL
);
CREATE INDEX oauth_grants_client_id ON oauth_grants (client_id);

CREATE TABLE oauth_tokens (
    hash bytea PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('code', 'access', 'refresh')),
    grant_id uuid NOT NULL REFERENCES oauth_grants (id) ON DELETE CASCADE,
    expires_at timestamptz NOT NULL,
    -- Codes and refresh tokens work once. They are kept for a while to notice a second use.
    used_at timestamptz
);
CREATE INDEX oauth_tokens_grant_id ON oauth_tokens (grant_id);
