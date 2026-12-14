-- Main table membership and selective child expansion use this same active order.
-- Retained archived/deleted children do not occupy the page-read index.
CREATE INDEX board_items_active_parent_order ON board_items
    (board_id, parent_item_id, position, created_at NULLS FIRST, id)
    WHERE state=0 AND parent_item_id IS NOT NULL;
