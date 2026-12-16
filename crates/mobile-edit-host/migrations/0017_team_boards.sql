CREATE TABLE IF NOT EXISTS team_boards (
 team_id uuid NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
 board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
 PRIMARY KEY(team_id,board_id)
);
-- Historical creators remain attributable after a login is deleted.
ALTER TABLE board_policies DROP CONSTRAINT IF EXISTS open_workspace_private_boards_creator_id_fkey;
ALTER TABLE workspaces DROP CONSTRAINT IF EXISTS workspaces_creator_id_fkey;
