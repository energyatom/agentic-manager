-- 0036: a person closes the Review item a refused review left behind (epic 4
-- story 30; DR-293, DR-320; AD-7, AD-28, AD-42; owner 2026-12-12: an
-- additive migration, Human-only close).
--
-- Story 4.28's refusal ends the hold `failed` and leaves the person's Review
-- item open, where no decision on it is possible. 0019's `closed` takes
-- `run_cancelled` only, and SQLite cannot widen a CHECK without rebuilding
-- the table, so this close has its own three columns; every reader sees it
-- as `closed = 'review_refused'`. Additive and forward-only: no row changes,
-- no old trigger changes. AD-7's pre-migration copy is taken first.
ALTER TABLE inbox_items ADD COLUMN closed_refused TEXT CHECK (closed_refused IS NULL OR closed_refused = 'review_refused');
ALTER TABLE inbox_items ADD COLUMN closed_refused_at TEXT;
ALTER TABLE inbox_items ADD COLUMN closed_refused_by TEXT;

-- An item is made open.
CREATE TRIGGER inbox_items_made_unrefused BEFORE INSERT ON inbox_items
WHEN NEW.closed_refused IS NOT NULL OR NEW.closed_refused_at IS NOT NULL OR NEW.closed_refused_by IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an Inbox item is made with no close'); END;

-- Once closed so, an item never changes: never resolved, re-closed or
-- reopened.
CREATE TRIGGER inbox_items_refused_never_change BEFORE UPDATE ON inbox_items
WHEN OLD.closed_refused IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an Inbox item closed after a refused review never changes'); END;

-- The close is set once, whole, by a person, with nothing else changed, and
-- only on an open Review item whose held hand-off's gate failed with no
-- verdict of the item.
CREATE TRIGGER inbox_items_close_refused_once BEFORE UPDATE OF closed_refused, closed_refused_at, closed_refused_by ON inbox_items
WHEN (NEW.closed_refused IS NOT OLD.closed_refused OR NEW.closed_refused_at IS NOT OLD.closed_refused_at OR NEW.closed_refused_by IS NOT OLD.closed_refused_by)
  AND (
       NEW.closed_refused IS NULL
    OR NEW.closed_refused_at IS NULL
    OR NEW.closed_refused_by IS NULL
    OR json_extract(NEW.closed_refused_by, '$.kind') IS NOT 'human'
    OR OLD.kind <> 'review'
    OR OLD.status <> 'open'
    OR OLD.closed IS NOT NULL
    OR OLD.expired_at IS NOT NULL
    OR NEW.status IS NOT OLD.status
    OR NEW.decision IS NOT OLD.decision
    OR NEW.note IS NOT OLD.note
    OR NEW.resolved_at IS NOT OLD.resolved_at
    OR NEW.resolved_by IS NOT OLD.resolved_by
    OR NEW.taint IS NOT OLD.taint
    OR NEW.choice IS NOT OLD.choice
    OR NEW.closed IS NOT OLD.closed
    OR NEW.expired_at IS NOT OLD.expired_at
    OR NOT EXISTS (
        SELECT 1 FROM handoff_deliveries d JOIN step_runs p ON p.id = OLD.step_run_id
        WHERE d.id = OLD.review_delivery AND d.review = 'failed' AND p.status = 'failed'
    )
    OR EXISTS (SELECT 1 FROM review_verdicts WHERE item_id = OLD.id)
  )
BEGIN SELECT RAISE(ABORT, 'only the Review item a refused review left open is closed so, once, whole, by a person, deciding nothing'); END;
