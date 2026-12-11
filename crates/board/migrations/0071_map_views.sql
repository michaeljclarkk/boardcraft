ALTER TABLE saved_views
    ADD COLUMN kind text NOT NULL DEFAULT 'table' CHECK (kind IN ('table', 'map')),
    ADD COLUMN location_column_id uuid,
    ADD COLUMN revision bigint NOT NULL DEFAULT 1 CHECK (revision > 0);

-- Map views have stable identities and may repeat their display names.
DROP INDEX saved_views_personal_name_key;
DROP INDEX saved_views_shared_name_key;
CREATE UNIQUE INDEX saved_views_personal_name_key
    ON saved_views(board_id, created_by, lower(name)) WHERE NOT shared AND kind='table';
CREATE UNIQUE INDEX saved_views_shared_name_key
    ON saved_views(board_id, lower(name)) WHERE shared AND kind='table';
