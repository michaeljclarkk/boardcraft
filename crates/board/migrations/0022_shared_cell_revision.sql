-- Status writes participate in the owning item's revision, as all scalar fields do.
-- Preserve every existing cell and baseline when upgrading the old independent clock.
UPDATE board_items i SET revision = GREATEST(i.revision, c.revision + 1)
FROM status_cells c WHERE c.board_id = i.board_id AND c.item_id = i.id;

CREATE TABLE item_field_revisions (
    board_id uuid NOT NULL,
    item_id uuid NOT NULL,
    field text COLLATE "C" NOT NULL CHECK (field <> ''),
    revision bigint NOT NULL CHECK (revision > 0),
    PRIMARY KEY (item_id, field),
    FOREIGN KEY (board_id, item_id) REFERENCES board_items(board_id, id) ON DELETE CASCADE
);
INSERT INTO item_field_revisions
    SELECT board_id, id, 'groupId', group_revision FROM board_items;
INSERT INTO item_field_revisions
    SELECT board_id, id, 'name', revision FROM board_items;
INSERT INTO item_field_revisions
    SELECT c.board_id, c.item_id, 'cell:' || c.column_id, i.revision
    FROM status_cells c JOIN board_items i ON (i.board_id,i.id)=(c.board_id,c.item_id);

-- Independent changed fields can share one accepted item revision.
ALTER TABLE item_activity DROP CONSTRAINT item_activity_field_check;
ALTER TABLE item_activity ADD CHECK (field <> '');
-- Distinct labels may have the same display name (including the empty name).
ALTER TABLE item_activity DROP CONSTRAINT item_activity_check;
ALTER TABLE item_activity DROP CONSTRAINT item_activity_pkey;
ALTER TABLE item_activity ADD PRIMARY KEY (board_id, item_id, revision, field);
