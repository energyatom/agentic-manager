-- 0039: event triggers between workflows, chain context and the chain
-- budget scope (epic 4 story 15; AD-9, AD-10, AD-18, AD-44).
--
-- 1. `triggers` holds event triggers beside schedules (additive columns):
--    an event trigger has `event_on` (`document_updated:<id>`,
--    `step_completed:<workflow>/<step>`, `workflow_completed:<id>`), its
--    `only_if`, whether its source is another team's (`cross_team`, which
--    only a confirmed resume activates) and the company's
--    `max_chain_depth` when it was synced; its `cron` and `tz` are ''.
-- 2. `trigger_chains`: one row per run in a chain (AD-44's chain context):
--    the chain id, the run's depth, the workflows from the root in order,
--    the run it came from, the chain's taint (it only rises) and the depth
--    limit of a chain a trigger started.
-- 3. `budget_breaches` is rebuilt (SQLite's own procedure, as 0035 did)
--    only to widen its `scope` CHECK with `chain` (AD-9's chain scope).
--    Every row keeps every column; the rows are counted before the copy
--    and after the rename, and a TEMP-table CHECK fails the step (and its
--    transaction) when the counts differ. `budget_raises` is not widened:
--    a chain cap is never raised once.

ALTER TABLE triggers ADD COLUMN event_on TEXT;
ALTER TABLE triggers ADD COLUMN only_if TEXT CHECK (only_if IS NULL OR only_if IN ('succeeded', 'any'));
ALTER TABLE triggers ADD COLUMN cross_team INTEGER NOT NULL DEFAULT 0 CHECK (cross_team IN (0, 1));
ALTER TABLE triggers ADD COLUMN max_chain_depth INTEGER CHECK (max_chain_depth IS NULL OR max_chain_depth BETWEEN 1 AND 5);

CREATE INDEX triggers_event_on ON triggers (event_on);

CREATE TABLE trigger_chains (
    run_id TEXT PRIMARY KEY REFERENCES runs(id),
    chain_id TEXT NOT NULL,
    depth INTEGER NOT NULL CHECK (depth >= 1),
    workflows TEXT NOT NULL,
    parent_run TEXT REFERENCES runs(id),
    taint INTEGER NOT NULL DEFAULT 0 CHECK (taint IN (0, 1)),
    max_depth INTEGER CHECK (max_depth IS NULL OR max_depth BETWEEN 1 AND 5),
    created_at TEXT NOT NULL,
    CHECK ((depth = 1) = (parent_run IS NULL))
);

CREATE INDEX trigger_chains_chain ON trigger_chains (chain_id, depth);

CREATE TRIGGER trigger_chains_no_delete BEFORE DELETE ON trigger_chains
BEGIN SELECT RAISE(ABORT, 'a chain row is never deleted'); END;
CREATE TRIGGER trigger_chains_taint_rises BEFORE UPDATE OF taint ON trigger_chains
WHEN NEW.taint < OLD.taint
BEGIN SELECT RAISE(ABORT, 'a chain''s taint never clears'); END;
CREATE TRIGGER trigger_chains_fixed BEFORE UPDATE OF run_id, chain_id, depth, workflows, parent_run, max_depth, created_at ON trigger_chains
BEGIN SELECT RAISE(ABORT, 'a chain row never changes but for its taint rising'); END;

-- An event coalesced into a queued run of another chain: that run's chain
-- takes the source run's chain too (its workflows, its depth), so a loop
-- cannot restart through a coalesce. Never deleted or changed.
CREATE TABLE trigger_chain_merges (
    run_id TEXT NOT NULL REFERENCES runs(id),
    source_run TEXT NOT NULL REFERENCES runs(id),
    created_at TEXT NOT NULL,
    PRIMARY KEY (run_id, source_run)
);
CREATE TRIGGER trigger_chain_merges_no_delete BEFORE DELETE ON trigger_chain_merges
BEGIN SELECT RAISE(ABORT, 'a chain merge is never deleted'); END;
CREATE TRIGGER trigger_chain_merges_fixed BEFORE UPDATE ON trigger_chain_merges
BEGIN SELECT RAISE(ABORT, 'a chain merge never changes'); END;

CREATE TEMP TABLE budget_breaches_0039_before (n INTEGER NOT NULL);
INSERT INTO budget_breaches_0039_before (n) SELECT COUNT(*) FROM budget_breaches;

CREATE TABLE budget_breaches_0039 (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs(id),
    step_run_id TEXT NOT NULL UNIQUE REFERENCES step_runs(id),
    item_id TEXT NOT NULL REFERENCES inbox_items(id),
    scope TEXT NOT NULL CHECK (scope IN ('call', 'step', 'run', 'seat_run', 'seat_week',
        'seat_month', 'workflow_week', 'workflow_month', 'company_week', 'chain')),
    scope_key TEXT NOT NULL,
    period TEXT NOT NULL,
    spend_micro INTEGER NOT NULL CHECK (spend_micro >= 0),
    reservation_micro INTEGER NOT NULL CHECK (reservation_micro >= 0),
    cap_micro INTEGER NOT NULL CHECK (cap_micro >= 0),
    currency TEXT NOT NULL,
    created_at TEXT NOT NULL
);

INSERT INTO budget_breaches_0039 (id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at)
SELECT id, run_id, step_run_id, item_id, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at
FROM budget_breaches ORDER BY rowid;

DROP TABLE budget_breaches;
ALTER TABLE budget_breaches_0039 RENAME TO budget_breaches;

CREATE INDEX budget_breaches_run ON budget_breaches (run_id, scope, scope_key, period);

CREATE TRIGGER budget_breaches_fixed BEFORE UPDATE ON budget_breaches
BEGIN SELECT RAISE(ABORT, 'a budget breach record never changes'); END;
CREATE TRIGGER budget_breaches_no_delete BEFORE DELETE ON budget_breaches
BEGIN SELECT RAISE(ABORT, 'a budget breach record is never deleted'); END;

CREATE TEMP TABLE budget_breaches_0039_check (ok INTEGER NOT NULL CHECK (ok = 1));
INSERT INTO budget_breaches_0039_check (ok)
SELECT (SELECT n FROM budget_breaches_0039_before) = (SELECT COUNT(*) FROM budget_breaches);

DROP TABLE budget_breaches_0039_check;
DROP TABLE budget_breaches_0039_before;
