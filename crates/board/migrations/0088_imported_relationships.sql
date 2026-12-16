CREATE TABLE imported_relationship_columns (
    column_id uuid PRIMARY KEY,
    board_id uuid NOT NULL,
    target_source_board_ids text[] NOT NULL,
    FOREIGN KEY(board_id,column_id) REFERENCES board_columns(board_id,id) ON DELETE CASCADE
);
CREATE TABLE imported_relationship_edges (
    id uuid PRIMARY KEY,
    column_id uuid NOT NULL REFERENCES imported_relationship_columns ON DELETE CASCADE,
    source_board_id uuid NOT NULL,
    source_item_id uuid NOT NULL,
    target_source_item_id text NOT NULL,
    target_board_id uuid,
    target_item_id uuid,
    resolution text NOT NULL DEFAULT 'Unresolved',
    UNIQUE(column_id,source_item_id,target_source_item_id),
    FOREIGN KEY(source_board_id,source_item_id) REFERENCES board_items(board_id,id) ON DELETE CASCADE,
    FOREIGN KEY(target_board_id,target_item_id) REFERENCES board_items(board_id,id) ON DELETE SET NULL
);
CREATE INDEX imported_relationship_source ON imported_relationship_edges(source_board_id,source_item_id);
CREATE INDEX imported_relationship_target ON imported_relationship_edges(target_board_id,target_item_id);
CREATE TABLE monday_synced_items(
    item_id uuid PRIMARY KEY REFERENCES board_items(id) ON DELETE CASCADE,
    revision bigint NOT NULL
);
CREATE TABLE monday_configuration_receipts(
    request_id uuid PRIMARY KEY,
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    checked_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    result jsonb NOT NULL
);
ALTER TABLE board_item_imports ADD COLUMN delta_since timestamptz;
ALTER TABLE board_item_imports ADD COLUMN csv_delimiter text;
