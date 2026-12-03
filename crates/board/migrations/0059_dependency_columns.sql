ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','files','connect_boards','progress_tracking','formula','mirror','time_tracking','dependency'));

ALTER TABLE board_columns ADD CONSTRAINT dependency_same_board
    CHECK (kind <> 'dependency' OR (connected_board_ids = ARRAY[board_id] AND allow_multiple_connections));

CREATE UNIQUE INDEX board_one_dependency ON board_columns(board_id)
    WHERE kind = 'dependency' AND state IN (0,1);
