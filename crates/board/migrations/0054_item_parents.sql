ALTER TABLE board_items ADD COLUMN IF NOT EXISTS parent_item_id uuid;

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint
                   WHERE conrelid='board_items'::regclass AND conname='board_items_parent') THEN
        ALTER TABLE board_items ADD CONSTRAINT board_items_parent
            FOREIGN KEY (board_id,parent_item_id) REFERENCES board_items(board_id,id);
    END IF;
END $$;
