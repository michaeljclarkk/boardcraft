-- Native Connect boards settings and edges; captured import edges remain a separate future source.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','files','connect_boards'));
ALTER TABLE board_columns ADD COLUMN connected_board_ids uuid[] NOT NULL DEFAULT '{}',
    ADD COLUMN allow_multiple_connections boolean NOT NULL DEFAULT true,
    ADD CHECK (cardinality(connected_board_ids) <= 50);
CREATE TABLE item_connections (
    board_id uuid NOT NULL,
    column_id uuid NOT NULL,
    item_id uuid NOT NULL,
    target_item_id uuid NOT NULL REFERENCES board_items(id),
    PRIMARY KEY(column_id,item_id,target_item_id),
    FOREIGN KEY(board_id,column_id) REFERENCES board_columns(board_id,id),
    FOREIGN KEY(board_id,item_id) REFERENCES board_items(board_id,id)
);
CREATE INDEX item_connections_target ON item_connections(target_item_id);
