-- 0015: the tries of a turn and the queue of manual starts (epic 3 story 8;
-- AD-8, AD-9, AD-19, AD-25; owner Q1, Q6). Additive.
--
-- Every try of a model turn (its first try, a retry on the same link, or a
-- fallback to the next link) is its own `model_calls` row. The row says
-- which Account and model served it, its turn in the attempt and its kind,
-- all written by the reservation and never changed. A try that was left says
-- why (`left_reason`) and in which run-log words (`left_words`, the engine's
-- own, never a response body), written once, before or with its settlement.
-- Rows from before this version keep NULL in all six.
ALTER TABLE model_calls ADD COLUMN account TEXT;
ALTER TABLE model_calls ADD COLUMN model TEXT;
ALTER TABLE model_calls ADD COLUMN turn INTEGER;
ALTER TABLE model_calls ADD COLUMN try_kind TEXT
    CHECK (try_kind IS NULL OR try_kind IN ('first', 'retry', 'fallback'));
ALTER TABLE model_calls ADD COLUMN left_reason TEXT
    CHECK (left_reason IS NULL OR left_reason IN ('transient', 'error', 'timeout', 'refusal', 'breaker'));
ALTER TABLE model_calls ADD COLUMN left_words TEXT;

-- The try columns are set only by the reservation.
CREATE TRIGGER model_calls_try_fixed BEFORE UPDATE ON model_calls
WHEN NEW.account IS NOT OLD.account
  OR NEW.model IS NOT OLD.model
  OR NEW.turn IS NOT OLD.turn
  OR NEW.try_kind IS NOT OLD.try_kind
BEGIN SELECT RAISE(ABORT, 'a try''s Account, model, turn and kind are set at its reservation and never change'); END;

-- Why a try was left is set once, while the call is open; never after it
-- settled (a served try is never marked left later), and never changed. Its
-- run-log words may come once after its settlement, when the retry it
-- waited for was sent or not (review R9).
CREATE TRIGGER model_calls_left_once BEFORE UPDATE ON model_calls
WHEN (NEW.left_reason IS NOT OLD.left_reason
      AND (OLD.settled_at IS NOT NULL OR OLD.left_reason IS NOT NULL))
  OR (NEW.left_words IS NOT OLD.left_words
      AND (OLD.left_words IS NOT NULL
        OR (OLD.settled_at IS NOT NULL AND OLD.left_reason IS NULL)))
BEGIN SELECT RAISE(ABORT, 'why a try was left is set once, before it settles, and never changes'); END;

-- A run is `queued` only as the queue command inserts it; no run moves back
-- to `queued`.
CREATE TRIGGER runs_never_requeued BEFORE UPDATE OF status ON runs
WHEN NEW.status = 'queued' AND OLD.status IS NOT 'queued'
BEGIN SELECT RAISE(ABORT, 'a run is queued only when it is created queued'); END;
