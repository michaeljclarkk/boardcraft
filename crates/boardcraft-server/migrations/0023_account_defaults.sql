CREATE TABLE IF NOT EXISTS account_defaults (
    singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
    display_name text NOT NULL DEFAULT 'Boardcraft',
    name_revision integer NOT NULL DEFAULT 1,
    revision integer NOT NULL DEFAULT 1,
    my_work boolean NOT NULL DEFAULT false,
    mentions boolean NOT NULL DEFAULT true,
    assignments boolean NOT NULL DEFAULT true,
    replies boolean NOT NULL DEFAULT true,
    reactions boolean NOT NULL DEFAULT true,
    automations boolean NOT NULL DEFAULT true,
    push_enabled boolean NOT NULL DEFAULT true
);
INSERT INTO account_defaults(singleton) VALUES(true) ON CONFLICT DO NOTHING;
CREATE TABLE IF NOT EXISTS board_owners (
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    PRIMARY KEY(board_id,account_id)
);
