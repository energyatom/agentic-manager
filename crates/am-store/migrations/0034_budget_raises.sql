-- 0034: Raise once (epic 4 story 3; AD-8, AD-9, AD-15, AD-28; RULE-11).
--
-- Additive and forward-only: one new table, its index and its integrity
-- triggers. Nothing is rewritten, moved or dropped.

-- A person's Raise once of a Budget ask: the breach's scope, key and
-- period, the cap it stopped at and the cap it was raised to, in the
-- breach's currency. One per item; it holds only for that exact scope,
-- key and period (it ends with the week or month, or with the run), and a
-- reservation in another currency never sees it. Never changed, never
-- deleted.
CREATE TABLE budget_raises (
    id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL UNIQUE REFERENCES inbox_items(id),
    run_id TEXT NOT NULL REFERENCES runs(id),
    scope TEXT NOT NULL CHECK (scope IN ('step', 'run', 'seat_run', 'seat_week',
        'seat_month', 'workflow_week', 'workflow_month', 'company_week')),
    scope_key TEXT NOT NULL,
    period TEXT NOT NULL,
    cap_micro INTEGER NOT NULL CHECK (cap_micro >= 0),
    raised_to_micro INTEGER NOT NULL CHECK (raised_to_micro > cap_micro),
    currency TEXT NOT NULL,
    raised_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX budget_raises_scope ON budget_raises (scope, scope_key, period);

CREATE TRIGGER budget_raises_fixed BEFORE UPDATE ON budget_raises
BEGIN SELECT RAISE(ABORT, 'a budget raise never changes'); END;
CREATE TRIGGER budget_raises_no_delete BEFORE DELETE ON budget_raises
BEGIN SELECT RAISE(ABORT, 'a budget raise is never deleted'); END;
