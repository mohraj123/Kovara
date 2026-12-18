-- Append-only post edit history. One row per post and ledger, so replayed
-- edit events cannot create duplicate revisions.
ALTER TABLE posts
  ADD COLUMN IF NOT EXISTS edited_ledger INTEGER;

CREATE TABLE IF NOT EXISTS post_edits (
    post_id     BIGINT       NOT NULL,
    ledger      INTEGER      NOT NULL,
    author      TEXT         NOT NULL,
    content     TEXT         NOT NULL,
    edited_at   TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    PRIMARY KEY (post_id, ledger)
);
