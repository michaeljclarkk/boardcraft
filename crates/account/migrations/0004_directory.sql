ALTER TABLE accounts ADD COLUMN IF NOT EXISTS revision integer NOT NULL DEFAULT 1;
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS reset_requested boolean NOT NULL DEFAULT false;
DO $$ BEGIN
 IF NOT EXISTS (SELECT FROM pg_constraint WHERE conrelid='accounts'::regclass AND conname='accounts_directory_role') THEN
    ALTER TABLE accounts DROP CONSTRAINT accounts_supported_role,
        ADD CONSTRAINT accounts_directory_role CHECK (role IN ('owner','member','viewer','guest'));
    DROP INDEX accounts_email_key;
    CREATE UNIQUE INDEX accounts_email_key ON accounts (lower(email)) WHERE email <> '';
 END IF;
END $$;
ALTER TABLE teams ADD COLUMN IF NOT EXISTS revision integer NOT NULL DEFAULT 1;
ALTER TABLE teams ADD COLUMN IF NOT EXISTS avatar text;
ALTER TABLE teams ADD COLUMN IF NOT EXISTS deleted boolean NOT NULL DEFAULT false;
ALTER TABLE teams ADD COLUMN IF NOT EXISTS created_by uuid;
ALTER TABLE teams ADD COLUMN IF NOT EXISTS fingerprint bytea;
DROP INDEX IF EXISTS teams_name_key;
ALTER TABLE team_members ADD COLUMN IF NOT EXISTS is_owner boolean NOT NULL DEFAULT false;
CREATE TABLE IF NOT EXISTS team_requests (
 id uuid PRIMARY KEY, team_id uuid NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
 account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 state text NOT NULL CHECK (state IN ('pending','approved','rejected','cancelled')),
 resolved_by uuid, created timestamptz NOT NULL DEFAULT now(), cancelled_by_deletion boolean NOT NULL DEFAULT false
);
CREATE UNIQUE INDEX IF NOT EXISTS pending_request ON team_requests(team_id,account_id) WHERE state='pending';
