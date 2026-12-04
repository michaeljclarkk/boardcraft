-- A notification intent is accepted with the item change and delivered later.
-- The same row is the retry receipt: the inbox insert, attempts and terminal
-- state commit together, while a failed attempt keeps a bounded retry time.
CREATE TABLE notification_deliveries (
    id uuid PRIMARY KEY,
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    item_id uuid NOT NULL,
    automation_id uuid REFERENCES automations(id) ON DELETE SET NULL,
    recipient_id uuid NOT NULL,
    actor_id uuid,
    kind text NOT NULL CHECK (kind IN (
        'creation','assignment','mention','automation','reply','reaction','owned_item_update')),
    title text NOT NULL CHECK (btrim(title) <> ''),
    message text NOT NULL,
    state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','failed','delivered','suppressed')),
    email_status text NOT NULL DEFAULT 'not_requested' CHECK (email_status IN (
        'not_requested','not_configured','no_address','submitting','submitted','unconfirmed')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    automatic_attempts integer NOT NULL DEFAULT 0 CHECK (automatic_attempts >= 0),
    revision integer NOT NULL DEFAULT 1 CHECK (revision > 0),
    next_attempt_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    delivered_at timestamptz,
    error text,
    idempotency_key text NOT NULL UNIQUE CHECK (length(idempotency_key) > 0)
);
CREATE INDEX notification_deliveries_due
    ON notification_deliveries (next_attempt_at, created_at, id)
    WHERE state IN ('pending', 'failed');
CREATE INDEX notification_deliveries_recipient
    ON notification_deliveries (recipient_id, created_at DESC);
