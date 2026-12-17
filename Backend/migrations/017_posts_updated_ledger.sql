-- Migration: track the ledger of the last applied post update
ALTER TABLE posts
    ADD COLUMN IF NOT EXISTS updated_ledger INTEGER NOT NULL DEFAULT 0;
