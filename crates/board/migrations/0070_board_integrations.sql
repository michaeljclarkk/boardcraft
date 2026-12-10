-- One saved board integration. The reference keeps the Aircall setup per board
-- with an accepted revision, a destination group, typed destination columns and
-- a hashed webhook token; delivery itself belongs to the integration service.
CREATE TABLE board_integrations (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    board_id uuid NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision > 0),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 160),
    kind text NOT NULL CHECK (kind IN ('call','sms')),
    group_id text NOT NULL CHECK (char_length(group_id) BETWEEN 1 AND 100),
    phone_column_id uuid REFERENCES board_columns(id),
    reported_by_column_id uuid REFERENCES board_columns(id),
    message_column_id uuid REFERENCES board_columns(id),
    enabled boolean NOT NULL DEFAULT false,
    token_hash bytea,
    actor_id uuid NOT NULL,
    created_by uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (NOT enabled OR token_hash IS NOT NULL),
    CHECK ((kind = 'call' AND message_column_id IS NULL) OR kind = 'sms')
);
CREATE INDEX board_integrations_recent
    ON board_integrations (board_id, created_at DESC, id);
