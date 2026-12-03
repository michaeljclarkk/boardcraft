ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','files','connect_boards','progress_tracking','formula'));
ALTER TABLE board_columns
    ADD COLUMN formula_expression text,
    ADD COLUMN formula_scope smallint NOT NULL DEFAULT 0 CHECK (formula_scope BETWEEN 0 AND 2),
    ADD CHECK ((kind = 'formula' AND formula_expression IS NOT NULL AND length(formula_expression) BETWEEN 1 AND 2000)
        OR (kind <> 'formula' AND formula_expression IS NULL AND formula_scope = 0));
