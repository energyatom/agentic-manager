-- 0019: `agentic stop` cancels running runs (epic 3 story 11; AD-7, AD-8,
-- AD-9, AD-20, AD-28 as amended 2026-12-02; owner answers 2026-12-02: Q2
-- "release at zero only when the journal proves the call was never sent";
-- a run waiting at a gate is cancelled and its item closed "run cancelled").
--
-- Additive and forward-only: three columns on `inbox_items`, one on
-- `model_calls`, and their triggers. 0008's "a resolved item never changes"
-- is made again with one exception, its close; nothing else of 0008, 0013,
-- 0015 or 0018 changes. AD-7's pre-migration copy is taken first. Rows
-- from before this version keep NULL in every new column: an old call has
-- no `sent` mark (uncertain: it is never released), an old item no close.

-- ---------------------------------------------------------------- the sent mark

-- Whether the call may have reached its provider: `no` from its
-- reservation, `yes` once the engine committed that it is about to send it
-- (before `provider.stream`, AD-8). NULL on a call from before 0019.
ALTER TABLE model_calls ADD COLUMN sent TEXT CHECK (sent IS NULL OR sent IN ('no', 'yes'));

-- A call is made unsent (or, from an older writer, with no mark).
CREATE TRIGGER model_calls_sent_on_insert BEFORE INSERT ON model_calls
WHEN NEW.sent IS NOT NULL AND NEW.sent IS NOT 'no'
BEGIN SELECT RAISE(ABORT, 'a model call is reserved unsent'); END;

-- The mark moves once, `no` to `yes`, while the call is open; never back,
-- never to none, never on a call that settled or was released.
CREATE TRIGGER model_calls_sent_once BEFORE UPDATE OF sent ON model_calls
WHEN NEW.sent IS NOT OLD.sent
  AND (OLD.sent IS NOT 'no' OR NEW.sent IS NOT 'yes' OR OLD.settled <> 0)
BEGIN SELECT RAISE(ABORT, 'a call''s sent mark goes from no to yes once, while it is open, and never back'); END;

-- A call is released (settled at zero) only when the journal proves it was
-- never sent (owner Q2); a released call stays released.
CREATE TRIGGER model_calls_released_only_unsent BEFORE UPDATE OF status ON model_calls
WHEN NEW.status = 'released' AND OLD.status IS NOT 'released'
  AND (OLD.sent IS NOT 'no' OR NEW.sent IS NOT 'no' OR OLD.settled <> 0)
BEGIN SELECT RAISE(ABORT, 'a call is released only while it is open and its sent mark is no'); END;

CREATE TRIGGER model_calls_released_stays BEFORE UPDATE OF status ON model_calls
WHEN OLD.status = 'released' AND NEW.status IS NOT 'released'
BEGIN SELECT RAISE(ABORT, 'a released call stays released'); END;

-- ---------------------------------------------------------------- the close

-- An item closed by a person's stop (AD-28 as amended): `run_cancelled`,
-- when, and by whom (the actor as JSON, as `resolved_by` holds one). A
-- close decides nothing: status, decision, note, choice and resolver stay
-- as they were.
ALTER TABLE inbox_items ADD COLUMN closed TEXT CHECK (closed IS NULL OR closed IN ('run_cancelled'));
ALTER TABLE inbox_items ADD COLUMN closed_at TEXT;
ALTER TABLE inbox_items ADD COLUMN closed_by TEXT;

-- An item is made open.
CREATE TRIGGER inbox_items_made_unclosed BEFORE INSERT ON inbox_items
WHEN NEW.closed IS NOT NULL OR NEW.closed_at IS NOT NULL OR NEW.closed_by IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an Inbox item is made with no close'); END;

-- 0008's trigger, made again: a resolved item never changes, but for its
-- one close.
DROP TRIGGER inbox_items_resolved_never_change;
CREATE TRIGGER inbox_items_resolved_never_change BEFORE UPDATE ON inbox_items
WHEN OLD.status = 'resolved' AND (
       OLD.closed IS NOT NULL
    OR NEW.closed IS NULL
    OR NEW.status IS NOT OLD.status
    OR NEW.decision IS NOT OLD.decision
    OR NEW.note IS NOT OLD.note
    OR NEW.resolved_at IS NOT OLD.resolved_at
    OR NEW.resolved_by IS NOT OLD.resolved_by
    OR NEW.taint IS NOT OLD.taint
    OR NEW.choices IS NOT OLD.choices
    OR NEW.choice IS NOT OLD.choice
)
BEGIN SELECT RAISE(ABORT, 'a resolved Inbox item never changes'); END;

-- A closed item never changes again: it is never resolved, answered,
-- re-closed or reopened.
CREATE TRIGGER inbox_items_closed_never_change BEFORE UPDATE ON inbox_items
WHEN OLD.closed IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an Inbox item closed by a stop never changes'); END;

-- A close is set once, whole, with nothing else changed, on an item whose
-- run has not finished (the stop's own transaction finishes it after).
CREATE TRIGGER inbox_items_close_once BEFORE UPDATE OF closed, closed_at, closed_by ON inbox_items
WHEN (NEW.closed IS NOT OLD.closed OR NEW.closed_at IS NOT OLD.closed_at OR NEW.closed_by IS NOT OLD.closed_by)
  AND (
       OLD.closed IS NOT NULL
    OR NEW.closed IS NULL
    OR NEW.closed_at IS NULL
    OR NEW.closed_by IS NULL
    OR NEW.status IS NOT OLD.status
    OR NEW.decision IS NOT OLD.decision
    OR NEW.note IS NOT OLD.note
    OR NEW.resolved_at IS NOT OLD.resolved_at
    OR NEW.resolved_by IS NOT OLD.resolved_by
    OR NEW.choice IS NOT OLD.choice
    OR EXISTS (
        SELECT 1 FROM runs
        WHERE id = OLD.run_id
          AND (finished_at IS NOT NULL OR status IN ('succeeded', 'failed', 'cancelled'))
    )
  )
BEGIN SELECT RAISE(ABORT, 'an Inbox item is closed once, whole, decided nothing, while its run is unfinished'); END;

-- An overflow whose Question was closed is never applied.
CREATE TRIGGER context_overflows_never_applied_when_closed BEFORE UPDATE OF applied_at ON context_overflows
WHEN NEW.applied_at IS NOT NULL
  AND EXISTS (SELECT 1 FROM inbox_items WHERE id = OLD.item_id AND closed IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'the answer to a Question closed by a stop is never applied'); END;
