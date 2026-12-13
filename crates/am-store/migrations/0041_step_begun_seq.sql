-- 0041: every step attempt counts toward the run's step cap (epic 4 story
-- 31; owner answer to PR 161, question 5, 2026-12-13; AD-8, AD-9, RULE-11).
--
-- An attempt begins the first time its row leaves `queued` for anything but
-- `cancelled`: it starts (a gate starts as it waits on a person), or a
-- fan-in begins waiting on its branches. (An attempt the engine fails
-- before it starts stays queued, and its run ends.) `begun_seq` is its place among the run's attempts,
-- 1, 2, .. in the order they begin, given once by the trigger below: a row
-- that waits and runs again (a resume, a Raise once) keeps its number, and
-- a queued row cancelled never gets one. The writer's one writer thread
-- makes the order strict. A later rebuild of `step_runs` must recreate the
-- trigger.
ALTER TABLE step_runs ADD COLUMN begun_seq INTEGER;

-- The attempts already begun, numbered per run by when they began (as near
-- as the row tells: its start, else its last change), then by insertion
-- order. A cancelled row counts when it had begun: it started, or it was a
-- fan-in waiting on its branches.
UPDATE step_runs SET begun_seq = (
    SELECT n FROM (
        SELECT id, ROW_NUMBER() OVER (
            PARTITION BY run_id ORDER BY COALESCE(started_at, updated_at), rowid
        ) AS n
        FROM step_runs
        WHERE status NOT IN ('queued', 'cancelled')
           OR (status = 'cancelled' AND (started_at IS NOT NULL OR join_deadline IS NOT NULL))
    ) AS begun WHERE begun.id = step_runs.id
);

CREATE INDEX step_runs_begun ON step_runs (run_id, begun_seq);

CREATE TRIGGER step_runs_begun AFTER UPDATE OF status ON step_runs
WHEN NEW.begun_seq IS NULL AND NEW.status NOT IN ('queued', 'cancelled')
BEGIN
    UPDATE step_runs SET begun_seq = (
        SELECT COALESCE(MAX(begun_seq), 0) + 1 FROM step_runs WHERE run_id = NEW.run_id
    ) WHERE id = NEW.id;
END;

CREATE TRIGGER step_runs_begun_fixed BEFORE UPDATE OF begun_seq ON step_runs
WHEN OLD.begun_seq IS NOT NULL AND NEW.begun_seq IS NOT OLD.begun_seq
BEGIN SELECT RAISE(ABORT, 'an attempt''s place among the run''s begun attempts never changes'); END;
