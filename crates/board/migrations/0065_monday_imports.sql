-- Spreadsheet drafts and completed account archive receipts.
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_check1;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_state_check;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_check;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_receipt_check;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_lease_check;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_content_check;

UPDATE board_item_imports SET state=7 WHERE state=6;

ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_state_check
    CHECK (state BETWEEN 0 AND 7);
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_receipt_check
    CHECK ((state = 5) = (receipt IS NOT NULL));

ALTER TABLE board_item_imports ALTER COLUMN board_id DROP NOT NULL;
ALTER TABLE board_item_imports ADD COLUMN format smallint NOT NULL DEFAULT 0
    CHECK (format BETWEEN 0 AND 1);
ALTER TABLE board_item_imports ADD COLUMN board_name text NOT NULL DEFAULT '';
ALTER TABLE board_item_imports ADD COLUMN workspace_id uuid;
ALTER TABLE board_item_imports ADD COLUMN source_board_url text;
ALTER TABLE board_item_imports ADD COLUMN source_board_id text;
ALTER TABLE board_item_imports ADD COLUMN source_archive_path text;
ALTER TABLE board_item_imports ADD COLUMN content_hash text;
ALTER TABLE board_item_imports ADD COLUMN total_rows integer NOT NULL DEFAULT 0 CHECK (total_rows >= 0);
ALTER TABLE board_item_imports ADD COLUMN total_posts integer NOT NULL DEFAULT 0 CHECK (total_posts >= 0);
ALTER TABLE board_item_imports ADD COLUMN total_files integer NOT NULL DEFAULT 0 CHECK (total_files >= 0);
ALTER TABLE board_item_imports ADD COLUMN processed_posts integer NOT NULL DEFAULT 0 CHECK (processed_posts >= 0);
ALTER TABLE board_item_imports ADD COLUMN processed_files integer NOT NULL DEFAULT 0 CHECK (processed_files >= 0);
ALTER TABLE board_item_imports ADD COLUMN ignored_rows integer NOT NULL DEFAULT 0 CHECK (ignored_rows >= 0);
ALTER TABLE board_item_imports ADD COLUMN error_count integer NOT NULL DEFAULT 0 CHECK (error_count >= 0);
ALTER TABLE board_item_imports ADD COLUMN warnings jsonb NOT NULL DEFAULT '[]';
ALTER TABLE board_item_imports ADD COLUMN created_at timestamptz NOT NULL DEFAULT clock_timestamp();

ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_content_check
    CHECK (octet_length(content) <= 52428800
           AND (format = 1 OR octet_length(content) BETWEEN 1 AND 52428800));
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_board_check
    CHECK (format = 1 OR board_id IS NOT NULL);
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_lease_check CHECK (
    (state = 4) = (lease_id IS NOT NULL AND lease_until IS NOT NULL)
);
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_uploaded_check
    CHECK (format = 1 OR (state = 0) = (configuration IS NULL));
