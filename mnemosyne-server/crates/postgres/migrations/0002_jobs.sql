-- Background jobs. A row exists while its job waits or runs, and is deleted when it ends.
CREATE TABLE jobs (
    id uuid PRIMARY KEY,
    job jsonb NOT NULL,
    -- Set for syncs.
    repository_id uuid REFERENCES repositories (id) ON DELETE CASCADE,
    run_at timestamptz NOT NULL,
    -- Number of times a worker started the job. Also identifies the current worker.
    attempts integer NOT NULL DEFAULT 0,
    -- Set while a worker runs the job. A worker that stops renewing it loses the job.
    lease_expires_at timestamptz
);
CREATE INDEX jobs_run_at ON jobs (run_at);
-- At most one running sync per repository.
CREATE UNIQUE INDEX jobs_running_sync ON jobs (repository_id) WHERE lease_expires_at IS NOT NULL;

-- Days whose daily run some worker has started.
CREATE TABLE daily_runs (
    day date PRIMARY KEY,
    claimed_at timestamptz NOT NULL DEFAULT now()
);
