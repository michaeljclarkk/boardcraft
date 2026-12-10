-- Imported item provenance. The source identity is separate from the generated
-- local id, so recovery can display and search the original board item id.
ALTER TABLE board_items ADD COLUMN source_id text;
CREATE INDEX board_items_source_id
    ON board_items (board_id, source_id)
    WHERE source_id IS NOT NULL;
