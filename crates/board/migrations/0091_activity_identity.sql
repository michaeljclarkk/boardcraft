-- Preserve source event identifiers separately from translated descriptions.
ALTER TABLE imported_item_activity ADD COLUMN source_event text NOT NULL DEFAULT '',
    ADD COLUMN source_actor text, ADD COLUMN target_name text;
ALTER TABLE item_activity ADD COLUMN post_id uuid;
