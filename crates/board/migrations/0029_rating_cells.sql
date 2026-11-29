-- Rating shares the exact numeric payload, with its own column/cell identity.
-- Existing definitions, values, revisions and captured activity are untouched.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date'));
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_check;
ALTER TABLE item_cells
    ADD CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date')),
    ADD CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind IN ('text','long_text') AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind IN ('number','rating') AND value IS NULL AND text_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='date' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL)
    ),
    ADD CHECK (kind<>'rating' OR number_value IS NULL OR (
        number_value BETWEEN 1 AND 5 AND trunc(number_value)=number_value
    ));
