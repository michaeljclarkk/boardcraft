-- Keep board-level creation and last activity dates absent where no source
-- has been recorded. Item history does not provide either date.
ALTER TABLE board_policies
    ADD COLUMN IF NOT EXISTS created_at timestamptz,
    ADD COLUMN IF NOT EXISTS modified_at timestamptz,
    ADD COLUMN IF NOT EXISTS folder text,
    ADD COLUMN IF NOT EXISTS is_template boolean NOT NULL DEFAULT false;
