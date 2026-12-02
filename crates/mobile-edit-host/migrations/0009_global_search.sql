CREATE TABLE IF NOT EXISTS global_search_profiles (
    account_id uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    data jsonb NOT NULL DEFAULT '{}'::jsonb
);
