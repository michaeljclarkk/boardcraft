-- Week stores its Monday date key in date_value; no time or other payload.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week'));
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_check;
ALTER TABLE item_cells
    ADD CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week')),
    ADD CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('text','long_text','color_picker','hour') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('number','rating') AND value IS NULL AND text_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='date' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='week' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='link' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND (link_url IS NOT NULL OR link_text IS NULL)) OR
        (kind IN ('email','phone') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND (text_value IS NOT NULL OR link_text IS NULL)) OR
        (kind='country' AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND ((text_value IS NOT NULL AND link_text IS NOT NULL) OR (text_value IS NULL AND link_text IS NULL)))
    );
