-- Color picker retains its exact six-digit text and its own typed identity.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker'));
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_check;
ALTER TABLE item_cells
    ADD CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker')),
    ADD CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind IN ('text','long_text','color_picker') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind IN ('number','rating') AND value IS NULL AND text_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='date' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL)
    ),
    ADD CHECK (kind<>'color_picker' OR text_value IS NULL OR (
        octet_length(text_value)=7 AND text_value COLLATE "C" ~ '^#[0-9A-Fa-f]{6}$'
    ));
