-- 0057: rows a Source's pages gave (epic 12 story 1; AD-39, AD-10, AD-21).
--
-- Additive: two new tables; nothing is rewritten.

-- Where an after-image that a load wrote came from. The row is untrusted
-- at rest (its taint is 1), and this never changes.
CREATE TABLE row_provenance (
    history_seq INTEGER PRIMARY KEY REFERENCES row_history(seq),
    source_id TEXT NOT NULL,
    connector TEXT NOT NULL,
    url TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    -- The page's content, as it came.
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
    load_run_id TEXT NOT NULL REFERENCES runs(id)
);

CREATE TRIGGER row_provenance_fixed BEFORE UPDATE ON row_provenance
BEGIN SELECT RAISE(ABORT, 'a row''s provenance never changes'); END;

CREATE TRIGGER row_provenance_kept BEFORE DELETE ON row_provenance
BEGIN SELECT RAISE(ABORT, 'a row''s provenance is never deleted'); END;

CREATE TRIGGER row_provenance_by_a_load BEFORE INSERT ON row_provenance
WHEN (SELECT kind = 'load' AND source_id = NEW.source_id FROM runs WHERE id = NEW.load_run_id) IS NOT 1
    OR (SELECT taint FROM row_history WHERE seq = NEW.history_seq) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'only a load run writes a row''s provenance, and the row is untrusted'); END;

-- The ingest report: one row for each page of a load.
CREATE TABLE load_pages (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    load_run_id TEXT NOT NULL REFERENCES runs(id),
    source_id TEXT NOT NULL,
    -- As the Source file names it.
    url TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('read', 'skipped', 'failed')),
    -- Why it was skipped or failed.
    why TEXT CHECK ((outcome = 'read') = (why IS NULL)),
    sha256 TEXT CHECK ((outcome = 'read') = (sha256 IS NOT NULL)),
    new_rows INTEGER NOT NULL DEFAULT 0 CHECK (new_rows >= 0),
    changed_rows INTEGER NOT NULL DEFAULT 0 CHECK (changed_rows >= 0),
    unchanged_rows INTEGER NOT NULL DEFAULT 0 CHECK (unchanged_rows >= 0),
    -- A key met before in the same load.
    duplicate_rows INTEGER NOT NULL DEFAULT 0 CHECK (duplicate_rows >= 0),
    rejected_rows INTEGER NOT NULL DEFAULT 0 CHECK (rejected_rows >= 0),
    -- The first rejected rows, in words that hold no value.
    reasons TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(reasons) AND json_type(reasons) = 'array'),
    created_at TEXT NOT NULL,
    UNIQUE (load_run_id, url)
);

CREATE TRIGGER load_pages_fixed BEFORE UPDATE ON load_pages
BEGIN SELECT RAISE(ABORT, 'an ingest report never changes'); END;

CREATE TRIGGER load_pages_kept BEFORE DELETE ON load_pages
BEGIN SELECT RAISE(ABORT, 'an ingest report is never deleted'); END;

CREATE TRIGGER load_pages_by_a_load BEFORE INSERT ON load_pages
WHEN (SELECT kind = 'load' AND source_id = NEW.source_id AND status = 'running' FROM runs WHERE id = NEW.load_run_id) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'only a running load of its Source reports a page'); END;
