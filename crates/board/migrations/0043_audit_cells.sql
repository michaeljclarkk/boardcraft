-- Creation log and Last updated are read-only audit columns synthesized from item rows.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated'));
ALTER TABLE item_cells DROP CONSTRAINT IF EXISTS item_cells_kind_check;
ALTER TABLE item_cells ADD CONSTRAINT item_cells_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated'));
