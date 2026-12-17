CREATE TABLE IF NOT EXISTS account_import_progress (
    owner_id uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    stage text NOT NULL,
    cancelled boolean NOT NULL DEFAULT false
);

ALTER TABLE account_import_progress ADD COLUMN IF NOT EXISTS paused boolean NOT NULL DEFAULT false;

CREATE TABLE IF NOT EXISTS account_import_posts (
    update_id uuid PRIMARY KEY REFERENCES item_updates(id) ON DELETE CASCADE,
    author_name text NOT NULL,
    original_likes bigint NOT NULL CHECK (original_likes >= 0)
);

CREATE TABLE IF NOT EXISTS account_import_roster (
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    source_row integer NOT NULL,
    account_id uuid,
    profile jsonb NOT NULL,
    PRIMARY KEY(workspace_id,source_row)
);

-- Decommission obsolete board transfer schedules on existing installations.
-- Leave completed receipts and original archives intact.
DELETE FROM job_recurring WHERE name IN ('capture-monday-boards','connect-selected-monday-boards');
UPDATE job_queue SET state='cancelled', lease_owner=NULL, lease_until=NULL, completed_at=now()
WHERE name IN ('capture-monday-boards','connect-selected-monday-boards') AND state IN ('queued','running');
UPDATE board_item_imports SET state=6, lease_id=NULL, lease_until=NULL, progress_stage='Cancelled'
WHERE format=1 AND state IN (0,1,2,3,4,8,9,10,11);
