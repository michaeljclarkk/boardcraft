ALTER TABLE board_columns DROP CONSTRAINT board_columns_kind_check;
ALTER TABLE board_columns ADD CONSTRAINT board_columns_kind_check CHECK (kind IN ('text','long_text','status','number','rating','checkbox','date','color_picker','link','email','phone','hour','country','week','location','timeline','world_clock','doc','vote','item_id','creation_log','last_updated','auto_number','button','people','dropdown','tags','files','connect_boards','progress_tracking','formula','mirror','time_tracking'));

CREATE TABLE time_tracking_sessions (
    id uuid PRIMARY KEY,
    board_id uuid NOT NULL,
    item_id uuid NOT NULL,
    column_id uuid NOT NULL,
    actor_id uuid NOT NULL,
    started_at timestamptz NOT NULL,
    ended_at timestamptz,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision > 0),
    edited boolean NOT NULL DEFAULT false,
    FOREIGN KEY(board_id,item_id) REFERENCES board_items(board_id,id) ON DELETE CASCADE,
    FOREIGN KEY(board_id,column_id) REFERENCES board_columns(board_id,id) ON DELETE CASCADE,
    CHECK (ended_at IS NULL OR ended_at >= started_at)
);

CREATE INDEX time_tracking_history ON time_tracking_sessions(board_id,item_id,column_id,started_at DESC,id);
CREATE UNIQUE INDEX time_tracking_one_running ON time_tracking_sessions(item_id,column_id) WHERE ended_at IS NULL;
