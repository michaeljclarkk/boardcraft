ALTER TABLE notification_deliveries ADD COLUMN IF NOT EXISTS manual_retries integer NOT NULL DEFAULT 0;
ALTER TABLE account_notification_preferences ADD COLUMN IF NOT EXISTS channels jsonb NOT NULL DEFAULT '{}';
ALTER TABLE personal_profiles
    ADD COLUMN IF NOT EXISTS display_name text,
    ADD COLUMN IF NOT EXISTS date_format text NOT NULL DEFAULT 'DAY_FIRST',
    ADD COLUMN IF NOT EXISTS time_format text NOT NULL DEFAULT 'TWENTY_FOUR_HOUR',
    ADD COLUMN IF NOT EXISTS time_off jsonb NOT NULL DEFAULT '[]',
    ADD COLUMN IF NOT EXISTS working_status jsonb NOT NULL DEFAULT '{}';
