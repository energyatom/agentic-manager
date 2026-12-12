-- 0033: caps reserve against every scope (epic 4 story 2; AD-8, AD-9,
-- AD-40; RULE-11).
--
-- Additive and forward-only: one new ledger column (NULL on every old row,
-- no backfill), two indexes, three new tables and their integrity
-- triggers. Nothing is rewritten, moved or dropped.

-- The company-local budget month (`YYYY-MM`) a reservation was made in,
-- journaled with its week; it never changes once written. A row from
-- before 0033 has none and counts toward every month its week overlaps.
ALTER TABLE ledger ADD COLUMN month TEXT;

CREATE TRIGGER ledger_month_fixed BEFORE UPDATE OF month ON ledger
WHEN NEW.month IS NOT OLD.month
BEGIN SELECT RAISE(ABORT, 'a ledger row''s budget month never changes'); END;

CREATE INDEX ledger_week ON ledger (week);
CREATE INDEX ledger_month ON ledger (month);

-- One record per step attempt a cap stopped: the scope, its key and
-- period, the numbers and the Budget ask it waits on (a second breach of
-- the same run, scope, key and period links to the open ask).
CREATE TABLE budget_breaches (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs(id),
    step_run_id TEXT NOT NULL UNIQUE REFERENCES step_runs(id),
    item_id TEXT NOT NULL REFERENCES inbox_items(id),
    scope TEXT NOT NULL CHECK (scope IN ('call', 'step', 'run', 'seat_run', 'seat_week',
        'seat_month', 'workflow_week', 'workflow_month', 'company_week')),
    scope_key TEXT NOT NULL,
    period TEXT NOT NULL,
    spend_micro INTEGER NOT NULL CHECK (spend_micro >= 0),
    reservation_micro INTEGER NOT NULL CHECK (reservation_micro >= 0),
    cap_micro INTEGER NOT NULL CHECK (cap_micro >= 0),
    currency TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX budget_breaches_run ON budget_breaches (run_id, scope, scope_key, period);

CREATE TRIGGER budget_breaches_fixed BEFORE UPDATE ON budget_breaches
BEGIN SELECT RAISE(ABORT, 'a budget breach record never changes'); END;
CREATE TRIGGER budget_breaches_no_delete BEFORE DELETE ON budget_breaches
BEGIN SELECT RAISE(ABORT, 'a budget breach record is never deleted'); END;

-- The 80% alert: one record per scope, key and period, never repeated.
CREATE TABLE budget_alerts (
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
    UNIQUE (scope, scope_key, period)
);

CREATE TRIGGER budget_alerts_fixed BEFORE UPDATE ON budget_alerts
BEGIN SELECT RAISE(ABORT, 'a budget alert never changes'); END;

CREATE TRIGGER budget_alerts_no_delete BEFORE DELETE ON budget_alerts
BEGIN SELECT RAISE(ABORT, 'budget alerts are never deleted'); END;

-- The Assistant's spend (no seat, no run): the ledger's money and terms,
-- reserved before the call and settled once; it counts toward the company
-- week.
CREATE TABLE assistant_spend (
    id TEXT PRIMARY KEY,
    state TEXT NOT NULL CHECK (state IN ('reserved', 'settled')),
    currency TEXT NOT NULL,
    reserved_micro_usd INTEGER NOT NULL CHECK (reserved_micro_usd >= 0),
    reserved_micro_company INTEGER NOT NULL CHECK (reserved_micro_company >= 0),
    settled_micro_usd INTEGER CHECK (settled_micro_usd >= 0),
    settled_micro_company INTEGER CHECK (settled_micro_company >= 0),
    rate_snapshot TEXT NOT NULL,
    input_micro_usd_per_mtok INTEGER NOT NULL,
    output_micro_usd_per_mtok INTEGER NOT NULL,
    company_micro_per_usd INTEGER,
    prices_updated TEXT,
    counted_input_tokens INTEGER NOT NULL,
    max_output_tokens INTEGER NOT NULL,
    local INTEGER NOT NULL CHECK (local IN (0, 1)),
    week TEXT NOT NULL,
    month TEXT NOT NULL,
    input_tokens INTEGER,
    output_tokens INTEGER,
    created_at TEXT NOT NULL,
    settled_at TEXT,
    CHECK ((state = 'settled') = (settled_at IS NOT NULL)),
    CHECK ((state = 'settled') = (settled_micro_usd IS NOT NULL)),
    CHECK ((state = 'settled') = (settled_micro_company IS NOT NULL))
);

CREATE INDEX assistant_spend_week ON assistant_spend (week);

CREATE TRIGGER assistant_spend_no_delete BEFORE DELETE ON assistant_spend
BEGIN SELECT RAISE(ABORT, 'assistant spend rows are never deleted'); END;

CREATE TRIGGER assistant_spend_inserted_reserved BEFORE INSERT ON assistant_spend
WHEN NEW.state IS NOT 'reserved'
BEGIN SELECT RAISE(ABORT, 'an assistant spend row is inserted as a reservation'); END;

CREATE TRIGGER assistant_spend_settles_once BEFORE UPDATE ON assistant_spend
WHEN OLD.state <> 'reserved'
  OR NEW.state IS NOT 'settled'
  OR NEW.id IS NOT OLD.id
  OR NEW.currency IS NOT OLD.currency
  OR NEW.reserved_micro_usd IS NOT OLD.reserved_micro_usd
  OR NEW.reserved_micro_company IS NOT OLD.reserved_micro_company
  OR NEW.rate_snapshot IS NOT OLD.rate_snapshot
  OR NEW.input_micro_usd_per_mtok IS NOT OLD.input_micro_usd_per_mtok
  OR NEW.output_micro_usd_per_mtok IS NOT OLD.output_micro_usd_per_mtok
  OR NEW.company_micro_per_usd IS NOT OLD.company_micro_per_usd
  OR NEW.prices_updated IS NOT OLD.prices_updated
  OR NEW.counted_input_tokens IS NOT OLD.counted_input_tokens
  OR NEW.max_output_tokens IS NOT OLD.max_output_tokens
  OR NEW.local IS NOT OLD.local
  OR NEW.week IS NOT OLD.week
  OR NEW.month IS NOT OLD.month
  OR NEW.created_at IS NOT OLD.created_at
BEGIN SELECT RAISE(ABORT, 'an assistant spend row settles once and its reservation never changes'); END;
