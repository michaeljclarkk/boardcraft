-- Record origin before any component creates tables. A pending fresh installation
-- can be retried after interruption, even if every schema migration committed.
CREATE TABLE IF NOT EXISTS boardcraft_installation (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    provisioned boolean NOT NULL
);
INSERT INTO boardcraft_installation(provisioned)
SELECT to_regclass('accounts') IS NOT NULL
    OR to_regclass('boards') IS NOT NULL
    OR to_regclass('boardcraft_migrations') IS NOT NULL
    OR to_regclass('rustday_migrations') IS NOT NULL
    OR to_regclass('workspaces') IS NOT NULL
ON CONFLICT DO NOTHING;
