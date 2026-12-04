-- Durable queue, retry receipts and recurring definitions. A queued row is the
-- enqueue receipt: it commits or rolls back with the change that produced it.
CREATE TABLE job_queue (
    id uuid PRIMARY KEY CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    state text NOT NULL CHECK (state IN ('queued','running','succeeded','failed','cancelled')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts integer NOT NULL DEFAULT 5 CHECK (max_attempts BETWEEN 1 AND 100),
    available_at timestamptz NOT NULL DEFAULT now(),
    lease_until timestamptz,
    lease_owner text,
    last_error text,
    idempotency_key text UNIQUE,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    completed_at timestamptz,
    CHECK ((state = 'running') = (lease_owner IS NOT NULL)),
    CHECK ((state = 'running') = (lease_until IS NOT NULL))
);
CREATE INDEX job_queue_due ON job_queue(available_at, id) WHERE state = 'queued';
CREATE INDEX job_queue_running ON job_queue(lease_until) WHERE state = 'running';
CREATE INDEX job_queue_inspect ON job_queue(created_at DESC, id DESC);

-- Recurring registrations are the Hangfire equivalent of AddOrUpdate: the
-- expression is durable and next_due_at is advanced in the same transaction
-- that inserts the due queue row.
CREATE TABLE job_recurring (
    name text PRIMARY KEY CHECK (length(name) BETWEEN 1 AND 120),
    cron text NOT NULL CHECK (length(cron) BETWEEN 1 AND 120),
    next_due_at timestamptz NOT NULL,
    last_enqueued_at timestamptz,
    last_error text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX job_recurring_due ON job_recurring(next_due_at, name);
