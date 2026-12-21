ALTER TABLE boardcraft_installation
    ADD COLUMN IF NOT EXISTS setup_digest bytea,
    ADD COLUMN IF NOT EXISTS setup_expires timestamptz;
