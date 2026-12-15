CREATE TABLE IF NOT EXISTS workspace_chat_messages (
    id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    sequence integer NOT NULL CHECK (sequence > 0),
    author_id uuid NOT NULL,
    author_name text NOT NULL,
    body text NOT NULL,
    content_hash bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    deleted_at timestamptz,
    UNIQUE (workspace_id, sequence)
);
CREATE INDEX IF NOT EXISTS workspace_chat_latest ON workspace_chat_messages
    (workspace_id, sequence DESC) WHERE deleted_at IS NULL;

CREATE TABLE IF NOT EXISTS item_update_seen (
    post_id uuid NOT NULL REFERENCES item_updates(id) ON DELETE CASCADE,
    person_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    seen_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(post_id, person_id)
);
CREATE INDEX IF NOT EXISTS item_update_seen_order ON item_update_seen(post_id, seen_at, person_id);
