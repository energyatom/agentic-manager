-- 0056 (epic org-seats-ui story 7; R12; AD-9, AD-37): what a run was
-- estimated at when it started, written in the transaction that starts it
-- and never changed, and whether a run is real or a dry run. Every run so
-- far is real; only epic 10 writes `dry_run`.
CREATE TABLE run_estimates (
    run_id TEXT PRIMARY KEY REFERENCES runs(id),
    low_micro INTEGER NOT NULL CHECK (low_micro >= 0),
    high_micro INTEGER NOT NULL,
    currency TEXT NOT NULL,
    based_on_runs INTEGER NOT NULL CHECK (based_on_runs >= 0),
    rate_snapshot TEXT NOT NULL,
    created_at TEXT NOT NULL,
    CHECK (high_micro >= low_micro)
);

CREATE TRIGGER run_estimates_fixed BEFORE UPDATE ON run_estimates
BEGIN SELECT RAISE(ABORT, 'a run''s estimate never changes'); END;

CREATE TRIGGER run_estimates_no_delete BEFORE DELETE ON run_estimates
BEGIN SELECT RAISE(ABORT, 'run estimates are never deleted'); END;

ALTER TABLE runs ADD COLUMN mode TEXT NOT NULL DEFAULT 'real'
    CHECK (mode IN ('real', 'dry_run'));

CREATE TRIGGER runs_mode_fixed BEFORE UPDATE OF mode ON runs
WHEN NEW.mode IS NOT OLD.mode
BEGIN SELECT RAISE(ABORT, 'a run never changes its mode'); END;
