-- The same accepted updates used by the scheduled publisher, now editable in the item UI.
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
    FOREIGN KEY (board_id, item_id) REFERENCES board_items(board_id, id) ON DELETE CASCADE DEFERRABLE
);
ALTER TABLE item_updates ADD COLUMN IF NOT EXISTS edited boolean NOT NULL DEFAULT false;
ALTER TABLE item_updates ADD COLUMN IF NOT EXISTS pinned boolean NOT NULL DEFAULT false;
ALTER TABLE item_updates ADD COLUMN IF NOT EXISTS deleted boolean NOT NULL DEFAULT false;
CREATE INDEX IF NOT EXISTS item_updates_item ON item_updates(board_id,item_id,created_at DESC,id);
CREATE INDEX item_updates_roots ON item_updates(board_id,item_id,pinned DESC,created_at DESC,id)
    WHERE parent_id IS NULL AND NOT deleted;
CREATE TABLE item_update_reactions (
    post_id uuid NOT NULL REFERENCES item_updates(id) ON DELETE CASCADE,
    account_id uuid NOT NULL,
    kind text NOT NULL CHECK (length(kind) BETWEEN 1 AND 80),
    PRIMARY KEY (post_id,account_id,kind)
);
