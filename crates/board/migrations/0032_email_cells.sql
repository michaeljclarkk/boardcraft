-- Email retains its address and nullable display label as separate properties.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email'));
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_check;
ALTER TABLE item_cells
    ADD CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email')),
    ADD CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('text','long_text','color_picker') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('number','rating') AND value IS NULL AND text_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='date' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='link' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND (link_url IS NOT NULL OR link_text IS NULL)) OR
        (kind='email' AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND (text_value IS NOT NULL OR link_text IS NULL))
    );
