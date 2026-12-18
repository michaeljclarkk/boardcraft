CREATE TABLE IF NOT EXISTS account_import_runs (
    id uuid PRIMARY KEY,
    owner_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    file_name text NOT NULL,
    subdomain text NOT NULL,
    state text NOT NULL,
    message text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS account_import_runs_by_owner
    ON account_import_runs(owner_id, created_at DESC);
