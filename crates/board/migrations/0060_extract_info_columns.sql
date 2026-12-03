ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','files','connect_boards','progress_tracking','formula','mirror','time_tracking','dependency','extract_info'));

ALTER TABLE board_columns
    ADD COLUMN extraction_source_column_id uuid,
    ADD COLUMN extraction_mode smallint,
    ADD COLUMN extraction_instructions text NOT NULL DEFAULT '',
    ADD CONSTRAINT extraction_settings_check CHECK (
        (extraction_mode IS NULL AND extraction_source_column_id IS NULL AND extraction_instructions='')
        OR (kind='extract_info' AND extraction_mode BETWEEN 0 AND 6 AND extraction_mode IS NOT NULL
            AND extraction_source_column_id IS NOT NULL AND extraction_source_column_id<>id
            AND length(extraction_instructions)<=2000)
    );

ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_payload_check;
ALTER TABLE item_cells
    ADD CONSTRAINT item_cells_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','connect_boards','extract_info')),
    ADD CONSTRAINT item_cells_payload_check CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('text','long_text','color_picker','hour','world_clock','connect_boards','extract_info') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('number','rating') AND value IS NULL AND text_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='date' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='week' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='link' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND (link_url IS NOT NULL OR link_text IS NULL)) OR
        (kind IN ('email','phone') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND (text_value IS NOT NULL OR link_text IS NULL)) OR
        (kind='country' AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND ((text_value IS NOT NULL AND link_text IS NOT NULL) OR (text_value IS NULL AND link_text IS NULL))) OR
        (kind='location' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL AND ((location_address IS NOT NULL AND location_latitude IS NOT NULL AND location_longitude IS NOT NULL) OR (location_address IS NULL AND location_latitude IS NULL AND location_longitude IS NULL))) OR
        (kind='timeline' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='doc' AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL) OR
        (kind='vote' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind='people' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('dropdown','tags') AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL)
    );
