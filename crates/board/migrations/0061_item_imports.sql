CREATE TABLE board_item_imports (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    board_id uuid NOT NULL REFERENCES boards(id),
    owner_id uuid NOT NULL,
    file_name text NOT NULL CHECK (length(file_name) BETWEEN 1 AND 255),
    content bytea NOT NULL CHECK (octet_length(content) BETWEEN 1 AND 52428800),
    state smallint NOT NULL DEFAULT 0 CHECK (state BETWEEN 0 AND 3),
    revision bigint NOT NULL DEFAULT 1 CHECK (revision > 0),
    configuration jsonb,
    issues jsonb NOT NULL DEFAULT '[]',
    error_text text,
    receipt jsonb,
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK ((state = 3) = (receipt IS NOT NULL)),
    CHECK ((state = 0) = (configuration IS NULL))
);

CREATE INDEX board_item_imports_recent
    ON board_item_imports (board_id, owner_id, updated_at DESC, id DESC);
