-- Timeline keeps an optional start/end civil date pair; both or neither.
ALTER TABLE item_cells
    ADD COLUMN timeline_start date,
    ADD COLUMN timeline_end date;
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline'));
ALTER TABLE item_cells DROP CONSTRAINT IF EXISTS item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT IF EXISTS item_cells_check;
ALTER TABLE item_cells DROP CONSTRAINT IF EXISTS item_cells_check1;
ALTER TABLE item_cells
    ADD CONSTRAINT item_cells_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline')),
    ADD CONSTRAINT item_cells_payload_check CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('text','long_text','color_picker','hour') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('number','rating') AND value IS NULL AND text_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='date' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='week' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='link' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND (link_url IS NOT NULL OR link_text IS NULL)) OR
        (kind IN ('email','phone') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND (text_value IS NOT NULL OR link_text IS NULL)) OR
        (kind='country' AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND ((text_value IS NOT NULL AND link_text IS NOT NULL) OR (text_value IS NULL AND link_text IS NULL))) OR
        (kind='location' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL AND ((location_address IS NOT NULL AND location_latitude IS NOT NULL AND location_longitude IS NOT NULL) OR (location_address IS NULL AND location_latitude IS NULL AND location_longitude IS NULL))) OR
        (kind='timeline' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL)
    ),
    ADD CONSTRAINT item_cells_location_check CHECK (
        (kind='location') OR
        (location_address IS NULL AND location_latitude IS NULL AND location_longitude IS NULL)
    ),
    ADD CONSTRAINT item_cells_timeline_check CHECK (
        (kind='timeline' AND ((timeline_start IS NOT NULL AND timeline_end IS NOT NULL AND timeline_end >= timeline_start) OR (timeline_start IS NULL AND timeline_end IS NULL)))
        OR
        (kind<>'timeline' AND timeline_start IS NULL AND timeline_end IS NULL)
    );
