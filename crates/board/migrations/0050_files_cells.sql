-- Files are assets, never scalar item_cells. A post association is reserved for
-- imported shared assets; post associations use their own table and no fictional FK is added.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','files'));
CREATE TABLE column_files (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    board_id uuid NOT NULL REFERENCES boards(id),
    item_id uuid NOT NULL,
    column_id uuid,
    original_column_id uuid NOT NULL,
    owner_id uuid NOT NULL CHECK (owner_id <> '00000000-0000-0000-0000-000000000000'),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 240),
    size bigint NOT NULL CHECK (size BETWEEN 1 AND 10485760),
    content_type text NOT NULL,
    content bytea NOT NULL CHECK (octet_length(content) BETWEEN 1 AND 10485760),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    deleted boolean NOT NULL DEFAULT false,
    post_id uuid,
    CHECK (size = octet_length(content)),
    FOREIGN KEY (board_id,item_id) REFERENCES board_items(board_id,id),
    FOREIGN KEY (board_id,column_id) REFERENCES board_columns(board_id,id),
    FOREIGN KEY (board_id,original_column_id) REFERENCES board_columns(board_id,id)
);
CREATE INDEX column_files_cell_page ON column_files(board_id,column_id,item_id,created_at DESC,id) WHERE NOT deleted;
