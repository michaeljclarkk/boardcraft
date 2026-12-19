-- Board organization state is separate from workspace visibility. `active` remains
-- the visibility flag the existing access predicates use; `state` records which
-- inactive lifecycle the board is in so recovery can distinguish archive from delete.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_attribute
        WHERE attrelid='board_policies'::regclass AND attname='state' AND NOT attisdropped
    ) THEN
        ALTER TABLE board_policies
            ADD COLUMN state text NOT NULL DEFAULT 'active'
            CHECK (state IN ('active','archived','deleted','staging'));
        UPDATE board_policies
        SET state = CASE WHEN active THEN 'active' ELSE 'archived' END;
    END IF;
END $$;
