-- 0026: file probe results (epic 2 story 9; AD-31, AD-35).
--
-- Additive and forward-only: one new append-only table. One row per file
-- chip a probe judged, written with its probe row (same transaction, same
-- `probed_at`). Each row records the Account's destination when it was
-- probed; the latest row per Account, model and chip wins. No model text
-- is kept: `why` holds the app's or the adapter's own words only.
CREATE TABLE capability_file_probes (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    model TEXT NOT NULL,
    destination TEXT NOT NULL,
    chip TEXT NOT NULL CHECK (chip IN ('pdf', 'images', 'office', 'audio')),
    passed INTEGER NOT NULL CHECK (passed IN (0, 1)),
    why TEXT,
    probed_at TEXT NOT NULL
);

CREATE INDEX capability_file_probes_latest
    ON capability_file_probes (account_id, model, chip, probed_at);

CREATE TRIGGER capability_file_probes_no_update BEFORE UPDATE ON capability_file_probes
BEGIN SELECT RAISE(ABORT, 'capability_file_probes is append-only'); END;
CREATE TRIGGER capability_file_probes_no_delete BEFORE DELETE ON capability_file_probes
BEGIN SELECT RAISE(ABORT, 'capability_file_probes is append-only'); END;
