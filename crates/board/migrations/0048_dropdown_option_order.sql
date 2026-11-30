-- Options order by position,id; archived options may share a parked position.
ALTER TABLE dropdown_options DROP CONSTRAINT dropdown_options_column_id_position_key;
CREATE INDEX dropdown_options_order ON dropdown_options(column_id, position, id);
