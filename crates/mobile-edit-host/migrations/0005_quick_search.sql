CREATE TABLE IF NOT EXISTS quick_search_visits (
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('item','workspace')),
    target_id uuid NOT NULL,
    visited_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, kind, target_id)
);

CREATE TABLE IF NOT EXISTS quick_search_queries (
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    query text NOT NULL,
    searched_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, query)
);
