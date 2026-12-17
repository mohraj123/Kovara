-- Append-only history of profile changes. One row per (address, ledger), so a
-- redelivered event adds nothing.
CREATE TABLE IF NOT EXISTS profile_history (
    address       TEXT        NOT NULL,
    ledger        INTEGER     NOT NULL,
    username      TEXT        NOT NULL,
    creator_token TEXT        NOT NULL DEFAULT '',
    recorded_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (address, ledger)
);
