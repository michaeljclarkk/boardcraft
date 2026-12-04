-- Spreadsheet imports become durable work. Ready to queued to running to
-- completed/failed; a lease lets a stopped process be reclaimed. Existing
-- completed rows move from state 3 to the new completed value 5.
ALTER TABLE board_item_imports DROP CONSTRAINT board_item_imports_state_check;
ALTER TABLE board_item_imports DROP CONSTRAINT board_item_imports_check;
UPDATE board_item_imports SET state=5 WHERE state=3;
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_state_check
    CHECK (state BETWEEN 0 AND 6);
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_receipt_check
    CHECK ((state = 5) = (receipt IS NOT NULL));
ALTER TABLE board_item_imports ADD COLUMN lease_id uuid;
ALTER TABLE board_item_imports ADD COLUMN lease_until timestamptz;
ALTER TABLE board_item_imports ADD COLUMN progress_stage text NOT NULL DEFAULT '';
ALTER TABLE board_item_imports ADD COLUMN processed_rows integer NOT NULL DEFAULT 0
    CHECK (processed_rows >= 0);
ALTER TABLE board_item_imports ADD CONSTRAINT board_item_imports_lease_check CHECK (
    (state = 4) = (lease_id IS NOT NULL AND lease_until IS NOT NULL)
);
CREATE INDEX board_item_imports_due
    ON board_item_imports (state, lease_until, updated_at, id);
