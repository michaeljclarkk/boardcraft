-- Pal (formerly Sidekick) durable turns. A chat owns ordered messages; a turn
-- is the accepted execution intent. The sweep recovers queued turns and fails
-- running turns whose worker stopped before its five-minute deadline.
CREATE TABLE IF NOT EXISTS pal_chats (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    owner_id uuid NOT NULL,
    title text NOT NULL DEFAULT '' CHECK (length(title) <= 200),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

CREATE TABLE IF NOT EXISTS pal_turns (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    chat_id uuid NOT NULL REFERENCES pal_chats(id) ON DELETE CASCADE,
    owner_id uuid NOT NULL,
    prompt text NOT NULL CHECK (length(prompt) BETWEEN 1 AND 100000),
    state text NOT NULL DEFAULT 'queued'
        CHECK (state IN ('queued', 'running', 'completed', 'failed', 'cancelled')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    execution_id uuid,
    execution_deadline timestamptz,
    error_code text,
    error_message text,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision > 0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS pal_turns_queue
    ON pal_turns (state, created_at, id);
CREATE INDEX IF NOT EXISTS pal_turns_deadline
    ON pal_turns (execution_deadline, id)
    WHERE state = 'running';

CREATE TABLE IF NOT EXISTS pal_messages (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    chat_id uuid NOT NULL REFERENCES pal_chats(id) ON DELETE CASCADE,
    turn_id uuid NOT NULL REFERENCES pal_turns(id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('user', 'assistant', 'system', 'tool')),
    body text NOT NULL CHECK (length(body) BETWEEN 1 AND 200000),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS pal_messages_chat
    ON pal_messages (chat_id, created_at, id);
