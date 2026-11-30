-- Keep converted Text payloads as source notes under the same cell identity.
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_payload_check;
ALTER TABLE item_cells
    ADD CONSTRAINT item_cells_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','connect_boards')),
    ADD CONSTRAINT item_cells_payload_check CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
        (kind IN ('text','long_text','color_picker','hour','world_clock','connect_boards') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL AND link_url IS NULL AND link_text IS NULL) OR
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
ALTER TABLE item_cells DROP CONSTRAINT item_cells_label_ids_check;
ALTER TABLE item_cells ADD CONSTRAINT item_cells_label_ids_check
    CHECK (kind IN ('dropdown','tags') OR label_ids IS NULL);
ALTER TABLE item_cells DROP CONSTRAINT item_cells_board_id_column_id_kind_fkey;
ALTER TABLE item_cells ADD FOREIGN KEY (board_id,column_id,kind)
    REFERENCES board_columns(board_id,id,kind) ON UPDATE CASCADE ON DELETE CASCADE;
CREATE TABLE item_connection_overrides (
    board_id uuid NOT NULL,
    column_id uuid NOT NULL,
    item_id uuid NOT NULL,
    PRIMARY KEY(column_id,item_id),
    FOREIGN KEY(board_id,column_id) REFERENCES board_columns(board_id,id),
    FOREIGN KEY(board_id,item_id) REFERENCES board_items(board_id,id)
);
INSERT INTO item_connection_overrides(board_id,column_id,item_id)
    SELECT DISTINCT board_id,column_id,item_id FROM item_connections;
