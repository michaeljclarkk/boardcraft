-- Each account keeps an appearance preference per surface. The reference app's phone app
-- and the web app are separate surfaces, so choosing "light" on one must not
-- change the other. Screens resolve these preferences to the shared palettes.
CREATE TABLE IF NOT EXISTS account_theme_preferences (
    account_id uuid NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    surface text NOT NULL CHECK (surface IN ('app','web')),
    preference text NOT NULL CHECK (preference IN ('system','light','dark','night')),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, surface)
);
