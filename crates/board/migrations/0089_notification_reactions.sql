-- Native reactions previously stored only the voter, post and reaction type.
-- Older rows have no event timestamp. Use the post's last recorded change.
ALTER TABLE item_update_reactions
    ADD COLUMN id uuid NOT NULL DEFAULT gen_random_uuid() UNIQUE,
    ADD COLUMN created_at timestamptz;
UPDATE item_update_reactions r
   SET created_at=coalesce(p.updated_at,p.created_at)
  FROM item_updates p WHERE p.id=r.post_id;
ALTER TABLE item_update_reactions
    ALTER COLUMN created_at SET DEFAULT now(),
    ALTER COLUMN created_at SET NOT NULL;
