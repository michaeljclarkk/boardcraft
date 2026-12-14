-- Retain original imported attachments and admit the same 500 MiB per-file cap
-- as normal file uploads. Preview/decode limits remain independent.
-- Stored imports can include empty source files; upload validation remains separate.
ALTER TABLE column_files DROP CONSTRAINT column_files_size_check;
ALTER TABLE column_files ADD CONSTRAINT column_files_size_check
    CHECK (size BETWEEN 0 AND 524288000);
ALTER TABLE column_files DROP CONSTRAINT column_files_content_check;
ALTER TABLE column_files ADD CONSTRAINT column_files_content_check CHECK (
    (content_purged_at IS NULL AND octet_length(content) BETWEEN 0 AND 524288000)
    OR (content_purged_at IS NOT NULL AND octet_length(content) = 0)
);
