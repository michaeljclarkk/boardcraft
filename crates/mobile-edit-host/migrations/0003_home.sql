-- Home's per-account state: the star and the recent-destination list. Both are
-- keyed by the account and the board identity, never by a board name.
CREATE TABLE IF NOT EXISTS board_favorites (
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, board_id)
);

CREATE TABLE IF NOT EXISTS board_visits (
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    visited_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, board_id)
);

CREATE INDEX IF NOT EXISTS board_visits_recent
    ON board_visits (account_id, visited_at DESC);
