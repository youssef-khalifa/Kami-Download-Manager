-- Migration 3: stream downloads (see .claude/specs/db/media-capture.md).
--
-- Every existing row stays a file download: `stream` is NULL and `parts_done` 0. Each CHECK
-- names only columns added before it, so the order of these statements matters.

ALTER TABLE downloads ADD COLUMN stream TEXT
    CHECK (stream IS NULL OR stream IN ('hls', 'dash'));

ALTER TABLE downloads ADD COLUMN stream_media TEXT
    CHECK (stream_media IS NULL OR (stream IS NOT NULL AND stream_media IN ('video', 'audio')));

ALTER TABLE downloads ADD COLUMN stream_quality TEXT
    CHECK (stream_quality IS NULL OR (stream IS NOT NULL AND length(stream_quality) BETWEEN 1 AND 64));

ALTER TABLE downloads ADD COLUMN parts_total INTEGER
    CHECK (parts_total IS NULL OR (stream IS NOT NULL AND parts_total BETWEEN 1 AND 200000));

ALTER TABLE downloads ADD COLUMN parts_done INTEGER NOT NULL DEFAULT 0
    CHECK (parts_done >= 0 AND parts_done <= coalesce(parts_total, 0));

-- The work folder's name inside save_dir, while the folder exists.
ALTER TABLE downloads ADD COLUMN media_dir TEXT
    CHECK (media_dir IS NULL OR (parts_total IS NOT NULL AND status <> 'completed'
                                 AND length(media_dir) BETWEEN 1 AND 255));

-- The tracks the first start chose, so a later start picks the same ones.
ALTER TABLE downloads ADD COLUMN media_plan TEXT
    CHECK ((media_plan IS NULL) = (media_dir IS NULL)
           AND (media_plan IS NULL OR (length(media_plan) <= 16384 AND json_valid(media_plan))));

-- Two rows never claim one work folder, in any letter case.
CREATE UNIQUE INDEX downloads_media_dir
    ON downloads (save_dir COLLATE NOCASE, media_dir COLLATE NOCASE)
    WHERE media_dir IS NOT NULL;
