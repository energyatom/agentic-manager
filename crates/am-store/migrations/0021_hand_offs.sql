-- 0021: cross-department hand-offs carry taint and provenance (epic 3
-- story 15; AD-7, AD-8, AD-10, AD-41, AD-43, AD-44's hand-off half;
-- DR-177, DR-246; owner answers of 2026-12-02, Q1 to Q6).
--
-- Additive and forward-only: three new tables, two columns on `runs` and
-- one on `step_inputs`, NULL on every old row, and the triggers that keep
-- the writer's rules. No table is rebuilt and no existing trigger changes;
-- AD-7's pre-migration copy is taken first.

-- The hand-offs a run declares, pinned with the run when it is created or
-- a queued run starts (D6): config ids only, never changed.
CREATE TABLE run_hand_offs (
    run_id TEXT NOT NULL REFERENCES runs(id),
    from_step TEXT NOT NULL,
    from_team TEXT NOT NULL,
    to_teams TEXT NOT NULL CHECK (json_valid(to_teams) AND json_type(to_teams) = 'array'),
    to_workflow TEXT NOT NULL,
    to_step TEXT,
    payload_kind TEXT NOT NULL CHECK (payload_kind IN ('output', 'document', 'rows')),
    payload_document TEXT,
    payload_document_team TEXT,
    payload_table TEXT,
    PRIMARY KEY (run_id, from_step),
    CHECK ((payload_kind = 'document') = (payload_document IS NOT NULL AND payload_document_team IS NOT NULL)),
    CHECK ((payload_kind = 'rows') = (payload_table IS NOT NULL))
);
CREATE TRIGGER run_hand_offs_fixed BEFORE UPDATE ON run_hand_offs
BEGIN SELECT RAISE(ABORT, 'a run''s hand-off declaration never changes'); END;
CREATE TRIGGER run_hand_offs_kept BEFORE DELETE ON run_hand_offs
BEGIN SELECT RAISE(ABORT, 'a run''s hand-off declaration is never deleted'); END;

-- One delivery per sending attempt (AD-41), written by the store in the
-- sending attempt's success commit. Every provenance column is a journal
-- value or a config id; the payload is a reference that never changes.
CREATE TABLE handoff_deliveries (
    id TEXT PRIMARY KEY,
    from_run TEXT NOT NULL REFERENCES runs(id),
    from_step_run TEXT NOT NULL UNIQUE REFERENCES step_runs(id),
    from_step TEXT NOT NULL,
    from_workflow TEXT NOT NULL,
    from_team TEXT NOT NULL,
    from_seat TEXT,
    payload_kind TEXT NOT NULL CHECK (payload_kind IN ('output', 'document', 'rows')),
    payload_step_run TEXT REFERENCES step_runs(id),
    payload_document_version TEXT REFERENCES document_versions(id),
    payload_document TEXT,
    payload_document_team TEXT,
    payload_table TEXT,
    snapshot_seq INTEGER,
    payload_version INTEGER NOT NULL CHECK (payload_version >= 0),
    label TEXT NOT NULL,
    taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
    to_teams TEXT NOT NULL CHECK (json_valid(to_teams) AND json_type(to_teams) = 'array'),
    to_workflow TEXT NOT NULL,
    to_step TEXT,
    to_run TEXT REFERENCES runs(id),
    status TEXT NOT NULL CHECK (status IN ('pending', 'delivered', 'cancelled', 'refused', 'superseded')),
    -- Why a delivery was refused at its sending commit (review round 1,
    -- item 3): a fixed code, never words from the run.
    reason TEXT CHECK (reason IS NULL OR reason IN ('no_seat', 'no_output', 'no_version', 'team_mismatch', 'no_rows', 'already_started', 'receiver_refused', 'receiver_cancelled')),
    created_at TEXT NOT NULL,
    ended_at TEXT
);
CREATE INDEX handoff_deliveries_by_run ON handoff_deliveries (from_run);
CREATE INDEX handoff_deliveries_by_status ON handoff_deliveries (status);
-- Owner, 2026-12-02 (re-runs): "one receiving run per sending step,
-- carrying the final successful attempt's version": at most one live
-- delivery (pending or delivered) per sending step of a run; a later
-- success supersedes it.
CREATE UNIQUE INDEX handoff_deliveries_one_live ON handoff_deliveries (from_run, from_step)
WHERE status IN ('pending', 'delivered');

-- The label is built from the columns, never given (C2).
CREATE TRIGGER handoff_deliveries_label BEFORE INSERT ON handoff_deliveries
WHEN NEW.label IS NOT ('handoff:' || NEW.from_team || '/' || NEW.from_workflow || '/' || NEW.from_step || '@' || NEW.payload_version)
BEGIN SELECT RAISE(ABORT, 'a delivery''s label is handoff:<team>/<workflow>/<step>@<version>, built from its own columns'); END;

-- The payload columns match its kind, and a step delivery stays in its
-- run. A delivery starts pending, or refused at its sending commit (review
-- round 1, item 3) with a reason, no payload and version 0.
CREATE TRIGGER handoff_deliveries_payload BEFORE INSERT ON handoff_deliveries
WHEN (NEW.status = 'pending' AND (NOT (
    (NEW.payload_kind = 'output' AND NEW.payload_step_run IS NEW.from_step_run
        AND NEW.payload_document_version IS NULL AND NEW.payload_table IS NULL AND NEW.snapshot_seq IS NULL)
 OR (NEW.payload_kind = 'document' AND NEW.payload_document_version IS NOT NULL AND NEW.payload_document IS NOT NULL
        AND NEW.payload_document_team IS NOT NULL AND NEW.payload_table IS NULL AND NEW.snapshot_seq IS NULL
        AND NEW.payload_step_run IS NULL)
 OR (NEW.payload_kind = 'rows' AND NEW.payload_table IS NOT NULL AND NEW.snapshot_seq IS NOT NULL
        AND NEW.payload_document_version IS NULL AND NEW.payload_version = NEW.snapshot_seq
        AND NEW.payload_step_run IS NULL)
 ) OR NEW.reason IS NOT NULL OR NEW.from_seat IS NULL))
  OR (NEW.status = 'refused' AND (NEW.reason IS NULL OR NEW.payload_step_run IS NOT NULL
        OR NEW.payload_document_version IS NOT NULL OR NEW.snapshot_seq IS NOT NULL
        OR NEW.payload_version IS NOT 0 OR NEW.to_run IS NOT NULL))
  OR NEW.status NOT IN ('pending', 'refused')
  OR (NEW.to_step IS NOT NULL AND NEW.status = 'pending' AND NEW.to_run IS NOT NEW.from_run)
  OR (NEW.to_step IS NULL AND NEW.to_run IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'a delivery''s payload names what its kind names, and it starts pending or refused'); END;

-- Review round 1, item 6 (defence in depth): every provenance column is
-- the journal's own: the sending attempt's run, step, workflow and seat,
-- a taint no lower than the attempt's, and a document version the attempt
-- wrote.
CREATE TRIGGER handoff_deliveries_journal BEFORE INSERT ON handoff_deliveries
WHEN NOT EXISTS (
    SELECT 1 FROM step_runs s JOIN runs r ON r.id = s.run_id
    WHERE s.id = NEW.from_step_run
      AND s.run_id = NEW.from_run
      AND s.step_key = NEW.from_step
      AND r.workflow = NEW.from_workflow
      AND s.seat IS NEW.from_seat
      AND NEW.taint >= s.taint
) OR NOT EXISTS (
    -- Round 2, item 6: the declaration the run pinned.
    SELECT 1 FROM run_hand_offs h
    WHERE h.run_id = NEW.from_run AND h.from_step = NEW.from_step
      AND h.from_team = NEW.from_team AND h.to_teams = NEW.to_teams
      AND h.to_workflow = NEW.to_workflow AND h.to_step IS NEW.to_step
      AND h.payload_kind = NEW.payload_kind
      AND h.payload_document IS NEW.payload_document
      AND h.payload_document_team IS NEW.payload_document_team
      AND h.payload_table IS NEW.payload_table
) OR (NEW.payload_document_version IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM document_versions v
    WHERE v.id = NEW.payload_document_version AND v.step_run_id = NEW.from_step_run
      AND v.document_id = NEW.payload_document
))
BEGIN SELECT RAISE(ABORT, 'a delivery''s provenance is its sending attempt''s, as the journal holds it'); END;

-- Never replaced, never deleted.
CREATE TRIGGER handoff_deliveries_never_replaced BEFORE INSERT ON handoff_deliveries
WHEN EXISTS (SELECT 1 FROM handoff_deliveries WHERE id = NEW.id)
BEGIN SELECT RAISE(ABORT, 'a delivery is never replaced'); END;
CREATE TRIGGER handoff_deliveries_kept BEFORE DELETE ON handoff_deliveries
BEGIN SELECT RAISE(ABORT, 'a delivery is never deleted'); END;

-- Only its status moves, once, forward; a workflow delivery names its run
-- when it is delivered, and nothing else changes (AD-41: immutable).
CREATE TRIGGER handoff_deliveries_fixed BEFORE UPDATE ON handoff_deliveries
WHEN NEW.id IS NOT OLD.id OR NEW.from_run IS NOT OLD.from_run OR NEW.from_step_run IS NOT OLD.from_step_run
  OR NEW.from_step IS NOT OLD.from_step OR NEW.from_workflow IS NOT OLD.from_workflow
  OR NEW.from_team IS NOT OLD.from_team OR NEW.from_seat IS NOT OLD.from_seat
  OR NEW.payload_kind IS NOT OLD.payload_kind OR NEW.payload_step_run IS NOT OLD.payload_step_run
  OR NEW.payload_document_version IS NOT OLD.payload_document_version
  OR NEW.payload_document IS NOT OLD.payload_document
  OR NEW.payload_document_team IS NOT OLD.payload_document_team
  OR NEW.payload_table IS NOT OLD.payload_table OR NEW.snapshot_seq IS NOT OLD.snapshot_seq
  OR NEW.payload_version IS NOT OLD.payload_version OR NEW.label IS NOT OLD.label
  OR NEW.taint IS NOT OLD.taint OR NEW.to_teams IS NOT OLD.to_teams
  OR NEW.to_workflow IS NOT OLD.to_workflow OR NEW.to_step IS NOT OLD.to_step
  OR NEW.created_at IS NOT OLD.created_at
  OR (NEW.to_run IS NOT OLD.to_run AND NOT (OLD.to_run IS NULL AND OLD.to_step IS NULL
        AND OLD.status = 'pending' AND NEW.status = 'delivered'))
  OR (NEW.reason IS NOT OLD.reason AND NOT (OLD.reason IS NULL AND OLD.status = 'pending' AND NEW.status = 'refused'))
  OR (NEW.status IS NOT OLD.status AND NOT (
        (OLD.status = 'pending' AND NEW.status IN ('delivered', 'cancelled', 'refused', 'superseded'))
     OR (OLD.status = 'delivered' AND NEW.status = 'refused' AND OLD.to_step IS NULL)
     OR (OLD.status = 'delivered' AND NEW.status = 'superseded')))
  OR (NEW.status IS OLD.status AND NEW.ended_at IS NOT OLD.ended_at)
BEGIN SELECT RAISE(ABORT, 'a delivery never changes but its status, once, forward'); END;

-- The rows a `rows` payload carries: each row the sending attempt wrote,
-- at the after-image it had at the commit (Q2).
CREATE TABLE handoff_rows (
    delivery_id TEXT NOT NULL REFERENCES handoff_deliveries(id),
    row_id TEXT NOT NULL,
    seq INTEGER NOT NULL REFERENCES row_history(seq),
    PRIMARY KEY (delivery_id, row_id)
);
-- Review round 1, item 5 (owner Q2): a delivered row is an after-image
-- the sending attempt itself wrote, of the declared table, at or before
-- the snapshot.
CREATE TRIGGER handoff_rows_own_image BEFORE INSERT ON handoff_rows
WHEN NOT EXISTS (
    SELECT 1 FROM row_history h JOIN handoff_deliveries d ON d.id = NEW.delivery_id
    WHERE h.seq = NEW.seq AND h.row_id = NEW.row_id
      AND h.step_run_id = d.from_step_run AND h.table_id = d.payload_table
      AND d.payload_kind = 'rows' AND NEW.seq <= d.snapshot_seq
)
BEGIN SELECT RAISE(ABORT, 'a delivered row is the sending attempt''s own after-image of the declared table, at or before the snapshot'); END;
CREATE TRIGGER handoff_rows_fixed BEFORE UPDATE ON handoff_rows
BEGIN SELECT RAISE(ABORT, 'a delivered row never changes'); END;
CREATE TRIGGER handoff_rows_kept BEFORE DELETE ON handoff_rows
BEGIN SELECT RAISE(ABORT, 'a delivered row is never deleted'); END;

-- A run a hand-off started names its sender and its delivery (D14).
ALTER TABLE runs ADD COLUMN parent_run TEXT REFERENCES runs(id);
ALTER TABLE runs ADD COLUMN handoff_id TEXT REFERENCES handoff_deliveries(id);
CREATE UNIQUE INDEX runs_one_per_hand_off ON runs (handoff_id) WHERE handoff_id IS NOT NULL;
CREATE TRIGGER runs_origin_hand_off BEFORE INSERT ON runs
WHEN (NEW.origin IS 'handoff') <> (NEW.parent_run IS NOT NULL AND NEW.handoff_id IS NOT NULL)
  OR ((NEW.parent_run IS NULL) <> (NEW.handoff_id IS NULL))
  OR (NEW.handoff_id IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM handoff_deliveries d
        WHERE d.id = NEW.handoff_id AND d.from_run = NEW.parent_run
          AND d.to_workflow = NEW.workflow AND d.to_step IS NULL))
  -- Owner, 2026-12-02: one receiving run per sending step.
  OR (NEW.handoff_id IS NOT NULL AND EXISTS (
        SELECT 1 FROM runs r
          JOIN handoff_deliveries o ON o.id = r.handoff_id
          JOIN handoff_deliveries n ON n.id = NEW.handoff_id
        WHERE o.from_run = n.from_run AND o.from_step = n.from_step))
BEGIN SELECT RAISE(ABORT, 'a run started by a hand-off names its sending run and its delivery, and no other run does'); END;
CREATE TRIGGER runs_origin_fixed BEFORE UPDATE OF origin, parent_run, handoff_id ON runs
WHEN NEW.origin IS NOT OLD.origin OR NEW.parent_run IS NOT OLD.parent_run OR NEW.handoff_id IS NOT OLD.handoff_id
BEGIN SELECT RAISE(ABORT, 'a run''s origin never changes'); END;

-- A `handoff` input names its delivery, under the delivery's label, with
-- at least its taint (a document or rows payload is always fenced data,
-- so tainted: AD-10, owner Q1), and taints its reader with it.
ALTER TABLE step_inputs ADD COLUMN from_delivery TEXT REFERENCES handoff_deliveries(id);
CREATE TRIGGER step_inputs_handoff_edge BEFORE INSERT ON step_inputs
WHEN (NEW.kind IS 'handoff') <> (NEW.from_delivery IS NOT NULL)
  OR (NEW.from_delivery IS NOT NULL AND (
        NEW.from_step_run IS NOT NULL
        OR NEW.from_item IS NOT NULL
        OR NEW.from_row IS NOT NULL
        OR NEW.label IS NOT (SELECT label FROM handoff_deliveries WHERE id = NEW.from_delivery)
        OR NOT EXISTS (
            SELECT 1 FROM handoff_deliveries d JOIN step_runs s ON s.id = NEW.step_run_id
            WHERE d.id = NEW.from_delivery
              AND d.status IN ('pending', 'delivered')
              AND ((d.to_run = s.run_id AND d.to_step = s.step_key)
                   OR (d.to_step IS NULL AND d.to_run = s.run_id
                       AND s.step_key = (SELECT f.step_key FROM step_runs f WHERE f.run_id = s.run_id ORDER BY f.seq LIMIT 1))))
        OR NEW.taint < COALESCE((SELECT taint FROM handoff_deliveries WHERE id = NEW.from_delivery), 2)
        OR (NEW.taint IS NOT 1 AND (SELECT payload_kind FROM handoff_deliveries WHERE id = NEW.from_delivery) IN ('document', 'rows'))
     ))
BEGIN SELECT RAISE(ABORT, 'a handoff input names one delivery, under its label, with at least its taint'); END;
CREATE TRIGGER step_inputs_handoff_taints_reader AFTER INSERT ON step_inputs
WHEN NEW.kind IS 'handoff' AND NEW.taint IS 1
BEGIN
    UPDATE step_runs SET taint = 1 WHERE id = NEW.step_run_id AND taint IS NOT 1;
END;
CREATE TRIGGER step_inputs_handoff_fixed BEFORE UPDATE ON step_inputs
WHEN OLD.kind IS 'handoff' OR NEW.kind IS 'handoff'
  OR OLD.from_delivery IS NOT NULL OR NEW.from_delivery IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a handoff input never changes, and no other input becomes one'); END;
