-- Keep source identifiers separate from the native UUIDs and stable label keys.
ALTER TABLE board_columns ADD COLUMN monday_source_key text;
ALTER TABLE status_labels ADD COLUMN monday_source_index text;
ALTER TABLE board_groups ADD COLUMN monday_source_key text;
