-- Story 4.18d (PR 219 question 1 (a); AD-9; DR-276, DR-285): a capability
-- probe's call on an Account that is not on this Mac (no seat, no run):
-- the ledger's money and terms, reserved by the owner's probe before the
-- call and settled once; it counts toward the company week, as the
-- Assistant's spend does.
CREATE TABLE probe_spend (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    model TEXT NOT NULL,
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

CREATE INDEX probe_spend_week ON probe_spend (week);

CREATE TRIGGER probe_spend_no_delete BEFORE DELETE ON probe_spend
BEGIN SELECT RAISE(ABORT, 'probe spend rows are never deleted'); END;

CREATE TRIGGER probe_spend_inserted_reserved BEFORE INSERT ON probe_spend
WHEN NEW.state IS NOT 'reserved'
BEGIN SELECT RAISE(ABORT, 'a probe spend row is inserted as a reservation'); END;

CREATE TRIGGER probe_spend_settles_once BEFORE UPDATE ON probe_spend
WHEN OLD.state <> 'reserved'
  OR NEW.state IS NOT 'settled'
  OR NEW.id IS NOT OLD.id
  OR NEW.account_id IS NOT OLD.account_id
  OR NEW.model IS NOT OLD.model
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
BEGIN SELECT RAISE(ABORT, 'a probe spend row settles once and its reservation never changes'); END;
