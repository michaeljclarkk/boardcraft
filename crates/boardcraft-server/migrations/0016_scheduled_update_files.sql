-- One optional durable attachment per scheduled update. Bytes stay on the
-- pending/failed intent until publication moves them into column_files.
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS file_id uuid;
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS file_name text;
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS file_content bytea;
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS file_size bigint;
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS file_content_type text;
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS file_sha256 bytea;
ALTER TABLE scheduled_updates ADD COLUMN IF NOT EXISTS inline_width integer NOT NULL DEFAULT 480;
