ALTER TABLE workspaces ADD COLUMN IF NOT EXISTS access_revision integer NOT NULL DEFAULT 0;
CREATE TABLE IF NOT EXISTS personal_api_keys (
    account_id uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    id uuid NOT NULL UNIQUE,
    revision integer NOT NULL,
    verifier bytea UNIQUE,
    ciphertext bytea,
    prefix text,
    created_at timestamptz,
    last_used_at timestamptz
);
CREATE TABLE IF NOT EXISTS api_identities (
    kind text NOT NULL,
    resource_id uuid NOT NULL,
    api_id bigint GENERATED ALWAYS AS IDENTITY (START WITH 100000000000) UNIQUE,
    PRIMARY KEY(kind,resource_id)
);
