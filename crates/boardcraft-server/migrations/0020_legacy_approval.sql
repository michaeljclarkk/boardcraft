-- Only the original imported board receives this protected field. A renamed
-- or soft-deleted definition still counts, regardless of its caption.
INSERT INTO board_columns(board_id, id, title, kind, legacy_field, position, width)
SELECT b.id, 'ef2c06af-b97e-4415-95a7-66df3ab6138f', 'Approved', 'checkbox', 'approved', 4, 58
FROM boards b
WHERE b.id = '22222222-2222-4222-8222-222222222222'
  AND NOT EXISTS (
    SELECT 1 FROM board_columns c WHERE c.board_id = b.id AND c.legacy_field = 'approved'
  )
ON CONFLICT DO NOTHING;
