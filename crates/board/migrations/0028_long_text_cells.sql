-- Long text has its own column kind and shares the existing text payload.
-- Existing definitions, values, row revisions and captured history are untouched.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CHECK (kind IN ('text','long_text','status','number','checkbox','date'));
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_check;
ALTER TABLE item_cells
    ADD CHECK (kind IN ('text','long_text','status','number','checkbox','date')),
    ADD CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind IN ('text','long_text') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='number' AND value IS NULL AND text_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='date' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL)
    );
