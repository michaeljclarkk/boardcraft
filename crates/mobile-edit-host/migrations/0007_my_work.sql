ALTER TABLE personal_profiles
    ADD COLUMN IF NOT EXISTS my_work_board_ids uuid[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS my_work_person_ids text[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS my_work_hide_done boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS time_zone text NOT NULL DEFAULT 'Australia/Brisbane',
    ADD COLUMN IF NOT EXISTS week_start text NOT NULL DEFAULT 'monday'
        CHECK (week_start IN ('monday', 'sunday'));

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_attribute
                   WHERE attrelid='status_labels'::regclass AND attname='is_done' AND NOT attisdropped) THEN
        ALTER TABLE status_labels ADD COLUMN is_done boolean NOT NULL DEFAULT false;
        UPDATE status_labels SET is_done=true WHERE key='done';
    END IF;
END $$;

CREATE OR REPLACE FUNCTION seed_status_labels() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.kind = 'status' THEN
        INSERT INTO status_labels(column_id,key,label,color,position,is_done)
            SELECT NEW.id,key,label,color,position,key='done' FROM status_choices;
        INSERT INTO status_labels(column_id,key,label,color,position)
            VALUES (NEW.id,'empty','','#c4c4c4',3);
    END IF;
    RETURN NEW;
END $$;

ALTER TABLE board_columns
    ADD COLUMN IF NOT EXISTS my_work_field text CHECK (
        my_work_field IS NULL OR (kind='date' AND my_work_field='due')
            OR (kind='status' AND my_work_field='status')
    ),
    ADD COLUMN IF NOT EXISTS my_work_assignment boolean NOT NULL DEFAULT true;

ALTER TABLE board_items
    ADD COLUMN IF NOT EXISTS my_work_create boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS parent_item_id uuid;

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint
                   WHERE conrelid='board_items'::regclass AND conname='board_items_parent') THEN
        ALTER TABLE board_items ADD CONSTRAINT board_items_parent
            FOREIGN KEY (board_id,parent_item_id) REFERENCES board_items(board_id,id);
    END IF;
END $$;
