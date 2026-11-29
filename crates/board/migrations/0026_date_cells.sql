-- Date-only values have no timezone. Timed values are Brisbane civil fields;
-- reject ambiguous/nonexistent clocks and UTC conversions outside years 1..9999.
CREATE FUNCTION boardcraft_date_time_error(day date, clock time without time zone)
RETURNS text LANGUAGE sql STABLE AS $$
    WITH local AS (SELECT day + clock AS value),
    offsets AS (
        SELECT DISTINCT
            (probe AT TIME ZONE 'Australia/Brisbane') - (probe AT TIME ZONE 'UTC') AS value
        FROM local, LATERAL generate_series(
            (local.value AT TIME ZONE 'UTC') - interval '2 days',
            (local.value AT TIME ZONE 'UTC') + interval '2 days', interval '6 hours'
        ) probe
    ),
    candidates AS (
        SELECT DISTINCT (local.value - offsets.value) AT TIME ZONE 'UTC' AS value
        FROM local, offsets
        WHERE ((local.value - offsets.value) AT TIME ZONE 'UTC') AT TIME ZONE 'Australia/Brisbane' = local.value
    )
    SELECT CASE
        WHEN clock IS NULL THEN NULL
        WHEN (SELECT count(*) FROM candidates) <> 1 THEN 'clock'
        WHEN (SELECT (value AT TIME ZONE 'UTC')::date FROM candidates)
            NOT BETWEEN DATE '0001-01-01' AND DATE '9999-12-31' THEN 'range'
    END
$$;

ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CHECK (kind IN ('text','status','number','checkbox','date'));
ALTER TABLE item_cells DROP CONSTRAINT item_cells_kind_check;
ALTER TABLE item_cells DROP CONSTRAINT item_cells_check;
ALTER TABLE item_cells
    ADD COLUMN date_value date,
    ADD COLUMN time_value time without time zone,
    ADD CHECK (kind IN ('text','status','number','checkbox','date')),
    ADD CHECK (
        (kind='status' AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='text' AND value IS NULL AND number_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='number' AND value IS NULL AND text_value IS NULL AND checked_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='checkbox' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND date_value IS NULL AND time_value IS NULL) OR
        (kind='date' AND value IS NULL AND text_value IS NULL AND number_value IS NULL AND checked_value IS NULL)
    ),
    ADD CHECK (date_value IS NULL OR date_value BETWEEN DATE '0001-01-01' AND DATE '9999-12-31'),
    ADD CHECK (time_value IS NULL OR (
        date_value IS NOT NULL AND time_value < TIME '24:00:00' AND
        extract(second FROM time_value) = trunc(extract(second FROM time_value)) AND
        boardcraft_date_time_error(date_value,time_value) IS NULL
    ));
