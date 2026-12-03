ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','files','connect_boards','progress_tracking','formula','mirror'));

ALTER TABLE board_columns
    ADD COLUMN mirror_connection_column_id uuid,
    ADD COLUMN mirror_board_ids uuid[] NOT NULL DEFAULT '{}',
    ADD COLUMN mirror_column_ids uuid[] NOT NULL DEFAULT '{}',
    ADD COLUMN mirror_numbers smallint NOT NULL DEFAULT 0 CHECK (mirror_numbers BETWEEN 0 AND 3),
    ADD COLUMN mirror_done_only boolean NOT NULL DEFAULT false,
    ADD CHECK ((mirror_connection_column_id IS NULL AND cardinality(mirror_board_ids) = 0
            AND cardinality(mirror_column_ids) = 0 AND mirror_numbers = 0 AND NOT mirror_done_only)
        OR (kind = 'mirror' AND mirror_connection_column_id IS NOT NULL
            AND cardinality(mirror_board_ids) BETWEEN 1 AND 50
            AND cardinality(mirror_board_ids) = cardinality(mirror_column_ids)));
