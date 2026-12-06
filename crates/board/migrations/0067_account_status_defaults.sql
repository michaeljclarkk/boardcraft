-- Account-level template for the labels of a newly created Status column.
-- Existing columns keep their own labels; this row only seeds new ones.
CREATE TABLE account_status_defaults (
    id smallint PRIMARY KEY CHECK (id = 1),
    revision bigint NOT NULL CHECK (revision > 0),
    labels text NOT NULL
);

INSERT INTO account_status_defaults(id, revision, labels)
VALUES (
    1,
    1,
    '[{"id":"working","name":"Working on it","color":"#579bfc"},
      {"id":"done","name":"Done","color":"#00c875"},
      {"id":"stuck","name":"Stuck","color":"#fdab3d"}]'
);
