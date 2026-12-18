ALTER TABLE account_import_runs ADD COLUMN IF NOT EXISTS archive_digest text;

-- Older account imports have one receipt per board, all sharing one archive.
INSERT INTO account_import_runs(id, owner_id, file_name, subdomain, state, message, created_at, archive_digest)
SELECT DISTINCT ON (i.workspace_id) i.workspace_id, i.owner_id, i.file_name,
    split_part(split_part(i.source_board_url, '://', 2), '.', 1),
    'Completed', i.progress_stage, i.updated_at, i.content_hash
FROM board_item_imports i JOIN accounts a ON a.id=i.owner_id
WHERE i.format=1 AND i.state=5 AND i.configuration ? 'accountExport'
    AND i.workspace_id IS NOT NULL AND i.content_hash ~ '^[A-F0-9]{64}$'
    AND NOT EXISTS (SELECT 1 FROM account_import_runs r
        WHERE r.owner_id=i.owner_id AND r.archive_digest=i.content_hash)
ORDER BY i.workspace_id, i.updated_at DESC
ON CONFLICT DO NOTHING;
