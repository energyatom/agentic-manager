-- 0017: a seat's document writes (epic 3 story 20, "Seats save documents
-- with write_document"; AD-7, AD-8, AD-10, AD-29, AD-35 as amended
-- 2026-12-01).
--
-- Additive and forward-only: one new table, one new column (NULL on every
-- old version: its text is its attempt's output, 3.21) and their triggers,
-- plus the replacement of 0010's `tool_calls_engine_result_needs_its_write`
-- by a strict superset that also admits a `write_document` engine result
-- with its record. Nothing is rewritten, moved or dropped; AD-7's
-- pre-migration copy is taken first.

-- One record per successful `write_document` call (AD-8: keyed by step
-- run and call sequence), holding the checked Markdown once (AD-29: the
-- committed record of that one call; a version references it and copies
-- nothing). `taint` is the write's, raised to the attempt's at call time;
-- the version takes the attempt's at its finish.
CREATE TABLE document_writes (
    tool_call_id TEXT NOT NULL UNIQUE REFERENCES tool_calls(id),
    step_run_id TEXT NOT NULL REFERENCES step_runs(id),
    call_seq INTEGER NOT NULL CHECK (call_seq >= 1),
    document_id TEXT NOT NULL,
    markdown TEXT NOT NULL,
    bytes INTEGER NOT NULL CHECK (bytes >= 1),
    taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
    created_at TEXT NOT NULL,
    PRIMARY KEY (step_run_id, call_seq)
);

-- Append-only: a record never changes or goes.
CREATE TRIGGER document_writes_no_update BEFORE UPDATE ON document_writes
BEGIN SELECT RAISE(ABORT, 'document_writes is append-only'); END;
CREATE TRIGGER document_writes_no_delete BEFORE DELETE ON document_writes
BEGIN SELECT RAISE(ABORT, 'document_writes is append-only'); END;

-- Nor is one replaced (the 3.5 lesson): an insert meeting an existing key,
-- rowid or tool call is refused.
CREATE TRIGGER document_writes_never_replaced BEFORE INSERT ON document_writes
WHEN EXISTS (
    SELECT 1 FROM document_writes
    WHERE rowid = NEW.rowid OR tool_call_id = NEW.tool_call_id
       OR (step_run_id = NEW.step_run_id AND call_seq = NEW.call_seq)
)
BEGIN SELECT RAISE(ABORT, 'document_writes is append-only: a record is never replaced'); END;

-- A record answers its own issued `write_document` call at its key, writes
-- the document its attempt journaled when it started (AD-29), and carries
-- at least the attempt's taint (AD-10: a mark never lowers).
CREATE TRIGGER document_writes_answer_their_call BEFORE INSERT ON document_writes
WHEN NOT EXISTS (
    SELECT 1 FROM tool_calls
    WHERE id = NEW.tool_call_id AND step_run_id = NEW.step_run_id AND call_seq = NEW.call_seq
      AND tool = 'write_document' AND status = 'issued'
)
OR NOT EXISTS (
    SELECT 1 FROM step_runs
    WHERE id = NEW.step_run_id AND writes_document = NEW.document_id AND status = 'running'
      AND taint <= NEW.taint
)
BEGIN SELECT RAISE(ABORT, 'a document write answers its own issued write_document call and writes the document its running attempt journaled, with at least its taint'); END;

-- A version's source (D4): the call sequence of its attempt's newest
-- record of its document, or NULL (its attempt's output) when the attempt
-- made none; a version from a record carries at least that record's taint
-- (review round 1, R2: defence in depth).
ALTER TABLE document_versions ADD COLUMN source_call_seq INTEGER;

CREATE TRIGGER document_versions_name_their_newest_write BEFORE INSERT ON document_versions
WHEN NEW.source_call_seq IS NOT (
    SELECT MAX(call_seq) FROM document_writes
    WHERE step_run_id = NEW.step_run_id AND document_id = NEW.document_id
)
OR (NEW.source_call_seq IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM document_writes
    WHERE step_run_id = NEW.step_run_id AND call_seq = NEW.source_call_seq AND bytes = NEW.bytes
      AND taint <= NEW.taint
))
BEGIN SELECT RAISE(ABORT, 'a version names its attempt''s newest write of its document, with at least its taint, or none when the attempt made none'); END;

-- An engine result answers only a table_write call whose row was written
-- (0010) or a write_document call whose record was written (0017).
DROP TRIGGER tool_calls_engine_result_needs_its_write;
CREATE TRIGGER tool_calls_engine_result_needs_its_write BEFORE UPDATE OF result_kind, result_label ON tool_calls
WHEN NEW.result_kind = 'engine' AND NOT (
    NEW.status = 'succeeded' AND (
        (
            NEW.tool = 'table_write'
            AND NEW.result_label IS 'tool:table_write'
            AND EXISTS (
                SELECT 1 FROM row_history
                WHERE step_run_id = NEW.step_run_id AND call_seq = NEW.call_seq AND tool_call_id = NEW.id
            )
        )
        OR (
            NEW.tool = 'write_document'
            AND NEW.result_label IS 'tool:write_document'
            AND EXISTS (
                SELECT 1 FROM document_writes
                WHERE step_run_id = NEW.step_run_id AND call_seq = NEW.call_seq AND tool_call_id = NEW.id
            )
        )
    )
)
BEGIN SELECT RAISE(ABORT, 'an engine result answers only a table_write call whose row was written or a write_document call whose record was written'); END;
