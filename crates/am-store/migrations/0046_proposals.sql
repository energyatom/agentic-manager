-- 0046: one Proposal shape (epic 4 story 10, part 1; AD-10, AD-15, AD-24,
-- AD-25, AD-28).
--
-- Additive and forward-only: one new table, its index and its integrity
-- triggers. Nothing is rewritten, moved or dropped.

-- A seat's typed proposal of a config change, one per Proposal item (an
-- attempt makes one). Its class is set once, in the creating transaction,
-- from the creating attempt's committed taint (`tainted_origin` or
-- `ordinary`), never from what it cites. `patches_json` holds the typed
-- patches, `summary` the model's effect summary (untrusted text) and
-- `sources_json` each cited source with the taint it had when the
-- Proposal was made. `privilege_widening` is 1 for every Proposal until
-- the widening classifier's story. No column ever changes and no row is
-- deleted.
CREATE TABLE proposals (
    id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL UNIQUE REFERENCES inbox_items(id),
    run_id TEXT NOT NULL REFERENCES runs(id),
    step_run_id TEXT NOT NULL UNIQUE REFERENCES step_runs(id),
    call_seq INTEGER NOT NULL CHECK (call_seq >= 1),
    created_by TEXT NOT NULL,
    class TEXT NOT NULL CHECK (class IN ('tainted_origin', 'ordinary')),
    patches_json TEXT NOT NULL CHECK (json_valid(patches_json)),
    summary TEXT NOT NULL,
    privilege_widening INTEGER NOT NULL CHECK (privilege_widening IN (0, 1)),
    sources_json TEXT NOT NULL CHECK (json_valid(sources_json)),
    snapshot_hash TEXT NOT NULL,
    estimate_micro INTEGER CHECK (estimate_micro IS NULL OR estimate_micro >= 0),
    predecessor_id TEXT REFERENCES proposals(id),
    created_at TEXT NOT NULL
);

CREATE INDEX proposals_run ON proposals (run_id);

CREATE TRIGGER proposals_never_change BEFORE UPDATE ON proposals
BEGIN SELECT RAISE(ABORT, 'a Proposal never changes'); END;

CREATE TRIGGER proposals_no_delete BEFORE DELETE ON proposals
BEGIN SELECT RAISE(ABORT, 'a Proposal is never deleted'); END;
