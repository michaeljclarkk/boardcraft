ALTER TABLE workspaces
    ADD COLUMN IF NOT EXISTS archived boolean NOT NULL DEFAULT false
    CHECK (NOT archived OR NOT active);
