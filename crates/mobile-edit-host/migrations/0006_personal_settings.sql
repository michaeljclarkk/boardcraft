-- Account settings are created after the account tables.
--
-- `personal_profiles` holds the optional profile fields the reference reads on
-- its Profile page. Name and email stay on `accounts`; this row only carries the
-- nullable extras, so an absent row and an all-null row read the same.
--
-- `account_notification_preferences` is the reader's own notification choice.
-- It is a preference, not a delivery: nothing in this port sends email or push
-- notifications. `revision` is the concurrency baseline the reference saves at,
-- starting at zero for the first accepted row.
CREATE TABLE IF NOT EXISTS personal_profiles (
    account_id uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    title text,
    phone text,
    mobile_phone text,
    location text,
    birthday date,
    work_anniversary date,
    avatar_data_url text,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS account_notification_preferences (
    account_id uuid PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    email text,
    email_enabled boolean NOT NULL DEFAULT false,
    push_enabled boolean NOT NULL DEFAULT true,
    mentions boolean NOT NULL DEFAULT true,
    assignments boolean NOT NULL DEFAULT true,
    replies boolean NOT NULL DEFAULT true,
    reactions boolean NOT NULL DEFAULT true,
    automations boolean NOT NULL DEFAULT true,
    revision bigint NOT NULL DEFAULT 0,
    updated_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE personal_profiles
    ADD COLUMN IF NOT EXISTS revision bigint NOT NULL DEFAULT 0 CHECK (revision >= 0);
