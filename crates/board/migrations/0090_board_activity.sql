CREATE INDEX item_activity_board_time ON item_activity(board_id,occurred_at DESC,id DESC);
CREATE INDEX imported_activity_board_time ON imported_item_activity(board_id,import_id,occurred_at DESC NULLS LAST,id);
-- Old entries have no recorded title. Never claim a current title was captured at edit time.
ALTER TABLE item_activity ADD COLUMN item_name text, ADD COLUMN old_group_name text, ADD COLUMN new_group_name text, ADD COLUMN before_color text, ADD COLUMN after_color text;
CREATE FUNCTION capture_activity_title() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    SELECT title INTO NEW.item_name FROM board_items WHERE board_id=NEW.board_id AND id=NEW.item_id;
    IF NEW.column_id IS NULL AND NEW.field='GroupId' THEN
        SELECT name,colour INTO NEW.old_group_name,NEW.before_color FROM board_groups WHERE board_id=NEW.board_id AND id=NEW.before_value;
        SELECT name,colour INTO NEW.new_group_name,NEW.after_color FROM board_groups WHERE board_id=NEW.board_id AND id=NEW.after_value;
    ELSIF NEW.column_id IS NOT NULL THEN
        SELECT color INTO NEW.before_color FROM status_labels WHERE column_id=NEW.column_id AND label=NEW.before_value ORDER BY position LIMIT 1;
        SELECT color INTO NEW.after_color FROM status_labels WHERE column_id=NEW.column_id AND label=NEW.after_value ORDER BY position LIMIT 1;
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER snapshot_activity BEFORE INSERT ON item_activity FOR EACH ROW EXECUTE FUNCTION capture_activity_title();

CREATE TABLE pal_activity_receipts (
    activity_id uuid PRIMARY KEY REFERENCES item_activity(id),
    turn_id uuid NOT NULL,
    tool_receipt_id uuid NOT NULL,
    owner_id uuid NOT NULL,
    undone_by uuid UNIQUE REFERENCES item_activity(id)
);
CREATE TABLE board_structure_activity (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    board_id uuid NOT NULL REFERENCES boards(id),
    actor_id uuid NOT NULL,
    actor_name text NOT NULL,
    occurred_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    target_name text NOT NULL,
    description text NOT NULL,
    field text NOT NULL,
    before_value text NOT NULL,
    after_value text NOT NULL
);
CREATE INDEX board_structure_time ON board_structure_activity(board_id,occurred_at DESC,id);
CREATE TRIGGER immutable_board_activity BEFORE UPDATE OR DELETE ON board_structure_activity
    FOR EACH ROW EXECUTE FUNCTION reject_item_activity_mutation();
CREATE INDEX pal_activity_tool ON pal_activity_receipts(tool_receipt_id);
CREATE VIEW board_activity_log AS
 SELECT a.board_id,a.item_id,'local:'||a.id::text AS event_id,a.actor_name,a.occurred_at,
        CASE WHEN a.field IN ('Created post','Changed post','Removed post','Created item') AND a.column_id IS NULL THEN a.field
             WHEN a.column_id IS NULL AND a.field='name' THEN 'Changed Name'
             WHEN a.column_id IS NULL AND a.field='GroupId' THEN 'Changed Group'
             ELSE 'Changed '||a.field END AS description,
        CASE WHEN a.column_id IS NULL AND a.field='name' THEN 'Name'
             WHEN a.column_id IS NULL AND a.field='GroupId' THEN 'Group' ELSE a.field END AS column_name,
        coalesce(a.old_group_name,a.before_value) AS before_value,coalesce(a.new_group_name,a.after_value) AS after_value,a.revision,a.item_name,a.before_color,a.after_color,a.id AS activity_id
 FROM item_activity a
 UNION ALL
 SELECT b.board_id,NULL::uuid,'structure:'||b.id::text,b.actor_name,b.occurred_at,b.description,b.field,
        b.before_value,b.after_value,0::bigint,b.target_name,NULL::text,NULL::text,NULL::uuid
 FROM board_structure_activity b
 UNION ALL
 SELECT s.board_id,s.item_id,'source:'||s.id,s.actor_name,s.occurred_at,s.description,s.column_name,
        s.previous_value,s.current_value,0::bigint,NULL::text,NULL::text,NULL::text,NULL::uuid
 FROM imported_item_activity s
 WHERE s.import_id=(SELECT b.id FROM board_item_imports b WHERE b.board_id=s.board_id AND b.state=5 AND b.format=1 ORDER BY b.updated_at DESC,b.id DESC LIMIT 1);
