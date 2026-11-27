-- Migration 1: initial schema (see .claude/specs/db/onboarding-sluice.md).

CREATE TABLE queues (
    id               INTEGER PRIMARY KEY,
    name             TEXT    NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    max_active       INTEGER NOT NULL DEFAULT 3 CHECK (max_active BETWEEN 1 AND 16),
    schedule_enabled INTEGER NOT NULL DEFAULT 0 CHECK (schedule_enabled IN (0, 1)),
    start_minute     INTEGER CHECK (start_minute IS NULL OR start_minute BETWEEN 0 AND 1439),
    stop_minute      INTEGER CHECK (stop_minute IS NULL OR stop_minute BETWEEN 0 AND 1439),
    days_mask        INTEGER NOT NULL DEFAULT 127 CHECK (days_mask BETWEEN 1 AND 127),
    last_started_on  TEXT    CHECK (last_started_on IS NULL
                                    OR last_started_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    CHECK (schedule_enabled = 0 OR start_minute IS NOT NULL)
) STRICT;

INSERT INTO queues (id, name, created_at, updated_at)
VALUES (1, 'Main', CAST(strftime('%s', 'now') AS INTEGER) * 1000, CAST(strftime('%s', 'now') AS INTEGER) * 1000);

CREATE TRIGGER queues_keep_main BEFORE DELETE ON queues
WHEN old.id = 1
BEGIN
    SELECT RAISE(ABORT, 'the main queue cannot be deleted');
END;

CREATE TABLE downloads (
    id              INTEGER PRIMARY KEY,
    url             TEXT    NOT NULL CHECK (length(url) BETWEEN 1 AND 8192),
    final_url       TEXT    CHECK (final_url IS NULL OR length(final_url) <= 8192),
    referrer        TEXT    CHECK (referrer IS NULL OR length(referrer) <= 8192),
    user_agent      TEXT    CHECK (user_agent IS NULL OR length(user_agent) <= 1024),
    file_name       TEXT    NOT NULL CHECK (length(file_name) BETWEEN 1 AND 255),
    save_dir        TEXT    NOT NULL CHECK (length(save_dir) BETWEEN 3 AND 1024),
    status          TEXT    NOT NULL DEFAULT 'queued'
                    CHECK (status IN ('queued', 'active', 'paused', 'completed', 'failed')),
    source          TEXT    NOT NULL CHECK (source IN ('manual', 'browser', 'command_line')),
    browser         TEXT    CHECK (browser IS NULL OR browser IN ('chrome', 'edge', 'firefox', 'other')),
    queue_id        INTEGER REFERENCES queues (id) ON DELETE SET NULL,
    queue_position  INTEGER CHECK (queue_position IS NULL OR queue_position >= 0),
    total_bytes     INTEGER CHECK (total_bytes IS NULL OR total_bytes >= 0),
    received_bytes  INTEGER NOT NULL DEFAULT 0 CHECK (received_bytes >= 0),
    resumable       INTEGER NOT NULL DEFAULT 0 CHECK (resumable IN (0, 1)),
    etag            TEXT    CHECK (etag IS NULL OR length(etag) <= 1024),
    last_modified   TEXT    CHECK (last_modified IS NULL OR length(last_modified) <= 128),
    content_type    TEXT    CHECK (content_type IS NULL OR length(content_type) <= 255),
    expected_sha256 TEXT    CHECK (expected_sha256 IS NULL
                                   OR (length(expected_sha256) = 64 AND expected_sha256 NOT GLOB '*[^0-9a-f]*')),
    attempts        INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    error_code      TEXT    CHECK (error_code IS NULL OR length(error_code) <= 64),
    error_message   TEXT    CHECK (error_message IS NULL OR length(error_message) <= 2048),
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    completed_at    INTEGER,
    CHECK ((queue_id IS NULL) = (queue_position IS NULL)),
    CHECK (status <> 'completed' OR (completed_at IS NOT NULL AND queue_id IS NULL)),
    CHECK (total_bytes IS NULL OR received_bytes <= total_bytes)
) STRICT;

CREATE INDEX downloads_queue_order
    ON downloads (queue_id, queue_position)
    WHERE queue_id IS NOT NULL;

CREATE UNIQUE INDEX downloads_unfinished_target
    ON downloads (save_dir COLLATE NOCASE, file_name COLLATE NOCASE)
    WHERE status <> 'completed';

CREATE TABLE segments (
    download_id  INTEGER NOT NULL REFERENCES downloads (id) ON DELETE CASCADE,
    idx          INTEGER NOT NULL CHECK (idx >= 0),
    start_offset INTEGER NOT NULL CHECK (start_offset >= 0),
    end_offset   INTEGER CHECK (end_offset IS NULL OR end_offset > start_offset),
    received     INTEGER NOT NULL DEFAULT 0 CHECK (received >= 0),
    PRIMARY KEY (download_id, idx),
    CHECK (end_offset IS NULL OR start_offset + received <= end_offset)
) STRICT, WITHOUT ROWID;

CREATE TABLE settings (
    key   TEXT NOT NULL PRIMARY KEY CHECK (length(key) BETWEEN 1 AND 64),
    value TEXT NOT NULL CHECK (json_valid(value))
) STRICT, WITHOUT ROWID;
