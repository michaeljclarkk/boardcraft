ALTER TABLE item_updates ALTER COLUMN mention_ids DROP DEFAULT;
ALTER TABLE item_updates ALTER COLUMN mention_ids TYPE text[] USING mention_ids::text[];
ALTER TABLE item_updates ALTER COLUMN mention_ids SET DEFAULT '{}';
ALTER TABLE item_updates ADD COLUMN rendered_html text;
