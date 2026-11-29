-- Checkbox values share existing column/cell identities and the item revision.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CHECK (kind IN ('text','status','number','checkbox'));
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_check;
ALTER TABLE item_cells
    ADD COLUMN checked_value boolean,
    ADD CHECK (kind IN ('text','status','number','checkbox')),
    ADD CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL) OR
        (kind='text' AND value IS NULL AND number_value IS NULL AND checked_value IS NULL) OR
        (kind='number' AND value IS NULL AND text_value IS NULL AND checked_value IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL)
    );
