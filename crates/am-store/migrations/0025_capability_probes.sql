-- 0025: capability probe results (epic 2 story 7; AD-31, AD-35).
--
-- Additive and forward-only: one new append-only table. A probe result is
-- project state (AD-35: "capability probe results"). Each row records the
-- Account's destination when it was probed, so a later address change
-- leaves its chips known, and the latest row per Account and model wins.
-- No model text is kept: `why` holds the app's own words only.
CREATE TABLE capability_probes (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    model TEXT NOT NULL,
    destination TEXT NOT NULL,
    tool_call TEXT NOT NULL CHECK (tool_call IN ('passed', 'failed')),
    schema_output TEXT NOT NULL CHECK (schema_output IN ('passed', 'failed')),
    passed INTEGER NOT NULL CHECK (passed IN (0, 1)),
    why TEXT,
    probed_at TEXT NOT NULL
);

CREATE INDEX capability_probes_latest
    ON capability_probes (account_id, model, probed_at);

CREATE TRIGGER capability_probes_no_update BEFORE UPDATE ON capability_probes
BEGIN SELECT RAISE(ABORT, 'capability_probes is append-only'); END;
CREATE TRIGGER capability_probes_no_delete BEFORE DELETE ON capability_probes
BEGIN SELECT RAISE(ABORT, 'capability_probes is append-only'); END;
