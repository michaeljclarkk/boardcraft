-- Numbers extend the same column and cell identities; existing payloads are untouched.
ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CHECK (kind IN ('text','status','number'));
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_check;
ALTER TABLE item_cells
    ADD COLUMN number_value numeric,
    ADD CHECK (kind IN ('text','status','number')),
    ADD CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL) OR
        (kind='text' AND value IS NULL AND number_value IS NULL) OR
        (kind='number' AND value IS NULL AND text_value IS NULL)
    ),
    ADD CHECK (number_value IS NULL OR (
        abs(number_value) <= 79228162514264337593543950335 AND
        scale(number_value) BETWEEN 0 AND 28 AND
        abs(number_value) * power(10::numeric, scale(number_value)) <= 79228162514264337593543950335
    ));
