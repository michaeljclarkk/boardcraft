-- One durable import record serves spreadsheets and Monday captures. Captures
-- add the reference's queue/pause states, archive identity and Monday import
-- set linkage. Existing failed rows move from 6 to the new Failed value 7.
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_check1;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_state_check;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_check;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_receipt_check;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_lease_check;
ALTER TABLE board_item_imports DROP CONSTRAINT IF EXISTS board_item_imports_content_check;

UPDATE board_item_imports SET state=7 WHERE state=6;

ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_state_check
    CHECK (state BETWEEN 0 AND 11);
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_receipt_check
    CHECK ((state = 5) = (receipt IS NOT NULL));

ALTER TABLE board_item_imports ALTER COLUMN board_id DROP NOT NULL;
ALTER TABLE board_item_imports ADD COLUMN format smallint NOT NULL DEFAULT 0
    CHECK (format BETWEEN 0 AND 1);
ALTER TABLE board_item_imports ADD COLUMN board_name text NOT NULL DEFAULT '';
ALTER TABLE board_item_imports ADD COLUMN workspace_id uuid;
ALTER TABLE board_item_imports ADD COLUMN source_board_url text;
ALTER TABLE board_item_imports ADD COLUMN source_board_id text;
ALTER TABLE board_item_imports ADD COLUMN sync_board_id uuid;
ALTER TABLE board_item_imports ADD COLUMN recovery_source_id uuid;
ALTER TABLE board_item_imports ADD COLUMN monday_import_set_id uuid;
ALTER TABLE board_item_imports ADD COLUMN monday_import_set_resolved boolean NOT NULL DEFAULT false;
ALTER TABLE board_item_imports ADD COLUMN monday_import_set_error text;
ALTER TABLE board_item_imports ADD COLUMN source_archive_path text;
ALTER TABLE board_item_imports ADD COLUMN content_hash text;
ALTER TABLE board_item_imports ADD COLUMN capture_directory text;
ALTER TABLE board_item_imports ADD COLUMN capture_items integer NOT NULL DEFAULT 0 CHECK (capture_items >= 0);
ALTER TABLE board_item_imports ADD COLUMN capture_posts integer NOT NULL DEFAULT 0 CHECK (capture_posts >= 0);
ALTER TABLE board_item_imports ADD COLUMN capture_files integer NOT NULL DEFAULT 0 CHECK (capture_files >= 0);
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
    (state IN (4, 9, 10)) = (lease_id IS NOT NULL AND lease_until IS NOT NULL)
);
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_uploaded_check
    CHECK (format = 1 OR (state = 0) = (configuration IS NULL));

CREATE INDEX board_item_imports_capture_due
    ON board_item_imports (state, lease_until, updated_at, id)
    WHERE format = 1;
CREATE INDEX board_item_imports_set_resolution
    ON board_item_imports (monday_import_set_id, updated_at)
    WHERE monday_import_set_id IS NOT NULL AND NOT monday_import_set_resolved;
