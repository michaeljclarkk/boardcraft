-- Labels are archived instead of deleted so existing cells keep their name and
-- colour. 0 = active, 1 = archived, 2 = deleted, matching board column states.
ALTER TABLE status_labels
    ADD COLUMN state smallint NOT NULL DEFAULT 0 CHECK (state BETWEEN 0 AND 2);
