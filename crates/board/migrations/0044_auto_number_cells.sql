-- Auto number is a read-only derived rank; settings default to prefix "", per-group, ascending.
ALTER TABLE board_columns
    ADD COLUMN auto_number_prefix text NOT NULL DEFAULT '',
    ADD COLUMN auto_number_across_board boolean NOT NULL DEFAULT false,
    ADD COLUMN auto_number_descending boolean NOT NULL DEFAULT false;
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number'));
ALTER TABLE item_cells DROP CONSTRAINT IF EXISTS item_cells_kind_check;
ALTER TABLE item_cells ADD CONSTRAINT item_cells_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number'));
