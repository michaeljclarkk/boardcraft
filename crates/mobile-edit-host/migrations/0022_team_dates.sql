-- Keep unknown historical dates null. Only future membership inserts have
-- evidence of a join date.
ALTER TABLE team_members ADD COLUMN IF NOT EXISTS joined_at timestamptz;
ALTER TABLE team_members ALTER COLUMN joined_at SET DEFAULT now();
ALTER TABLE teams ADD COLUMN IF NOT EXISTS deleted_at timestamptz;
ALTER TABLE team_requests ADD COLUMN IF NOT EXISTS resolved_at timestamptz;
