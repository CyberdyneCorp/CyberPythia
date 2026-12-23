-- The schema the Python release leaves at Alembic revision 0010, as dumped by pg_dump from a
-- database upgraded through every revision. `alembic_version` is part of it so that the
-- Python release can start on a database created here.


CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;

CREATE EXTENSION IF NOT EXISTS unaccent WITH SCHEMA public;

CREATE EXTENSION IF NOT EXISTS vector WITH SCHEMA public;

CREATE TABLE public.agent_memories (
    id uuid NOT NULL,
    repository_id uuid,
    organization character varying(200),
    kind character varying(32) DEFAULT 'note'::character varying NOT NULL,
    content text NOT NULL,
    author character varying(200) NOT NULL,
    created_at timestamp with time zone NOT NULL
);

CREATE TABLE public.alembic_version (
    version_num character varying(32) NOT NULL
);

CREATE TABLE public.api_keys (
    id uuid NOT NULL,
    label character varying(200) NOT NULL,
    prefix character varying(32) NOT NULL,
    key_hash character varying(64) NOT NULL,
    created_by character varying(200) NOT NULL,
    created_at timestamp with time zone NOT NULL,
    expires_at timestamp with time zone,
    revoked boolean DEFAULT false NOT NULL,
    allowed_organizations jsonb
);

CREATE TABLE public.audit_log (
    id uuid NOT NULL,
    subject character varying(200) NOT NULL,
    client_id character varying(200),
    operation character varying(200) NOT NULL,
    target character varying(500),
    outcome character varying(20) NOT NULL,
    occurred_at timestamp with time zone NOT NULL
);

CREATE TABLE public.context_packs (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    query text NOT NULL,
    query_hash character varying(64) NOT NULL,
    mode character varying(30) NOT NULL,
    payload jsonb NOT NULL,
    sync_timestamp character varying(40) NOT NULL,
    created_at timestamp with time zone
);

CREATE TABLE public.document_chunks (
    id uuid NOT NULL,
    document_id uuid NOT NULL,
    repository_id uuid NOT NULL,
    chunk_index integer NOT NULL,
    content text NOT NULL,
    embedding public.vector(1536)
);

CREATE TABLE public.documents (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    path character varying(1000) NOT NULL,
    type character varying(30) NOT NULL,
    title character varying(500) NOT NULL,
    content text,
    content_hash character varying(64) NOT NULL,
    last_commit_sha character varying(64),
    quarantined boolean NOT NULL,
    embedding_status character varying(20) NOT NULL,
    captured_at timestamp with time zone
);

CREATE TABLE public.github_connections (
    id uuid NOT NULL,
    owner character varying(200) NOT NULL,
    owner_type character varying(20) NOT NULL,
    encrypted_token bytea,
    token_hint character varying(8) DEFAULT ''::character varying NOT NULL,
    permissions jsonb NOT NULL,
    status character varying(20) NOT NULL,
    created_at timestamp with time zone NOT NULL,
    updated_at timestamp with time zone NOT NULL,
    kind character varying(20) DEFAULT 'pat'::character varying NOT NULL,
    app_id character varying(50),
    installation_id character varying(50),
    encrypted_private_key bytea,
    encrypted_webhook_secret bytea
);

CREATE TABLE public.issues (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    github_issue_id bigint NOT NULL,
    number integer NOT NULL,
    title text NOT NULL,
    body text,
    state character varying(20) NOT NULL,
    author character varying(200),
    labels jsonb NOT NULL,
    assignees jsonb NOT NULL,
    milestone character varying(300),
    created_at timestamp with time zone,
    updated_at timestamp with time zone,
    closed_at timestamp with time zone,
    comments_count integer NOT NULL,
    first_response_at timestamp with time zone,
    reopened_count integer DEFAULT 0 NOT NULL
);

CREATE TABLE public.milestones (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    number integer NOT NULL,
    title text NOT NULL,
    state character varying(20) NOT NULL,
    due_on timestamp with time zone,
    open_issues integer DEFAULT 0 NOT NULL,
    closed_issues integer DEFAULT 0 NOT NULL,
    updated_at timestamp with time zone
);

CREATE TABLE public.openspec_changes (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    change_id character varying(300) NOT NULL,
    path character varying(1000) NOT NULL,
    status character varying(20) NOT NULL,
    proposal text,
    design text,
    tasks text,
    affected_specs jsonb NOT NULL,
    content_hash character varying(64) NOT NULL
);

CREATE TABLE public.organizations (
    id uuid NOT NULL,
    login character varying(200) NOT NULL,
    sync_enabled boolean DEFAULT true NOT NULL
);

CREATE TABLE public.pull_requests (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    github_pr_id bigint NOT NULL,
    number integer NOT NULL,
    title text NOT NULL,
    body text,
    state character varying(20) NOT NULL,
    merged boolean NOT NULL,
    author character varying(200),
    reviewers jsonb NOT NULL,
    created_at timestamp with time zone,
    updated_at timestamp with time zone,
    closed_at timestamp with time zone,
    merged_at timestamp with time zone,
    first_review_at timestamp with time zone,
    changed_files integer NOT NULL,
    additions integer NOT NULL,
    deletions integer NOT NULL,
    review_decision character varying(50)
);

CREATE TABLE public.repositories (
    id uuid NOT NULL,
    connection_id uuid NOT NULL,
    github_id bigint NOT NULL,
    full_name character varying(300) NOT NULL,
    description text,
    visibility character varying(20) NOT NULL,
    default_branch character varying(200) NOT NULL,
    primary_language character varying(100),
    archived boolean NOT NULL,
    github_updated_at timestamp with time zone,
    enabled boolean NOT NULL,
    indexing_mode character varying(30) NOT NULL,
    last_synced_at timestamp with time zone
);

CREATE TABLE public.repository_metrics (
    repository_id uuid NOT NULL,
    issue_metrics jsonb NOT NULL,
    pr_metrics jsonb NOT NULL,
    summary jsonb NOT NULL,
    computed_at timestamp with time zone NOT NULL
);

CREATE TABLE public.repository_metrics_snapshots (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    captured_on date NOT NULL,
    captured_at timestamp with time zone NOT NULL,
    open_issues integer DEFAULT 0 NOT NULL,
    closed_issues integer DEFAULT 0 NOT NULL,
    open_prs integer DEFAULT 0 NOT NULL,
    merged_prs integer DEFAULT 0 NOT NULL,
    median_cycle_seconds double precision,
    health_overall double precision
);

CREATE TABLE public.repository_readiness_snapshots (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    captured_on date NOT NULL,
    captured_at timestamp with time zone NOT NULL,
    gate character varying(16) NOT NULL
);

CREATE TABLE public.source_chunks (
    id uuid NOT NULL,
    file_id uuid NOT NULL,
    repository_id uuid NOT NULL,
    chunk_type character varying(20) NOT NULL,
    symbol_name character varying(300),
    start_line integer NOT NULL,
    end_line integer NOT NULL,
    content text NOT NULL,
    content_hash character varying(64) NOT NULL,
    embedding public.vector(1536)
);

CREATE TABLE public.source_files (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    path character varying(1000) NOT NULL,
    extension character varying(50),
    language character varying(100),
    size_bytes bigint NOT NULL,
    sha character varying(64) NOT NULL,
    is_binary boolean NOT NULL,
    is_important boolean NOT NULL,
    important_kind character varying(50),
    last_seen_at timestamp with time zone,
    content text,
    content_captured boolean DEFAULT false NOT NULL,
    content_hash character varying(64),
    quarantined boolean DEFAULT false NOT NULL
);

CREATE TABLE public.sync_jobs (
    id uuid NOT NULL,
    repository_id uuid NOT NULL,
    mode character varying(30) NOT NULL,
    status character varying(20) NOT NULL,
    steps jsonb NOT NULL,
    started_at timestamp with time zone,
    finished_at timestamp with time zone,
    triggered_by character varying(200)
);

CREATE TABLE public.sync_run_history (
    id uuid NOT NULL,
    trigger character varying(30) NOT NULL,
    started_at timestamp with time zone NOT NULL,
    finished_at timestamp with time zone NOT NULL,
    discovered integer DEFAULT 0 NOT NULL,
    newly_enabled integer DEFAULT 0 NOT NULL,
    skipped_archived integer DEFAULT 0 NOT NULL,
    enqueued integer DEFAULT 0 NOT NULL,
    skipped integer DEFAULT 0 NOT NULL,
    failed integer DEFAULT 0 NOT NULL
);

CREATE TABLE public.webhook_deliveries (
    id uuid NOT NULL,
    delivery_id character varying(200) NOT NULL,
    event character varying(60) NOT NULL,
    action character varying(60),
    repository_full_name character varying(300),
    outcome character varying(20) NOT NULL,
    received_at timestamp with time zone NOT NULL
);

ALTER TABLE ONLY public.agent_memories
    ADD CONSTRAINT agent_memories_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.alembic_version
    ADD CONSTRAINT alembic_version_pkc PRIMARY KEY (version_num);

ALTER TABLE ONLY public.api_keys
    ADD CONSTRAINT api_keys_key_hash_key UNIQUE (key_hash);

ALTER TABLE ONLY public.api_keys
    ADD CONSTRAINT api_keys_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.context_packs
    ADD CONSTRAINT context_packs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.document_chunks
    ADD CONSTRAINT document_chunks_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.documents
    ADD CONSTRAINT documents_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.documents
    ADD CONSTRAINT documents_repository_id_path_key UNIQUE (repository_id, path);

ALTER TABLE ONLY public.github_connections
    ADD CONSTRAINT github_connections_owner_key UNIQUE (owner);

ALTER TABLE ONLY public.github_connections
    ADD CONSTRAINT github_connections_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.issues
    ADD CONSTRAINT issues_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.issues
    ADD CONSTRAINT issues_repository_id_number_key UNIQUE (repository_id, number);

ALTER TABLE ONLY public.milestones
    ADD CONSTRAINT milestones_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.openspec_changes
    ADD CONSTRAINT openspec_changes_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.openspec_changes
    ADD CONSTRAINT openspec_changes_repository_id_change_id_key UNIQUE (repository_id, change_id);

ALTER TABLE ONLY public.organizations
    ADD CONSTRAINT organizations_login_key UNIQUE (login);

ALTER TABLE ONLY public.organizations
    ADD CONSTRAINT organizations_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.pull_requests
    ADD CONSTRAINT pull_requests_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.pull_requests
    ADD CONSTRAINT pull_requests_repository_id_number_key UNIQUE (repository_id, number);

ALTER TABLE ONLY public.repositories
    ADD CONSTRAINT repositories_github_id_key UNIQUE (github_id);

ALTER TABLE ONLY public.repositories
    ADD CONSTRAINT repositories_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.repository_metrics
    ADD CONSTRAINT repository_metrics_pkey PRIMARY KEY (repository_id);

ALTER TABLE ONLY public.repository_metrics_snapshots
    ADD CONSTRAINT repository_metrics_snapshots_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.repository_readiness_snapshots
    ADD CONSTRAINT repository_readiness_snapshots_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.repository_readiness_snapshots
    ADD CONSTRAINT repository_readiness_snapshots_repository_id_captured_on_key UNIQUE (repository_id, captured_on);

ALTER TABLE ONLY public.source_chunks
    ADD CONSTRAINT source_chunks_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.source_files
    ADD CONSTRAINT source_files_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.source_files
    ADD CONSTRAINT source_files_repository_id_path_key UNIQUE (repository_id, path);

ALTER TABLE ONLY public.sync_jobs
    ADD CONSTRAINT sync_jobs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.sync_run_history
    ADD CONSTRAINT sync_run_history_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.milestones
    ADD CONSTRAINT uq_milestone_repo_number UNIQUE (repository_id, number);

ALTER TABLE ONLY public.repository_metrics_snapshots
    ADD CONSTRAINT uq_snapshot_repo_day UNIQUE (repository_id, captured_on);

ALTER TABLE ONLY public.webhook_deliveries
    ADD CONSTRAINT webhook_deliveries_delivery_id_key UNIQUE (delivery_id);

ALTER TABLE ONLY public.webhook_deliveries
    ADD CONSTRAINT webhook_deliveries_pkey PRIMARY KEY (id);

CREATE INDEX ix_agent_memories_organization ON public.agent_memories USING btree (organization);

CREATE INDEX ix_agent_memories_repository_id ON public.agent_memories USING btree (repository_id);

CREATE UNIQUE INDEX ix_api_keys_key_hash ON public.api_keys USING btree (key_hash);

CREATE INDEX ix_audit_log_occurred_at ON public.audit_log USING btree (occurred_at);

CREATE INDEX ix_audit_log_subject ON public.audit_log USING btree (subject);

CREATE INDEX ix_context_packs_cache ON public.context_packs USING btree (repository_id, query_hash, mode, sync_timestamp);

CREATE INDEX ix_context_packs_repository_id ON public.context_packs USING btree (repository_id);

CREATE INDEX ix_document_chunks_document_id ON public.document_chunks USING btree (document_id);

CREATE INDEX ix_document_chunks_repository_id ON public.document_chunks USING btree (repository_id);

CREATE INDEX ix_documents_repository_id ON public.documents USING btree (repository_id);

CREATE INDEX ix_github_connections_installation ON public.github_connections USING btree (installation_id);

CREATE INDEX ix_issues_repo_state ON public.issues USING btree (repository_id, state);

CREATE INDEX ix_issues_repository_id ON public.issues USING btree (repository_id);

CREATE INDEX ix_metrics_snapshots_repo ON public.repository_metrics_snapshots USING btree (repository_id);

CREATE INDEX ix_milestones_repo ON public.milestones USING btree (repository_id);

CREATE INDEX ix_openspec_changes_repository_id ON public.openspec_changes USING btree (repository_id);

CREATE UNIQUE INDEX ix_organizations_login ON public.organizations USING btree (login);

CREATE INDEX ix_prs_repo_state ON public.pull_requests USING btree (repository_id, state);

CREATE INDEX ix_pull_requests_repository_id ON public.pull_requests USING btree (repository_id);

CREATE UNIQUE INDEX ix_repositories_full_name ON public.repositories USING btree (full_name);

CREATE INDEX ix_repository_readiness_snapshots_repository_id ON public.repository_readiness_snapshots USING btree (repository_id);

CREATE INDEX ix_source_chunks_file_id ON public.source_chunks USING btree (file_id);

CREATE INDEX ix_source_chunks_repo ON public.source_chunks USING btree (repository_id);

CREATE INDEX ix_source_chunks_symbol ON public.source_chunks USING btree (repository_id, symbol_name);

CREATE INDEX ix_source_files_repository_id ON public.source_files USING btree (repository_id);

CREATE INDEX ix_sync_jobs_repository_id ON public.sync_jobs USING btree (repository_id);

CREATE INDEX ix_sync_run_history_finished_at ON public.sync_run_history USING btree (finished_at);

CREATE INDEX ix_webhook_deliveries_delivery_id ON public.webhook_deliveries USING btree (delivery_id);

CREATE INDEX ix_webhook_deliveries_received_at ON public.webhook_deliveries USING btree (received_at);

ALTER TABLE ONLY public.agent_memories
    ADD CONSTRAINT agent_memories_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.context_packs
    ADD CONSTRAINT context_packs_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.document_chunks
    ADD CONSTRAINT document_chunks_document_id_fkey FOREIGN KEY (document_id) REFERENCES public.documents(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.document_chunks
    ADD CONSTRAINT document_chunks_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.documents
    ADD CONSTRAINT documents_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.issues
    ADD CONSTRAINT issues_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.milestones
    ADD CONSTRAINT milestones_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.openspec_changes
    ADD CONSTRAINT openspec_changes_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.pull_requests
    ADD CONSTRAINT pull_requests_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.repositories
    ADD CONSTRAINT repositories_connection_id_fkey FOREIGN KEY (connection_id) REFERENCES public.github_connections(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.repository_metrics
    ADD CONSTRAINT repository_metrics_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.repository_metrics_snapshots
    ADD CONSTRAINT repository_metrics_snapshots_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.repository_readiness_snapshots
    ADD CONSTRAINT repository_readiness_snapshots_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.source_chunks
    ADD CONSTRAINT source_chunks_file_id_fkey FOREIGN KEY (file_id) REFERENCES public.source_files(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.source_chunks
    ADD CONSTRAINT source_chunks_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.source_files
    ADD CONSTRAINT source_files_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

ALTER TABLE ONLY public.sync_jobs
    ADD CONSTRAINT sync_jobs_repository_id_fkey FOREIGN KEY (repository_id) REFERENCES public.repositories(id) ON DELETE CASCADE;

INSERT INTO public.alembic_version (version_num) VALUES ('0010');
