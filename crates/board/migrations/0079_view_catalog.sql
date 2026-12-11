-- Existing identities, owners, privacy and accepted definitions remain intact.
ALTER TABLE saved_views
    ADD COLUMN position bigint NOT NULL DEFAULT 0 CHECK (position >= 0),
    ADD COLUMN is_main boolean NOT NULL DEFAULT false,
    ADD COLUMN is_preset boolean NOT NULL DEFAULT false,
    ADD COLUMN deleted boolean NOT NULL DEFAULT false;

WITH ordered AS (
    SELECT id,row_number() OVER (PARTITION BY board_id ORDER BY created_at,id) AS position
    FROM saved_views
)
UPDATE saved_views saved SET position=ordered.position FROM ordered WHERE saved.id=ordered.id;

-- Display names are not identities; Main and a user-created table may share a name.
DROP INDEX IF EXISTS saved_views_personal_name_key;
DROP INDEX IF EXISTS saved_views_shared_name_key;
CREATE UNIQUE INDEX saved_views_one_main ON saved_views(board_id) WHERE is_main;
ALTER TABLE saved_views ADD CONSTRAINT saved_views_main_table
    CHECK (NOT is_main OR (kind='table' AND shared AND NOT deleted));
ALTER TABLE saved_views ADD CONSTRAINT saved_views_board_identity UNIQUE(board_id,id);
CREATE INDEX saved_views_catalog_order ON saved_views(board_id,position,id) WHERE NOT deleted;

CREATE TABLE view_selections (
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    account_id uuid NOT NULL,
    view_id uuid NOT NULL,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision > 0),
    view_order uuid[] NOT NULL DEFAULT '{}',
    PRIMARY KEY(board_id,account_id),
    FOREIGN KEY(board_id,view_id) REFERENCES saved_views(board_id,id)
);
