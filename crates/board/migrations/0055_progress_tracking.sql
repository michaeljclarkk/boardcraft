ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','files','connect_boards','progress_tracking'));
ALTER TABLE board_columns
    ADD COLUMN progress_sources uuid[] NOT NULL DEFAULT '{}',
    ADD COLUMN progress_weights smallint[] NOT NULL DEFAULT '{}',
    ADD CHECK (cardinality(progress_sources) = cardinality(progress_weights)),
    ADD CHECK (0 <= ALL(progress_weights) AND 10000 >= ALL(progress_weights)),
    ADD CHECK (kind = 'progress_tracking' OR cardinality(progress_sources) = 0);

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
