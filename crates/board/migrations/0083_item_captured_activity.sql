-- Bounded, read-only projection of the preserved Monday source activity.
CREATE TABLE imported_activity_indexes (
    import_id uuid PRIMARY KEY REFERENCES board_item_imports(id) ON DELETE CASCADE,
    content_hash text NOT NULL,
    projection_version integer NOT NULL,
    captured_at timestamptz,
    coverage text NOT NULL
);
CREATE TABLE imported_item_activity (
    import_id uuid NOT NULL REFERENCES board_item_imports(id) ON DELETE CASCADE,
    id text NOT NULL,
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    item_id uuid,
    actor_name text NOT NULL,
    occurred_at timestamptz,
    description text NOT NULL,
    column_name text NOT NULL,
    previous_value text NOT NULL,
    current_value text NOT NULL,
    PRIMARY KEY(import_id,id),
    FOREIGN KEY(board_id,item_id) REFERENCES board_items(board_id,id) ON DELETE CASCADE DEFERRABLE
);
CREATE INDEX imported_item_activity_page ON imported_item_activity(import_id,board_id,item_id,occurred_at DESC NULLS LAST,id);
