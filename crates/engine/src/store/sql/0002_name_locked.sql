-- Migration 2: who chose the file name (see .claude/specs/db/transfer-engine.md).

ALTER TABLE downloads
    ADD COLUMN name_locked INTEGER NOT NULL DEFAULT 0 CHECK (name_locked IN (0, 1));

-- Version 1 did not record who chose a name. Lock every existing row, so a name that a
-- person or a browser picked is never replaced by the server's.
UPDATE downloads SET name_locked = 1;
