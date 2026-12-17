-- Append-only record of who requeued a dead letter, why, and from where.
CREATE TABLE IF NOT EXISTS event_dead_letter_requeues (
    id              BIGSERIAL   PRIMARY KEY,
    idempotency_key TEXT        NOT NULL,
    requested_by    TEXT        NOT NULL,
    reason          TEXT        NOT NULL,
    source          TEXT        NOT NULL,
    requested_at    TIMESTAMPTZ NOT NULL
);
