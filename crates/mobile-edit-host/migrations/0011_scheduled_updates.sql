-- Durable scheduled updates and the accepted item updates they publish. The
-- publisher owns one transaction per due intent; the post identity is fixed
-- before acknowledgement so a replay can never duplicate the update.
CREATE TABLE IF NOT EXISTS item_updates (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    item_id uuid NOT NULL,
    parent_id uuid REFERENCES item_updates(id) ON DELETE CASCADE,
    author_id uuid NOT NULL,
    body text NOT NULL CHECK (length(body) BETWEEN 1 AND 100000),
    source_id text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (board_id, item_id) REFERENCES board_items(board_id, id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS item_updates_item
    ON item_updates (board_id, item_id, created_at DESC, id);

CREATE TABLE IF NOT EXISTS scheduled_updates (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    item_id uuid NOT NULL,
    parent_id uuid REFERENCES item_updates(id) ON DELETE SET NULL,
    author_id uuid NOT NULL,
    body text NOT NULL CHECK (length(body) BETWEEN 1 AND 100000),
    scheduled_at timestamptz NOT NULL,
    state text NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'published', 'cancelled', 'failed')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    automatic_attempts integer NOT NULL DEFAULT 0 CHECK (automatic_attempts BETWEEN 0 AND 5),
    next_attempt_at timestamptz,
    error text,
    revision integer NOT NULL DEFAULT 1 CHECK (revision > 0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS scheduled_updates_due
    ON scheduled_updates (state, next_attempt_at, id)
    WHERE state IN ('pending', 'failed');
