-- Button is a read-only action cell; settings default to the source copy and blue.
ALTER TABLE board_columns
    ADD COLUMN button_text text NOT NULL DEFAULT 'Click me',
    ADD COLUMN button_color text NOT NULL DEFAULT '#0073ea';
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button'));
ALTER TABLE item_cells DROP CONSTRAINT IF EXISTS item_cells_kind_check;
ALTER TABLE item_cells ADD CONSTRAINT item_cells_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button'));
