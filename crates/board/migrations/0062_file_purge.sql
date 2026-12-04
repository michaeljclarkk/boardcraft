-- A deleted file keeps its metadata but loses its bytes when the durable purge
-- job runs. The original checks required a non-empty body and an exact size,
-- which made emptying the body impossible; the purge preserves `size` as the
-- accepted upload size and raises `content_purged_at` as the completion receipt.
ALTER TABLE column_files ADD COLUMN content_purged_at timestamptz;
ALTER TABLE column_files DROP CONSTRAINT IF EXISTS column_files_check;
ALTER TABLE column_files DROP CONSTRAINT IF EXISTS column_files_content_check;
ALTER TABLE column_files ADD CONSTRAINT column_files_content_check CHECK (
    (content_purged_at IS NULL AND octet_length(content) BETWEEN 1 AND 10485760)
    OR (content_purged_at IS NOT NULL AND octet_length(content) = 0)
);
ALTER TABLE column_files ADD CONSTRAINT column_files_check CHECK (
    (content_purged_at IS NULL AND size = octet_length(content))
    OR (content_purged_at IS NOT NULL AND octet_length(content) = 0)
);
