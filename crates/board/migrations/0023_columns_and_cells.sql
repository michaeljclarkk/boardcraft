-- Extend the existing records; Status identities, labels, values and revisions stay intact.
ALTER TABLE status_columns RENAME TO board_columns;
ALTER TABLE board_columns
    ADD COLUMN kind text NOT NULL DEFAULT 'status' CHECK (kind IN ('text','status')),
    ADD COLUMN position bigint NOT NULL DEFAULT 0,
    ADD COLUMN width bigint NOT NULL DEFAULT 160 CHECK (width BETWEEN 48 AND 800),
    ADD COLUMN state smallint NOT NULL DEFAULT 0 CHECK (state BETWEEN 0 AND 3);
ALTER TABLE board_columns DROP CONSTRAINT status_columns_pkey;
ALTER TABLE status_labels DROP CONSTRAINT status_labels_column_id_fkey;
ALTER TABLE board_columns DROP CONSTRAINT status_columns_id_key;
ALTER TABLE board_columns ADD PRIMARY KEY (id);
ALTER TABLE status_labels ADD FOREIGN KEY (column_id) REFERENCES board_columns(id) ON DELETE CASCADE;
ALTER TABLE board_columns ADD UNIQUE (board_id,id,kind);

ALTER TABLE status_cells RENAME TO item_cells;
ALTER TABLE item_cells
    ADD COLUMN kind text NOT NULL DEFAULT 'status' CHECK (kind IN ('text','status')),
    ADD COLUMN text_value text,
    ADD CHECK ((kind='status' AND text_value IS NULL) OR (kind='text' AND value IS NULL));
ALTER TABLE item_cells DROP CONSTRAINT status_cells_board_id_column_id_fkey;
ALTER TABLE item_cells ADD FOREIGN KEY (board_id,column_id,kind)
    REFERENCES board_columns(board_id,id,kind) ON DELETE CASCADE;

-- Captions are not identities: distinct columns can have the same title.
ALTER TABLE item_activity ADD COLUMN id uuid NOT NULL DEFAULT gen_random_uuid(),
    ADD COLUMN column_id uuid;
ALTER TABLE item_activity DROP CONSTRAINT item_activity_pkey;
ALTER TABLE item_activity ADD PRIMARY KEY(id);
CREATE INDEX item_activity_item_revision ON item_activity(board_id,item_id,revision DESC,id);

-- Existing single, selected and automatic group writers already maintain group_revision.
-- Keep the shared field stamps in step with every scalar writer, including round trips.
INSERT INTO item_field_revisions(board_id,item_id,field,revision)
    SELECT board_id,id,'groupId',group_revision FROM board_items
    ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision;
CREATE FUNCTION stamp_item_scalar_changes() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.title IS DISTINCT FROM NEW.title THEN
        INSERT INTO item_field_revisions VALUES(NEW.board_id,NEW.id,'name',NEW.revision)
            ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision;
    END IF;
    IF OLD.group_id IS DISTINCT FROM NEW.group_id OR OLD.group_revision IS DISTINCT FROM NEW.group_revision THEN
        INSERT INTO item_field_revisions VALUES(NEW.board_id,NEW.id,'groupId',NEW.group_revision)
            ON CONFLICT(item_id,field) DO UPDATE SET revision=excluded.revision;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER item_scalar_changes AFTER UPDATE OF title,group_id,group_revision ON board_items
    FOR EACH ROW EXECUTE FUNCTION stamp_item_scalar_changes();

CREATE OR REPLACE FUNCTION seed_status_labels() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.kind = 'status' THEN
        INSERT INTO status_labels SELECT NEW.id,key,label,color,position FROM status_choices;
        INSERT INTO status_labels VALUES (NEW.id,'empty','','#c4c4c4',3);
    END IF;
    RETURN NEW;
END $$;
