-- Accepted personal presentation is separate from credentials and board calendars.
-- An absent row is the reference app's unsaved revision-zero default.
CREATE TABLE personal_users (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    revision integer NOT NULL CHECK (revision > 0),
    date_format text NOT NULL DEFAULT 'day_first'
        CHECK (date_format IN ('day_first', 'month_first')),
    time_format text NOT NULL DEFAULT 'twenty_four_hour'
        CHECK (time_format IN ('twelve_hour', 'twenty_four_hour'))
);
