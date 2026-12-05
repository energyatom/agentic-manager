-- 0028: every step is told today's date (epic 4 story 23; AD-27 "Today
-- line", amended 2026-12-05; AD-7, AD-10, AD-35).
--
-- Forward-only. 0009's `prompt_parts.slot` CHECK has no `today`, and
-- SQLite cannot alter a CHECK, so the table is rebuilt with SQLite's own
-- procedure (create, copy, drop, rename), as 0007 and 0008 did; the
-- migrator runs the step with foreign keys off, counts broken references
-- before and after, and AD-7's pre-migration copy is taken first.
--
-- Every 0009 column and constraint is kept; `slot` also takes `today`
-- (the engine's one date line, between `saved_links` and `step`). Every
-- row is copied as it is, with its id. Dropping the table dropped its
-- three append-only triggers: they are made again exactly as 0009 made
-- them, after the copy, so the copy itself is never refused.
CREATE TABLE prompt_parts_0028 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    step_run_id TEXT NOT NULL REFERENCES step_runs(id),
    call_seq INTEGER NOT NULL,
    ord INTEGER NOT NULL,
    slot TEXT NOT NULL CHECK (slot IN ('role', 'goal', 'backstory', 'skill', 'ceo_goal', 'guidance', 'memory', 'reference_files', 'saved_links', 'today', 'step', 'trusted', 'untrusted', 'reply', 'repair')),
    kind TEXT NOT NULL CHECK (kind IN ('instruction', 'trusted', 'untrusted', 'assistant')),
    label TEXT NOT NULL,
    taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
    text TEXT,
    -- The stored text's length in bytes: 0 for a part whose text stays on its
    -- producer's row or Inbox item (drill-down joins that row for the size).
    bytes INTEGER NOT NULL,
    sha256 TEXT,
    created_at TEXT NOT NULL,
    UNIQUE (step_run_id, call_seq, ord)
);
INSERT INTO prompt_parts_0028 (id, step_run_id, call_seq, ord, slot, kind, label, taint, text, bytes, sha256, created_at)
    SELECT id, step_run_id, call_seq, ord, slot, kind, label, taint, text, bytes, sha256, created_at
    FROM prompt_parts;
DROP TABLE prompt_parts;
ALTER TABLE prompt_parts_0028 RENAME TO prompt_parts;

-- Append-only, like the audit log: the journal is a record of what was sent.
CREATE TRIGGER prompt_parts_no_update BEFORE UPDATE ON prompt_parts
BEGIN SELECT RAISE(ABORT, 'prompt_parts is append-only'); END;
CREATE TRIGGER prompt_parts_no_delete BEFORE DELETE ON prompt_parts
BEGIN SELECT RAISE(ABORT, 'prompt_parts is append-only'); END;

-- Nor is a part replaced: an `INSERT OR REPLACE` over an existing
-- (step run, call, ord) deletes without firing a DELETE trigger, so an insert
-- that meets an existing row is refused (as 0008's `inbox_items_never_replaced`).
CREATE TRIGGER prompt_parts_never_replaced BEFORE INSERT ON prompt_parts
WHEN EXISTS (
    SELECT 1 FROM prompt_parts
    WHERE id = NEW.id OR (step_run_id = NEW.step_run_id AND call_seq = NEW.call_seq AND ord = NEW.ord)
)
BEGIN SELECT RAISE(ABORT, 'prompt_parts is append-only: a part is never replaced'); END;
