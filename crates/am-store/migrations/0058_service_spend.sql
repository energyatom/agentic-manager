-- Story 12.25 (AD-7, AD-9, AD-39): what paid services cost, beside the
-- ledger, which holds model calls alone. One row per use: reserved before
-- the request at the most it can use, marked sent just before it, and
-- settled once. It counts in every cap the ledger's rows count in.
CREATE TABLE service_spend (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind = 'service'),
    -- The Source a load read; NULL for a step's tool call.
    source_id TEXT,
    service_id TEXT NOT NULL,
    run_id TEXT NOT NULL REFERENCES runs(id),
    step_run_id TEXT NOT NULL REFERENCES step_runs(id),
    seat TEXT NOT NULL,
    team TEXT NOT NULL,
    workflow TEXT NOT NULL,
    chain_id TEXT,
    unit TEXT NOT NULL,
    units_reserved INTEGER NOT NULL CHECK (units_reserved >= 0),
    micro_usd_per_unit INTEGER NOT NULL CHECK (micro_usd_per_unit >= 0),
    company_micro_per_usd INTEGER,
    local INTEGER NOT NULL CHECK (local IN (0, 1)),
    currency TEXT NOT NULL,
    rate_snapshot TEXT NOT NULL,
    prices_updated TEXT,
    week TEXT NOT NULL,
    month TEXT NOT NULL,
    reserved_micro_usd INTEGER NOT NULL CHECK (reserved_micro_usd >= 0),
    reserved_micro_company INTEGER NOT NULL CHECK (reserved_micro_company >= 0),
    state TEXT NOT NULL CHECK (state IN ('reserved', 'settled')),
    sent TEXT NOT NULL CHECK (sent IN ('no', 'yes')),
    -- usage: from the units the service reported; reservation: it reported
    -- none that can be read; released: it was never asked.
    ended_as TEXT CHECK (ended_as IN ('usage', 'reservation', 'released')),
    units_reported INTEGER CHECK (units_reported >= 0),
    settled_micro_usd INTEGER CHECK (settled_micro_usd BETWEEN 0 AND reserved_micro_usd),
    settled_micro_company INTEGER CHECK (settled_micro_company BETWEEN 0 AND reserved_micro_company),
    -- What it reported above its reservation, apart from what it settled.
    excess_micro_usd INTEGER NOT NULL DEFAULT 0 CHECK (excess_micro_usd >= 0),
    excess_micro_company INTEGER NOT NULL DEFAULT 0 CHECK (excess_micro_company >= 0),
    created_at TEXT NOT NULL,
    settled_at TEXT,
    CHECK ((state = 'settled') = (settled_at IS NOT NULL)),
    CHECK ((state = 'settled') = (ended_as IS NOT NULL)),
    CHECK ((state = 'settled') = (settled_micro_usd IS NOT NULL)),
    CHECK ((state = 'settled') = (settled_micro_company IS NOT NULL)),
    CHECK ((ended_as IS 'usage') = (units_reported IS NOT NULL)),
    CHECK (ended_as IS NULL OR (ended_as = 'released') = (sent = 'no')),
    CHECK (ended_as IS NOT 'released' OR (settled_micro_usd = 0 AND settled_micro_company = 0)),
    CHECK (ended_as IS NOT 'reservation'
        OR (settled_micro_usd = reserved_micro_usd AND settled_micro_company = reserved_micro_company)),
    CHECK (ended_as IS 'usage' OR (excess_micro_usd = 0 AND excess_micro_company = 0))
);

CREATE INDEX service_spend_run ON service_spend (run_id);
CREATE INDEX service_spend_week ON service_spend (week);
CREATE INDEX service_spend_seat ON service_spend (seat, month);
CREATE INDEX service_spend_workflow ON service_spend (workflow, month);

CREATE TRIGGER service_spend_no_delete BEFORE DELETE ON service_spend
BEGIN SELECT RAISE(ABORT, 'service spend rows are never deleted'); END;

CREATE TRIGGER service_spend_inserted_reserved BEFORE INSERT ON service_spend
WHEN NEW.state IS NOT 'reserved'
  OR NEW.sent IS NOT 'no'
  OR EXISTS (SELECT 1 FROM service_spend WHERE id = NEW.id)
BEGIN SELECT RAISE(ABORT, 'a service spend row is inserted once, as a reservation not yet sent'); END;

CREATE TRIGGER service_spend_moves_forward BEFORE UPDATE ON service_spend
WHEN OLD.state <> 'reserved'
  -- Marked sent, or settled: one of the two, never both at once.
  OR NOT ((OLD.sent = 'no' AND NEW.sent IS 'yes' AND NEW.state IS 'reserved')
       OR (NEW.sent IS OLD.sent AND NEW.state IS 'settled'))
  OR NEW.id IS NOT OLD.id
  OR NEW.kind IS NOT OLD.kind
  OR NEW.source_id IS NOT OLD.source_id
  OR NEW.service_id IS NOT OLD.service_id
  OR NEW.run_id IS NOT OLD.run_id
  OR NEW.step_run_id IS NOT OLD.step_run_id
  OR NEW.seat IS NOT OLD.seat
  OR NEW.team IS NOT OLD.team
  OR NEW.workflow IS NOT OLD.workflow
  OR NEW.chain_id IS NOT OLD.chain_id
  OR NEW.unit IS NOT OLD.unit
  OR NEW.units_reserved IS NOT OLD.units_reserved
  OR NEW.micro_usd_per_unit IS NOT OLD.micro_usd_per_unit
  OR NEW.company_micro_per_usd IS NOT OLD.company_micro_per_usd
  OR NEW.local IS NOT OLD.local
  OR NEW.currency IS NOT OLD.currency
  OR NEW.rate_snapshot IS NOT OLD.rate_snapshot
  OR NEW.prices_updated IS NOT OLD.prices_updated
  OR NEW.week IS NOT OLD.week
  OR NEW.month IS NOT OLD.month
  OR NEW.reserved_micro_usd IS NOT OLD.reserved_micro_usd
  OR NEW.reserved_micro_company IS NOT OLD.reserved_micro_company
  OR NEW.created_at IS NOT OLD.created_at
BEGIN SELECT RAISE(ABORT, 'a service spend row is sent, then settled once, and its reservation never changes'); END;
