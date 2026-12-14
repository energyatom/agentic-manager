-- 0043: the Local Repository core (epic 4 story 7, AD-39, AD-30, AD-10).
--
-- A load run is a run of kind `load` (one deterministic step, no model),
-- naming its Source; every run made before stays `workflow`. A run's kind
-- and Source never change.
ALTER TABLE runs ADD COLUMN kind TEXT NOT NULL DEFAULT 'workflow'
    CHECK (kind IN ('workflow', 'load'));
ALTER TABLE runs ADD COLUMN source_id TEXT;

CREATE TRIGGER runs_kind_names_its_source BEFORE INSERT ON runs
WHEN (NEW.kind = 'load') <> (NEW.source_id IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'a load run names its Source, and no other run does'); END;

CREATE TRIGGER runs_kind_fixed BEFORE UPDATE OF kind, source_id ON runs
WHEN NEW.kind IS NOT OLD.kind OR NEW.source_id IS NOT OLD.source_id
BEGIN SELECT RAISE(ABORT, 'a run''s kind and Source never change'); END;

CREATE INDEX runs_by_source ON runs (source_id, created_at) WHERE source_id IS NOT NULL;

-- The claim (AD-30): a load inserts a file's sha256 before it reads it. A
-- claim whose load did not commit is retried once (`claims` 2), then
-- failed. A loaded claim never changes; no claim is deleted.
CREATE TABLE processed_files (
    source_id TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    file_name TEXT NOT NULL,
    size INTEGER NOT NULL CHECK (size >= 0),
    state TEXT NOT NULL CHECK (state IN ('claimed', 'loaded', 'failed')),
    claims INTEGER NOT NULL DEFAULT 1 CHECK (claims IN (1, 2)),
    load_run_id TEXT NOT NULL REFERENCES runs(id),
    reason TEXT CHECK ((state = 'failed') = (reason IS NOT NULL)),
    -- A failure whose cause was outside the file: the next load claims the
    -- content again (as a first claim).
    retry INTEGER NOT NULL DEFAULT 0 CHECK (retry IN (0, 1) AND (retry = 0 OR state = 'failed')),
    claimed_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (source_id, sha256)
);

CREATE TRIGGER processed_files_loaded_fixed BEFORE UPDATE ON processed_files
WHEN OLD.state = 'loaded'
BEGIN SELECT RAISE(ABORT, 'a loaded claim never changes'); END;

CREATE TRIGGER processed_files_kept BEFORE DELETE ON processed_files
BEGIN SELECT RAISE(ABORT, 'a claim is never deleted'); END;

CREATE TRIGGER processed_files_by_a_load BEFORE INSERT ON processed_files
WHEN (SELECT kind = 'load' AND source_id = NEW.source_id FROM runs WHERE id = NEW.load_run_id) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'only a load run claims a file'); END;

CREATE TRIGGER processed_files_reclaimed_by_a_load BEFORE UPDATE OF load_run_id ON processed_files
WHEN (SELECT kind = 'load' AND source_id = NEW.source_id FROM runs WHERE id = NEW.load_run_id) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'only a load run claims a file'); END;

-- Start failures (owner, 2026-12-14; PR 184 final review): counted per
-- file (its content and its device, inode and mtime, as pending_cleanups
-- tells a file), never per content alone, so another file with the same
-- bytes has its own count. A file is held when its count is 3: no later
-- load starts the parser on it. A count only rises, one at a time, and
-- never past 3; no row is deleted, so nothing releases a held file (a copy
-- is another file).
CREATE TABLE start_failures (
    source_id TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    file_dev INTEGER NOT NULL,
    file_ino INTEGER NOT NULL,
    file_mtime_ns INTEGER NOT NULL,
    failures INTEGER NOT NULL CHECK (failures BETWEEN 1 AND 3),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (source_id, sha256, file_dev, file_ino, file_mtime_ns)
);

CREATE TRIGGER start_failures_rise BEFORE UPDATE ON start_failures
WHEN NEW.failures IS NOT OLD.failures + 1
    OR NEW.source_id IS NOT OLD.source_id OR NEW.sha256 IS NOT OLD.sha256
    OR NEW.file_dev IS NOT OLD.file_dev OR NEW.file_ino IS NOT OLD.file_ino
    OR NEW.file_mtime_ns IS NOT OLD.file_mtime_ns
BEGIN SELECT RAISE(ABORT, 'a start-failure count only rises by one'); END;

CREATE TRIGGER start_failures_kept BEFORE DELETE ON start_failures
BEGIN SELECT RAISE(ABORT, 'a start-failure count is never deleted'); END;

-- Source records (AD-39, AD-10): untrusted at rest (`taint` is 1 on every
-- row), with their provenance; a text record holds its text, a file record
-- names its content-addressed copy (and a PDF's text layer, when read).
-- Every record is kept (owner, 2026-12-14; DR-352): never updated or
-- deleted. `seq` orders them for the consuming steps' cursors (4.32).
CREATE TABLE source_records (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    source_id TEXT NOT NULL,
    connector TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('text', 'file')),
    file_name TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    size INTEGER NOT NULL CHECK (size >= 0),
    media_type TEXT NOT NULL,
    text TEXT,
    notice TEXT,
    record_path TEXT,
    load_run_id TEXT NOT NULL REFERENCES runs(id),
    fetched_at TEXT NOT NULL,
    taint INTEGER NOT NULL DEFAULT 1 CHECK (taint = 1),
    CHECK ((kind = 'file') = (record_path IS NOT NULL)),
    CHECK (kind = 'file' OR text IS NOT NULL),
    UNIQUE (source_id, sha256)
);

CREATE TRIGGER source_records_fixed BEFORE UPDATE ON source_records
BEGIN SELECT RAISE(ABORT, 'a source record never changes'); END;

CREATE TRIGGER source_records_kept BEFORE DELETE ON source_records
BEGIN SELECT RAISE(ABORT, 'a source record is never deleted'); END;

CREATE TRIGGER source_records_by_a_load BEFORE INSERT ON source_records
WHEN (SELECT kind = 'load' AND source_id = NEW.source_id FROM runs WHERE id = NEW.load_run_id) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'only a load run stores a source record'); END;

-- Each item a Source has seen (AD-39 incremental state): for a Local
-- Repository, a file name and the content last loaded under it.
CREATE TABLE source_items (
    source_id TEXT NOT NULL,
    item_key TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    last_load_run TEXT NOT NULL REFERENCES runs(id),
    first_seen_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    PRIMARY KEY (source_id, item_key)
);

CREATE TRIGGER source_items_by_a_load BEFORE INSERT ON source_items
WHEN (SELECT kind = 'load' AND source_id = NEW.source_id FROM runs WHERE id = NEW.last_load_run) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'only a load run of its Source sees an item'); END;

CREATE TRIGGER source_items_seen_by_a_load BEFORE UPDATE OF last_load_run ON source_items
WHEN (SELECT kind = 'load' AND source_id = NEW.source_id FROM runs WHERE id = NEW.last_load_run) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'only a load run of its Source sees an item'); END;

-- A committed load's cleanup (review round 2): written with the record and
-- marked once it ran (archived, deleted, kept, or failed with its notice).
-- A load re-runs only a cleanup still owed, so a file the owner keeps, or
-- one whose cleanup failed, is never touched again.
CREATE TABLE pending_cleanups (
    source_id TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    file_name TEXT NOT NULL,
    -- The Source's cleanup when the file was loaded (owner, 2026-12-14): a
    -- later switch to `delete` never reaches this file.
    cleanup TEXT NOT NULL CHECK (cleanup IN ('archive', 'delete', 'keep')),
    -- The loaded file's identity (device, inode, mtime in ns): a later file
    -- with its name is the loaded one only when these match.
    file_dev INTEGER NOT NULL,
    file_ino INTEGER NOT NULL,
    file_mtime_ns INTEGER NOT NULL,
    -- How the cleanup ran: NULL while owed; `moved` (archived or deleted)
    -- or `left` (kept, or failed with its notice), so the loaded file is
    -- told from a later copy with its name.
    ran TEXT CHECK (ran IN ('moved', 'left')),
    load_run_id TEXT NOT NULL REFERENCES runs(id),
    PRIMARY KEY (source_id, sha256)
);

-- A cleanup that failed after its load committed is a notice. `notices` is
-- rebuilt exactly as 0038 did, only to widen its `kind` CHECK with
-- `load_cleanup_failed`, `load_parser_not_started` and
-- `load_duplicate_left`; the rows are counted before the copy and after
-- the rename, and a difference fails the step.
CREATE TEMP TABLE notices_0043_before (n INTEGER NOT NULL);
INSERT INTO notices_0043_before (n) SELECT COUNT(*) FROM notices;

CREATE TABLE notices_0043 (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('config_invalid', 'schedule_invalid', 'budget_alert', 'fire_skipped', 'load_cleanup_failed', 'load_parser_not_started', 'load_duplicate_left')),
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    detail TEXT NOT NULL,
    detail_untrusted INTEGER NOT NULL DEFAULT 1 CHECK (detail_untrusted = 1),
    created_at TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'dismissed')),
    dismissed_by TEXT,
    dismissed_at TEXT,
    CHECK ((status = 'open') = (dismissed_at IS NULL)),
    CHECK ((dismissed_by IS NULL) = (dismissed_at IS NULL))
);

INSERT INTO notices_0043 (id, kind, title, body, detail, detail_untrusted, created_at, status, dismissed_by, dismissed_at)
SELECT id, kind, title, body, detail, detail_untrusted, created_at, status, dismissed_by, dismissed_at
FROM notices ORDER BY rowid;

DROP TABLE notices;
ALTER TABLE notices_0043 RENAME TO notices;

CREATE INDEX notices_open ON notices (status, created_at);

CREATE TEMP TABLE notices_0043_check (ok INTEGER NOT NULL CHECK (ok = 1));
INSERT INTO notices_0043_check (ok)
SELECT (SELECT n FROM notices_0043_before) = (SELECT COUNT(*) FROM notices);

DROP TABLE notices_0043_check;
DROP TABLE notices_0043_before;
