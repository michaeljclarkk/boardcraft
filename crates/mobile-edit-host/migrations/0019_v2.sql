-- Opaque continuation handles carry the original, bounded item selection.
CREATE TABLE IF NOT EXISTS api_item_cursors (
  id uuid PRIMARY KEY,
  board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
  group_id text,
  names text[] NOT NULL,
  last_created timestamptz NOT NULL,
  last_id uuid NOT NULL,
  expires_at timestamptz NOT NULL
);
CREATE INDEX IF NOT EXISTS api_cursor_expiration ON api_item_cursors(expires_at);

-- Imported Monday numbers are usable only when one resource owns the number.
-- Generated identities start at 100000000000 and never overlap this range.
CREATE INDEX IF NOT EXISTS board_items_numeric_source
    ON board_items(source_id) WHERE source_id IS NOT NULL;
CREATE OR REPLACE VIEW api_source_aliases AS
SELECT DISTINCT 'board'::text AS kind, m.board_id AS resource_id,
    CASE WHEN m.source_board_id ~ '^[1-9][0-9]{0,10}$' THEN m.source_board_id::bigint END AS api_id
FROM board_item_imports m
WHERE m.format=1 AND m.state=5 AND m.board_id IS NOT NULL
  AND m.source_board_id ~ '^[1-9][0-9]{0,10}$'
  AND NOT EXISTS (
      SELECT 1 FROM board_item_imports n WHERE n.format=1 AND n.state=5
      AND ((n.source_board_id=m.source_board_id AND n.board_id<>m.board_id)
        OR (n.board_id=m.board_id AND n.source_board_id<>m.source_board_id)))
UNION ALL
SELECT 'item'::text, i.id,
    CASE WHEN i.source_id ~ '^[1-9][0-9]{0,10}$' THEN i.source_id::bigint END
FROM board_items i
WHERE i.source_id ~ '^[1-9][0-9]{0,10}$'
  AND EXISTS (SELECT 1 FROM board_item_imports m WHERE m.board_id=i.board_id AND m.format=1 AND m.state=5)
  AND NOT EXISTS (SELECT 1 FROM board_items other WHERE other.source_id=i.source_id AND other.id<>i.id);
