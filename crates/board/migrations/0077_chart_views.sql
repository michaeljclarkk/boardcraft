ALTER TABLE saved_views DROP CONSTRAINT saved_views_kind_check;
ALTER TABLE saved_views ADD CONSTRAINT saved_views_kind_check CHECK (kind IN ('table', 'map', 'kanban', 'calendar', 'timeline', 'gantt', 'charts'));
