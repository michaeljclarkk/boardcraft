ALTER TABLE saved_views DROP CONSTRAINT saved_views_kind_check;
ALTER TABLE saved_views ADD CONSTRAINT saved_views_kind_check CHECK (kind IN ('table','map','kanban','calendar','timeline','gantt','charts','form'));
ALTER TABLE column_files ALTER COLUMN original_column_id DROP NOT NULL;
ALTER TABLE board_columns ADD COLUMN legacy_field text;
ALTER TABLE board_columns ADD COLUMN is_imported_connection boolean NOT NULL DEFAULT false;
CREATE TABLE form_submissions (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    board_id uuid NOT NULL REFERENCES boards(id),
    view_id uuid NOT NULL,
    item_id uuid NOT NULL,
    actor_id uuid NOT NULL,
    request_hash text NOT NULL,
    upload_hash text NOT NULL,
    form_revision bigint NOT NULL,
    success_title text NOT NULL,
    success_message text NOT NULL,
    submit_again text NOT NULL CHECK (submit_again IN ('none','button')),
    created_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY(board_id,item_id) REFERENCES board_items(board_id,id)
);
