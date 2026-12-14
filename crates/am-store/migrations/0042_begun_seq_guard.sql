-- 0042: only 0041's numbering gives an attempt its place (DR-340; epic 4
-- story 31 review, low; AD-7, AD-9, RULE-11).
--
-- Forward-only. 0041's `step_runs_begun_fixed` keeps a place once given,
-- but a write that set `begun_seq` while it was NULL was not refused: a
-- row given a number out of order, or before it began, would never be
-- numbered by the trigger, and the step cap would undercount. No code
-- writes the column; these triggers refuse it anyway.
--
-- An insert never carries a place (an attempt is inserted queued: 0010 and
-- 0020's `step_runs_inserted_queued`).
-- A write that sets a NULL place is allowed only as 0041's trigger makes
-- it: on a row that has begun (not `queued`, not `cancelled`), with the
-- run's next number. The trigger's own update passes (it is that write);
-- a write that sets the status and that very number together is the same
-- write and passes too. A later rebuild of `step_runs` must recreate these
-- triggers with 0041's.
CREATE TRIGGER step_runs_begun_not_inserted BEFORE INSERT ON step_runs
WHEN NEW.begun_seq IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an attempt is inserted with no place; it gets one when it begins'); END;

CREATE TRIGGER step_runs_begun_given_in_order BEFORE UPDATE OF begun_seq ON step_runs
WHEN OLD.begun_seq IS NULL AND NEW.begun_seq IS NOT NULL
 AND (NEW.status IN ('queued', 'cancelled')
      OR NEW.begun_seq IS NOT (
          SELECT COALESCE(MAX(begun_seq), 0) + 1 FROM step_runs WHERE run_id = NEW.run_id
      ))
BEGIN SELECT RAISE(ABORT, 'an attempt gets its place only when it begins, as the run''s next'); END;
