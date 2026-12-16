-- Source identity links do not authorize sign-in or board membership.
CREATE TABLE IF NOT EXISTS monday_people (
    source_id text PRIMARY KEY,
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE
);
