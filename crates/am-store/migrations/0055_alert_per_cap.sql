-- 0055 (epic org-seats-ui story 6; DR-328; RULE-11): the 80% alert is once
-- per scope, key, period and cap, so a cap a person raised alerts again at
-- 80% of the raised one. `budget_alerts` is rebuilt only to widen its
-- UNIQUE; every row is kept as it is, counted before the copy and after the
-- rename, and a difference fails the step.
CREATE TEMP TABLE budget_alerts_0055_before (n INTEGER NOT NULL);
INSERT INTO budget_alerts_0055_before (n) SELECT COUNT(*) FROM budget_alerts;

CREATE TABLE budget_alerts_0055 (
    id TEXT PRIMARY KEY,
    scope TEXT NOT NULL CHECK (scope IN ('step', 'run', 'seat_run', 'seat_week',
        'seat_month', 'workflow_week', 'workflow_month', 'company_week')),
    scope_key TEXT NOT NULL,
    period TEXT NOT NULL,
    spend_micro INTEGER NOT NULL CHECK (spend_micro >= 0),
    cap_micro INTEGER NOT NULL CHECK (cap_micro >= 0),
    currency TEXT NOT NULL,
    run_id TEXT,
    created_at TEXT NOT NULL,
    UNIQUE (scope, scope_key, period, cap_micro)
);

INSERT INTO budget_alerts_0055 (id, scope, scope_key, period, spend_micro, cap_micro, currency, run_id, created_at)
SELECT id, scope, scope_key, period, spend_micro, cap_micro, currency, run_id, created_at
FROM budget_alerts ORDER BY rowid;

DROP TABLE budget_alerts;
ALTER TABLE budget_alerts_0055 RENAME TO budget_alerts;

CREATE TRIGGER budget_alerts_fixed BEFORE UPDATE ON budget_alerts
BEGIN SELECT RAISE(ABORT, 'a budget alert never changes'); END;

CREATE TRIGGER budget_alerts_no_delete BEFORE DELETE ON budget_alerts
BEGIN SELECT RAISE(ABORT, 'budget alerts are never deleted'); END;

CREATE TEMP TABLE budget_alerts_0055_check (ok INTEGER NOT NULL CHECK (ok = 1));
INSERT INTO budget_alerts_0055_check (ok)
SELECT (SELECT n FROM budget_alerts_0055_before) = (SELECT COUNT(*) FROM budget_alerts);

DROP TABLE budget_alerts_0055_check;
DROP TABLE budget_alerts_0055_before;
