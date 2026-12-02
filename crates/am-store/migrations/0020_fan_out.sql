-- 0020: parallel fan-out and fan-in with quorum and timeout (epic 3 story
-- 14; AD-7, AD-8 as amended 2026-12-02, AD-9, AD-20, AD-28, AD-40; owner
-- answers 2026-12-02: Q1 a fan-in Retry by a person only, for an attempt
-- that never started; DR-001, DR-002, DR-003).
--
-- A fan-out step's branches are step runs of their own, keyed by
-- `branch_key` (AD-8's word; '' on a step with no branch, so every older
-- row stays valid and the UNIQUE key stays useful: NULL would make it
-- useless). `UNIQUE (run_id, step_key, attempt)` from 0007 becomes
-- `UNIQUE (run_id, step_key, branch_key, attempt)`, which SQLite can only
-- do by rebuilding the table, as 0007 did (here by way of a plain copy,
-- below): the migrator runs this step with
-- foreign keys off, checks them before it commits, and takes AD-7's
-- pre-migration copy first. Every row is kept with every field.
--
-- The rebuild drops every trigger on the table; each is made again below
-- byte for byte, except the ones this story changes deliberately, each
-- named with its reason (the store test S1 compares them):
--   step_runs_never_replaced              keys an attempt on four parts (DR-001)
--   step_runs_identity_fixed              the branch key is part of the identity
--   step_runs_writes_set_at_start         a fan-in answered Continue journals its
--   step_runs_document_set_at_start         writes when it starts (DR-002, D7)
--   step_runs_waits_for_branches_from_queued   a fan-in Retry (owner Q1)
--   inbox_items_choices_made              the fan-in Question's three choices (D9)
-- SQLite's rename would re-check every trigger that names `step_runs`
-- (0011's, 0012's, 0017's) while the table is gone, so the rows go to a
-- plain copy, the table is made again under its own name, and the copy is
-- dropped.
-- Each row keeps its rowid (review round 1, item 9): `SELECT *` leaves it out.
CREATE TABLE step_runs_0019_rows AS SELECT rowid AS old_rowid, * FROM step_runs;
DROP TABLE step_runs;
CREATE TABLE step_runs (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs(id),
    step_key TEXT NOT NULL,
    seq INTEGER NOT NULL,
    attempt INTEGER NOT NULL DEFAULT 1 CHECK (attempt >= 1),
    status TEXT NOT NULL,
    output TEXT,
    taint INTEGER NOT NULL DEFAULT 0 CHECK (taint IN (0, 1)),
    updated_at TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    seat TEXT,
    writes_table TEXT,
    writes_document TEXT,
    -- The branch's seat (a config id: lowercase letters and digits joined
    -- by single hyphens), or '' for a step with no branch.
    branch_key TEXT NOT NULL DEFAULT '' CHECK (
        branch_key = ''
        OR (branch_key NOT GLOB '*[^a-z0-9-]*'
            AND branch_key NOT GLOB '-*'
            AND branch_key NOT GLOB '*-'
            AND branch_key NOT LIKE '%--%')
    ),
    -- A fan-in's persisted join deadline (UTC RFC 3339), set only when it
    -- enters `waiting_branches` (AD-40).
    join_deadline TEXT,
    -- Why an attempt ended, when a join ended it (AD-40): set once, with
    -- its move to `cancelled`.
    ended_reason TEXT CHECK (ended_reason IS NULL OR ended_reason = 'cancelled_at_join'),
    -- What cut a branch at its join (review round 1, item 4): the quorum
    -- (`MeetJoin`), the deadline, or a join the rows alone ended (a branch
    -- failure under `fail`, a quorum that can no longer be met). Set once,
    -- with `ended_reason`.
    cancel_reason TEXT CHECK (cancel_reason IS NULL
        OR cancel_reason IN ('cancelled_at_quorum', 'timed_out', 'cancelled')),
    -- A fan-in's join as `BeginFanOut` persisted it (review round 1, item
    -- 1): how many branches must succeed and `on_branch_failure`. Set once.
    join_need INTEGER CHECK (join_need IS NULL OR join_need >= 1),
    join_on_branch_failure TEXT CHECK (join_on_branch_failure IS NULL
        OR join_on_branch_failure IN ('fail', 'continue', 'ask')),
    UNIQUE (run_id, step_key, branch_key, attempt)
);
INSERT INTO step_runs (rowid, id, run_id, step_key, seq, attempt, status, output, taint, updated_at, started_at, finished_at, seat, writes_table, writes_document)
    SELECT old_rowid, id, run_id, step_key, seq, attempt, status, output, taint, updated_at, started_at, finished_at, seat, writes_table, writes_document FROM step_runs_0019_rows;
DROP TABLE step_runs_0019_rows;

-- ---------------------------------------------------------------- kept byte for byte

CREATE TRIGGER step_runs_taint_only_rises BEFORE UPDATE OF taint ON step_runs
WHEN NEW.taint < OLD.taint
BEGIN SELECT RAISE(ABORT, 'step_runs.taint only rises'); END;
CREATE TRIGGER step_runs_started_at_set_once BEFORE UPDATE OF started_at ON step_runs
WHEN OLD.started_at IS NOT NULL AND NEW.started_at IS NOT OLD.started_at
BEGIN SELECT RAISE(ABORT, 'an attempt''s start time is set once'); END;
CREATE TRIGGER step_runs_inserted_queued BEFORE INSERT ON step_runs
WHEN NEW.status IS NOT 'queued' OR NEW.seat IS NOT NULL OR NEW.writes_table IS NOT NULL
  OR NEW.started_at IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a new attempt is inserted only as queued, with no seat, table or start'); END;
CREATE TRIGGER step_runs_never_requeued BEFORE UPDATE OF status ON step_runs
WHEN NEW.status = 'queued' AND OLD.status IS NOT 'queued' AND OLD.status IS NOT 'waiting_branches'
BEGIN SELECT RAISE(ABORT, 'an attempt never goes back to queued'); END;
CREATE TRIGGER step_runs_requeued_only_unstarted BEFORE UPDATE OF status ON step_runs
WHEN NEW.status = 'queued' AND OLD.status = 'waiting_branches'
 AND (OLD.seat IS NOT NULL OR OLD.writes_table IS NOT NULL OR OLD.started_at IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'only an attempt that never started goes back to queued'); END;
CREATE TRIGGER step_runs_inserted_without_document BEFORE INSERT ON step_runs
WHEN NEW.writes_document IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a new attempt is inserted with no document; it journals one when it starts'); END;
CREATE TRIGGER step_runs_requeued_without_document BEFORE UPDATE OF status ON step_runs
WHEN NEW.status = 'queued' AND OLD.status = 'waiting_branches' AND OLD.writes_document IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'only an attempt that never started goes back to queued'); END;
CREATE TRIGGER step_runs_versioned_output_fixed BEFORE UPDATE OF output, status ON step_runs
WHEN EXISTS (SELECT 1 FROM document_versions WHERE step_run_id = OLD.id)
BEGIN SELECT RAISE(ABORT, 'a versioned attempt''s output and status never change'); END;

-- ---------------------------------------------------------------- changed deliberately

-- DR-001: an attempt is never replaced, keyed on its run, step, branch and
-- attempt (two branches of one step share the attempt number).
CREATE TRIGGER step_runs_never_replaced BEFORE INSERT ON step_runs
WHEN EXISTS (
    SELECT 1 FROM step_runs
    WHERE id = NEW.id OR rowid = NEW.rowid
       OR (run_id = NEW.run_id AND step_key = NEW.step_key AND branch_key = NEW.branch_key
           AND attempt = NEW.attempt)
)
BEGIN SELECT RAISE(ABORT, 'an attempt is never replaced'); END;

-- The branch key is part of an attempt's identity: set at insert, never
-- changed.
CREATE TRIGGER step_runs_identity_fixed BEFORE UPDATE ON step_runs
WHEN NEW.rowid IS NOT OLD.rowid OR NEW.id IS NOT OLD.id OR NEW.run_id IS NOT OLD.run_id
  OR NEW.step_key IS NOT OLD.step_key OR NEW.seq IS NOT OLD.seq OR NEW.attempt IS NOT OLD.attempt
  OR NEW.branch_key IS NOT OLD.branch_key
BEGIN SELECT RAISE(ABORT, 'an attempt''s identity never changes'); END;

-- DR-002 (D7): writes are set by the update that starts the attempt: from
-- `queued`, or, for a fan-in a person answered Continue (AD-8's Human edge
-- `waiting_human → running`) that never started, from that never-started
-- `running` (no start time and no writes yet), only while a person's
-- Continue on it is resolved and not closed (review round 1, item 8).
-- Never over writes already set.
CREATE TRIGGER step_runs_writes_set_at_start BEFORE UPDATE OF seat, writes_table ON step_runs
WHEN NOT (
       (OLD.status = 'queued' AND NEW.status = 'running')
    OR (OLD.status = 'running' AND NEW.status = 'running' AND OLD.started_at IS NULL
        AND EXISTS (SELECT 1 FROM inbox_items i WHERE i.step_run_id = OLD.id
                    AND i.kind = 'question' AND i.status = 'resolved'
                    AND i.choice = 'continue_with_finished' AND i.closed IS NULL
                    AND json_extract(i.resolved_by, '$.kind') = 'human')
        AND OLD.writes_document IS NULL)
  )
  OR OLD.seat IS NOT NULL OR OLD.writes_table IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an attempt''s writes are set only when it starts'); END;

CREATE TRIGGER step_runs_document_set_at_start BEFORE UPDATE OF writes_document ON step_runs
WHEN NEW.writes_document IS NOT OLD.writes_document AND (
    NOT (
           (OLD.status = 'queued' AND NEW.status = 'running')
        OR (OLD.status = 'running' AND NEW.status = 'running' AND OLD.started_at IS NULL
            AND EXISTS (SELECT 1 FROM inbox_items i WHERE i.step_run_id = OLD.id
                        AND i.kind = 'question' AND i.status = 'resolved'
                        AND i.choice = 'continue_with_finished' AND i.closed IS NULL
                        AND json_extract(i.resolved_by, '$.kind') = 'human')
            AND OLD.seat IS NULL AND OLD.writes_table IS NULL)
    )
    OR OLD.writes_document IS NOT NULL
)
BEGIN SELECT RAISE(ABORT, 'an attempt''s document is set only when it starts, and never changed'); END;

-- Owner Q1 (AD-8 as amended): an attempt waits for branches from `queued`
-- (a fan-in's `BeginFanOut`), or from a never-started `waiting_human` (a
-- fan-in a person answered Retry); from nowhere else.
CREATE TRIGGER step_runs_waits_for_branches_from_queued BEFORE UPDATE OF status ON step_runs
WHEN NEW.status = 'waiting_branches' AND OLD.status IS NOT 'waiting_branches' AND OLD.status IS NOT 'queued'
  AND NOT (OLD.status = 'waiting_human' AND OLD.started_at IS NULL AND OLD.seat IS NULL
           AND OLD.writes_table IS NULL AND OLD.writes_document IS NULL)
BEGIN SELECT RAISE(ABORT, 'an attempt waits for branches only from queued, or from waiting_human on a fan-in Retry when it never started'); END;

-- ---------------------------------------------------------------- new guards

-- A new attempt has no deadline, no join and no end reason.
CREATE TRIGGER step_runs_inserted_without_join BEFORE INSERT ON step_runs
WHEN NEW.join_deadline IS NOT NULL OR NEW.ended_reason IS NOT NULL OR NEW.cancel_reason IS NOT NULL
  OR NEW.join_need IS NOT NULL OR NEW.join_on_branch_failure IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a new attempt is inserted with no join deadline, no join and no end reason'); END;

-- A fan-in's join (need and policy) is set once, by `BeginFanOut`'s move
-- `queued → waiting_branches` (review round 1, item 1).
CREATE TRIGGER step_runs_join_set_once BEFORE UPDATE OF join_need, join_on_branch_failure ON step_runs
WHEN (NEW.join_need IS NOT OLD.join_need OR NEW.join_on_branch_failure IS NOT OLD.join_on_branch_failure)
  AND NOT (OLD.join_need IS NULL AND OLD.join_on_branch_failure IS NULL
           AND OLD.status = 'queued' AND NEW.status = 'waiting_branches'
           AND NEW.join_need IS NOT NULL AND NEW.join_on_branch_failure IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'a fan-in''s join is set once, when it begins waiting for branches'); END;

-- A deadline is set only by the move into `waiting_branches` (AD-40):
-- `BeginFanOut`, or a Retry's new deadline; never changed while it waits.
CREATE TRIGGER step_runs_join_deadline_on_wait BEFORE UPDATE OF join_deadline ON step_runs
WHEN NEW.join_deadline IS NOT OLD.join_deadline
  AND NOT (NEW.status = 'waiting_branches' AND OLD.status IS NOT 'waiting_branches'
           AND NEW.join_deadline IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'a join deadline is set only when an attempt enters waiting_branches'); END;

-- `cancelled_at_join` is set once, with the attempt's move to `cancelled`.
CREATE TRIGGER step_runs_ended_reason_once BEFORE UPDATE OF ended_reason, cancel_reason ON step_runs
WHEN (NEW.ended_reason IS NOT OLD.ended_reason OR NEW.cancel_reason IS NOT OLD.cancel_reason)
  AND (OLD.ended_reason IS NOT NULL OR OLD.cancel_reason IS NOT NULL
       OR NEW.status IS NOT 'cancelled' OR OLD.status = 'cancelled')
BEGIN SELECT RAISE(ABORT, 'an attempt''s end reason is set once, when it is cancelled'); END;

-- ---------------------------------------------------------------- the fan-in Question

DROP TRIGGER inbox_items_choices_made;
CREATE TRIGGER inbox_items_choices_made BEFORE INSERT ON inbox_items
WHEN NEW.choice IS NOT NULL
  OR (NEW.choices IS NOT NULL AND (
        NEW.kind <> 'question'
     OR NOT json_valid(NEW.choices)
     OR json_type(NEW.choices) <> 'array'
     OR json_array_length(NEW.choices) = 0
     OR EXISTS (
          SELECT 1 FROM json_each(NEW.choices)
          WHERE value NOT IN ('split_input', 'use_fallback', 'continue_with_finished', 'retry_branches', 'fail_run')
             OR type <> 'text'
        )
     OR (SELECT COUNT(*) FROM json_each(NEW.choices))
          <> (SELECT COUNT(DISTINCT value) FROM json_each(NEW.choices))
     -- The overflow's choices and the fan-in's never mix (review round 1).
     OR (EXISTS (SELECT 1 FROM json_each(NEW.choices) WHERE value IN ('split_input', 'use_fallback'))
         AND EXISTS (SELECT 1 FROM json_each(NEW.choices)
                     WHERE value IN ('continue_with_finished', 'retry_branches', 'fail_run')))
  ))
BEGIN SELECT RAISE(ABORT, 'a Question offers its choices when it is made, each a known id once, and is made with none chosen'); END;
