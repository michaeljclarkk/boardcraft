-- Authoring source and attachment metadata remain on the existing accepted update.
ALTER TABLE item_updates ADD COLUMN body_format text NOT NULL DEFAULT 'markdown'
    CHECK (body_format IN ('markdown','html','editor'));
ALTER TABLE item_updates ADD COLUMN mention_ids uuid[] NOT NULL DEFAULT '{}';
ALTER TABLE item_updates DROP CONSTRAINT IF EXISTS item_updates_body_check;
ALTER TABLE item_updates ADD CONSTRAINT item_updates_body_check CHECK (length(body) <= 100000);
CREATE INDEX column_files_post ON column_files(post_id,created_at,id)
    WHERE post_id IS NOT NULL AND NOT deleted;
