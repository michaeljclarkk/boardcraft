-- 0019 copied historical timestamps into created_at. Both fields have
-- defaulted to transaction time since then. Keep any divergent external data.
DROP INDEX IF EXISTS automation_runs_recent;
DO $$
BEGIN
    IF NOT EXISTS (SELECT FROM automation_runs WHERE ran_at IS DISTINCT FROM created_at) THEN
        ALTER TABLE automation_runs DROP COLUMN ran_at;
    END IF;
END $$;
CREATE INDEX automation_runs_rule_recent ON automation_runs (automation_id, created_at DESC, id DESC);
