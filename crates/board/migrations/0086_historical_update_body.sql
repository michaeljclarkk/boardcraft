-- Imported updates retain their original source, including legacy HTML bodies.
-- Authored updates continue to use the composer limit.
ALTER TABLE item_updates DROP CONSTRAINT item_updates_body_check;
ALTER TABLE item_updates ADD CONSTRAINT item_updates_body_check CHECK (
    length(body) <= 100000
    OR (source_id IS NOT NULL AND source_id NOT LIKE 'scheduled:%')
);
