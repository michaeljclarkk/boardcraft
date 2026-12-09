ALTER TABLE group_reorder_receipts ADD COLUMN selection_payload text;

-- A transfer changes both halves of these keys in one transaction.
ALTER TABLE board_items ALTER CONSTRAINT board_items_parent DEFERRABLE;
ALTER TABLE item_cells ALTER CONSTRAINT status_cells_board_id_item_id_fkey DEFERRABLE;
ALTER TABLE item_field_revisions ALTER CONSTRAINT item_field_revisions_board_id_item_id_fkey DEFERRABLE;
ALTER TABLE column_files ALTER CONSTRAINT column_files_board_id_item_id_fkey DEFERRABLE;
ALTER TABLE item_connection_overrides ALTER CONSTRAINT item_connection_overrides_board_id_item_id_fkey DEFERRABLE;
ALTER TABLE time_tracking_sessions ALTER CONSTRAINT time_tracking_sessions_board_id_item_id_fkey DEFERRABLE;
