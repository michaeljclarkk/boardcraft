-- The inbox row is the visible result of a durable delivery receipt. The
-- delivery identity doubles as the inbox identity, so replaying a delivery
-- cannot create a second notification. Email/push fields are carried on the
-- inbox row for parity even though this build has no mail sender.
ALTER TABLE inbox_notifications
    ADD COLUMN IF NOT EXISTS delivery_id uuid REFERENCES notification_deliveries(id) ON DELETE SET NULL;
ALTER TABLE inbox_notifications
    ADD COLUMN IF NOT EXISTS email_status text NOT NULL DEFAULT 'not_requested';
ALTER TABLE inbox_notifications
    ADD COLUMN IF NOT EXISTS push_eligible boolean NOT NULL DEFAULT true;
ALTER TABLE inbox_notifications DROP CONSTRAINT IF EXISTS inbox_notifications_kind_check;
ALTER TABLE inbox_notifications ADD CONSTRAINT inbox_notifications_kind_check CHECK (kind IN (
    'creation','assignment','mention','automation','reply','reaction','owned_item_update'));
ALTER TABLE inbox_notifications DROP CONSTRAINT IF EXISTS inbox_notifications_email_status_check;
ALTER TABLE inbox_notifications ADD CONSTRAINT inbox_notifications_email_status_check CHECK (email_status IN (
    'not_requested','not_configured','no_address','submitting','submitted','unconfirmed'));
CREATE UNIQUE INDEX IF NOT EXISTS inbox_notifications_delivery
    ON inbox_notifications(delivery_id) WHERE delivery_id IS NOT NULL;
