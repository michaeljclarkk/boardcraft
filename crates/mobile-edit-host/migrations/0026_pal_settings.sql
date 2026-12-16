CREATE TABLE IF NOT EXISTS personal_pal_settings (
    account_id uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    name text NOT NULL,
    personality text NOT NULL,
    provider text NOT NULL,
    model text NOT NULL,
    reasoning text,
    tools text[] NOT NULL,
    revision integer NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS personal_pal_providers (
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    provider text NOT NULL,
    model text NOT NULL,
    ciphertext bytea,
    revision integer NOT NULL DEFAULT 1,
    updated_at timestamptz NOT NULL DEFAULT now(),
    models jsonb,
    models_checked_at timestamptz,
    models_error text,
    PRIMARY KEY (account_id, provider)
);
