-- 0044: drop-folder records reach the consuming step (epic 4 story 32,
-- 4.7b; AD-39, AD-10, AD-43), and a person may release a held file.
--
-- Additive and forward-only: one new column on `step_inputs` (NULL on every
-- old input), the per-step cursors and the releases, each guarded by
-- triggers. Nothing is rewritten, moved or dropped.

-- A `record` input names the Source record it read (`source_records.seq`);
-- the record's text and file stay where the load stored them (AD-43:
-- never stored twice).
ALTER TABLE step_inputs ADD COLUMN from_record INTEGER REFERENCES source_records(seq);

-- Only a `record` input names a record, and every one names one; it comes
-- from no step run, Inbox item, row, delivery or verdict; it is tainted
-- (AD-10: a record is untrusted at rest); and its label is the record's
-- own, `source:<source id>/<file name>@<sha256>`.
CREATE TRIGGER step_inputs_record_edge BEFORE INSERT ON step_inputs
WHEN (NEW.kind IS 'record') <> (NEW.from_record IS NOT NULL)
  OR (NEW.from_record IS NOT NULL AND (
        NEW.from_step_run IS NOT NULL
        OR NEW.from_item IS NOT NULL
        OR NEW.from_row IS NOT NULL
        OR NEW.from_delivery IS NOT NULL
        OR NEW.from_verdict IS NOT NULL
        OR NEW.taint IS NOT 1
        OR NEW.label IS NOT (
            SELECT 'source:' || source_id || '/' || file_name || '@' || sha256
            FROM source_records WHERE seq = NEW.from_record
        )
     ))
BEGIN SELECT RAISE(ABORT, 'a record input names one Source record by its own label, comes from nothing else, and is tainted'); END;

-- Reading a record taints the reader (AD-10).
CREATE TRIGGER step_inputs_record_taints_reader AFTER INSERT ON step_inputs
WHEN NEW.kind IS 'record'
BEGIN
    UPDATE step_runs SET taint = 1 WHERE id = NEW.step_run_id AND taint IS NOT 1;
END;

-- A record input never changes once journaled, and no other input becomes
-- one.
CREATE TRIGGER step_inputs_record_fixed BEFORE UPDATE ON step_inputs
WHEN OLD.kind IS 'record' OR NEW.kind IS 'record'
  OR OLD.from_record IS NOT NULL OR NEW.from_record IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a record input never changes, and no other input becomes one'); END;

-- Each consuming step's cursor per Source: the last record `seq` it read
-- in an attempt that succeeded. Moved only by the trigger below, in the
-- transaction that marks the attempt `succeeded` (the step's commit); it
-- only rises and is never deleted.
CREATE TABLE source_cursors (
    workflow TEXT NOT NULL,
    step_key TEXT NOT NULL,
    source_id TEXT NOT NULL,
    last_seq INTEGER NOT NULL CHECK (last_seq >= 0),
    step_run_id TEXT NOT NULL REFERENCES step_runs(id),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (workflow, step_key, source_id)
);

CREATE TRIGGER source_cursors_rise BEFORE UPDATE ON source_cursors
WHEN NEW.last_seq < OLD.last_seq
    OR NEW.workflow IS NOT OLD.workflow OR NEW.step_key IS NOT OLD.step_key
    OR NEW.source_id IS NOT OLD.source_id
BEGIN SELECT RAISE(ABORT, 'a step''s Source cursor only rises'); END;

CREATE TRIGGER source_cursors_kept BEFORE DELETE ON source_cursors
BEGIN SELECT RAISE(ABORT, 'a step''s Source cursor is never deleted'); END;

CREATE TRIGGER step_runs_advance_source_cursors AFTER UPDATE OF status ON step_runs
WHEN NEW.status = 'succeeded' AND OLD.status IS NOT 'succeeded'
BEGIN
    INSERT INTO source_cursors (workflow, step_key, source_id, last_seq, step_run_id, updated_at)
    SELECT r.workflow, NEW.step_key, sr.source_id, MAX(sr.seq), NEW.id, NEW.updated_at
    FROM step_inputs i
    JOIN source_records sr ON sr.seq = i.from_record
    JOIN runs r ON r.id = NEW.run_id
    WHERE i.step_run_id = NEW.id AND i.kind = 'record'
    GROUP BY sr.source_id
    ON CONFLICT (workflow, step_key, source_id) DO UPDATE SET
        last_seq = MAX(last_seq, excluded.last_seq),
        step_run_id = excluded.step_run_id,
        updated_at = excluded.updated_at;
END;

-- A person's release of a held file (owner, 2026-12-14, PR 184): its own
-- audited write, never a reset or delete of 0043's count. A file is held
-- while its count is 3 and it has no open release (one under 3); a start
-- failure on a released file is counted on its latest release, which only
-- rises by one and never past 3, and is never deleted. A release is made
-- only for a held file (the writer checks).
CREATE TABLE start_failure_releases (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_id TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    file_dev INTEGER NOT NULL,
    file_ino INTEGER NOT NULL,
    file_mtime_ns INTEGER NOT NULL,
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures BETWEEN 0 AND 3),
    released_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY (source_id, sha256, file_dev, file_ino, file_mtime_ns)
        REFERENCES start_failures (source_id, sha256, file_dev, file_ino, file_mtime_ns)
);
CREATE INDEX start_failure_releases_by_file
    ON start_failure_releases (source_id, sha256, file_dev, file_ino, file_mtime_ns);

CREATE TRIGGER start_failure_releases_new BEFORE INSERT ON start_failure_releases
WHEN NEW.failures IS NOT 0
BEGIN SELECT RAISE(ABORT, 'a release starts with no start failure counted'); END;

CREATE TRIGGER start_failure_releases_rise BEFORE UPDATE ON start_failure_releases
WHEN NEW.failures IS NOT OLD.failures + 1
    OR NEW.id IS NOT OLD.id
    OR NEW.source_id IS NOT OLD.source_id OR NEW.sha256 IS NOT OLD.sha256
    OR NEW.file_dev IS NOT OLD.file_dev OR NEW.file_ino IS NOT OLD.file_ino
    OR NEW.file_mtime_ns IS NOT OLD.file_mtime_ns
    OR NEW.released_at IS NOT OLD.released_at
BEGIN SELECT RAISE(ABORT, 'a release''s start-failure count only rises by one'); END;

CREATE TRIGGER start_failure_releases_kept BEFORE DELETE ON start_failure_releases
BEGIN SELECT RAISE(ABORT, 'a release is never deleted'); END;
