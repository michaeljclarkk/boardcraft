-- Rich scheduled updates and their management metadata. Existing rows keep
-- their plain body as source and publish through the legacy markdown path.
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS html text NOT NULL DEFAULT '';
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS body_source text NOT NULL DEFAULT '';
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS body_format text NOT NULL DEFAULT 'markdown';
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS published_at timestamptz;
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS mention_ids text[] NOT NULL DEFAULT '{}';
UPDATE scheduled_updates
SET body_source = body
WHERE body_source = '' AND state IN ('pending', 'failed');
CREATE INDEX IF NOT EXISTS scheduled_updates_item_order
    ON scheduled_updates (item_id, state, scheduled_at, id);
