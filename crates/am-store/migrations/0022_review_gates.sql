-- 0022: review gates by a seat of another department (epic 3 story 16;
-- AD-8, AD-10, AD-16, AD-24, AD-28, AD-36, AD-42; DR-126, DR-247; owner
-- answers of 2026-12-02, Q1 to Q5, conditions C1 to C4).
--
-- Additive and forward-only: columns on `run_hand_offs`,
-- `handoff_deliveries`, `step_runs`, `inbox_items` and `step_inputs`, two
-- new tables, and the triggers that keep the writer's rules. No table is
-- rebuilt and no existing trigger changes (0021's one-live partial index
-- is made again to leave out a held row); AD-7's pre-migration copy is
-- taken first. Every old row keeps NULL in every new column.

-- ---------------------------------------------------------------- the pin

-- A hand-off's review, pinned with the run (AD-16): config ids, whether
-- the reviewer is a person, `max_returns` and the timeout. 0021's
-- `run_hand_offs_fixed` keeps them fixed after the insert.
ALTER TABLE run_hand_offs ADD COLUMN review_seat TEXT;
ALTER TABLE run_hand_offs ADD COLUMN review_team TEXT;
ALTER TABLE run_hand_offs ADD COLUMN review_person INTEGER
    CHECK (review_person IS NULL OR review_person IN (0, 1));
ALTER TABLE run_hand_offs ADD COLUMN review_max_returns INTEGER
    CHECK (review_max_returns IS NULL OR review_max_returns BETWEEN 0 AND 5);
ALTER TABLE run_hand_offs ADD COLUMN review_timeout_ms INTEGER
    CHECK (review_timeout_ms IS NULL OR review_timeout_ms BETWEEN 1000 AND 604800000);

CREATE TRIGGER run_hand_offs_review_whole BEFORE INSERT ON run_hand_offs
WHEN (NEW.review_seat IS NULL) <> (NEW.review_team IS NULL)
  OR (NEW.review_seat IS NULL) <> (NEW.review_person IS NULL)
  OR (NEW.review_seat IS NULL) <> (NEW.review_max_returns IS NULL)
  OR (NEW.review_seat IS NULL AND NEW.review_timeout_ms IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'a hand-off''s review names its seat, team, kind and max_returns together'); END;

-- ---------------------------------------------------------------- the hold

-- A reviewed delivery is written `held` (plan decision 1) and ends once: approved
-- (still pending, then readable), returned or unclear (superseded), or
-- failed one way or another (cancelled).
ALTER TABLE handoff_deliveries ADD COLUMN review TEXT CHECK (review IS NULL OR review IN
    ('held', 'approved', 'returned', 'rejected', 'timed_out', 'past_max', 'unclear', 'failed', 'cancelled'));

-- Held iff its pinned declaration has a review; only a pending one is.
CREATE TRIGGER handoff_deliveries_review_made BEFORE INSERT ON handoff_deliveries
WHEN (NEW.review IS NOT NULL AND (NEW.review IS NOT 'held' OR NEW.status IS NOT 'pending'))
  OR (NEW.status = 'pending' AND (NEW.review IS 'held') <> EXISTS (
        SELECT 1 FROM run_hand_offs h
        WHERE h.run_id = NEW.from_run AND h.from_step = NEW.from_step AND h.review_seat IS NOT NULL))
BEGIN SELECT RAISE(ABORT, 'a delivery is held exactly when its pinned hand-off has a review'); END;

-- The hold ends once, with the status its end names; while held, the
-- status never moves by itself.
CREATE TRIGGER handoff_deliveries_review_moves BEFORE UPDATE ON handoff_deliveries
WHEN (NEW.review IS NOT OLD.review AND NOT (OLD.review IS 'held' AND (
        (NEW.review IS 'approved' AND NEW.status IS 'pending')
     OR (COALESCE(NEW.review IN ('returned', 'unclear'), 0) AND NEW.status IS 'superseded')
     OR (COALESCE(NEW.review IN ('rejected', 'timed_out', 'past_max', 'failed', 'cancelled'), 0)
         AND NEW.status IS 'cancelled'))))
  OR (OLD.review IS 'held' AND NEW.review IS 'held' AND NEW.status IS NOT OLD.status)
BEGIN SELECT RAISE(ABORT, 'a held delivery ends its hold once, with the status its end names'); END;

-- Review round 1, item 6 (3.15's re-run rule with a review): a re-run's
-- held delivery leaves the earlier attempt's live delivery live until its
-- own approve, so 0021's one-live index counts no held row; at most one
-- delivery of a sending step is held at a time.
DROP INDEX handoff_deliveries_one_live;
CREATE UNIQUE INDEX handoff_deliveries_one_live ON handoff_deliveries (from_run, from_step)
WHERE status IN ('pending', 'delivered') AND review IS NOT 'held';
CREATE UNIQUE INDEX handoff_deliveries_one_held ON handoff_deliveries (from_run, from_step)
WHERE review = 'held';

-- ---------------------------------------------------------------- the producer and its review step

-- A review step run (D3): `<step>.review`, the producer's attempt number,
-- no branch, one per producing attempt; no other step run is one.
ALTER TABLE step_runs ADD COLUMN review_of TEXT REFERENCES step_runs(id);

CREATE TRIGGER step_runs_review_made BEFORE INSERT ON step_runs
WHEN (NEW.review_of IS NOT NULL) <> (NEW.step_key GLOB '*.review')
  OR (NEW.review_of IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM step_runs p
        WHERE p.id = NEW.review_of AND p.run_id = NEW.run_id
          AND NEW.step_key = p.step_key || '.review' AND p.attempt = NEW.attempt
          AND p.branch_key = '' AND NEW.branch_key = '' AND p.review_of IS NULL))
  OR (NEW.review_of IS NOT NULL AND EXISTS (SELECT 1 FROM step_runs r WHERE r.review_of = NEW.review_of))
BEGIN SELECT RAISE(ABORT, 'a review step run is <step>.review of one producing attempt, once'); END;

CREATE TRIGGER step_runs_review_of_fixed BEFORE UPDATE OF review_of ON step_runs
WHEN NEW.review_of IS NOT OLD.review_of
BEGIN SELECT RAISE(ABORT, 'a review step run''s producer never changes'); END;

-- `waiting_review` (plan decision 2): only from `running`, of an attempt (no branch, no
-- review) whose pinned hand-off has a review; out only to its ends.
CREATE TRIGGER step_runs_waiting_review_in BEFORE UPDATE OF status ON step_runs
WHEN NEW.status = 'waiting_review' AND OLD.status IS NOT 'waiting_review'
  AND (OLD.status IS NOT 'running' OR OLD.branch_key <> '' OR OLD.review_of IS NOT NULL
       OR NOT EXISTS (SELECT 1 FROM run_hand_offs h
                      WHERE h.run_id = OLD.run_id AND h.from_step = OLD.step_key AND h.review_seat IS NOT NULL))
BEGIN SELECT RAISE(ABORT, 'an attempt waits for a review only from running, when its hand-off has one'); END;

CREATE TRIGGER step_runs_waiting_review_out BEFORE UPDATE OF status ON step_runs
WHEN OLD.status = 'waiting_review' AND NEW.status IS NOT 'waiting_review'
  AND NEW.status NOT IN ('succeeded', 'looped_back', 'failed', 'cancelled')
BEGIN SELECT RAISE(ABORT, 'an attempt leaves waiting_review only for succeeded, looped_back, failed or cancelled'); END;

-- ---------------------------------------------------------------- the reviewer's read

-- The one payload a review attempt reads (D4, D5): its producer's held
-- delivery, under the delivery's label, with at least its taint (a
-- document or rows payload is always fenced, so tainted), tainting the
-- reader. A separate edge table: 0021's `step_inputs_handoff_edge` binds a
-- `handoff` row to the delivery's receiver, and stays as it is.
CREATE TABLE review_inputs (
    step_run_id TEXT PRIMARY KEY REFERENCES step_runs(id),
    delivery_id TEXT NOT NULL REFERENCES handoff_deliveries(id),
    label TEXT NOT NULL,
    taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
    created_at TEXT NOT NULL
);
CREATE TRIGGER review_inputs_edge BEFORE INSERT ON review_inputs
WHEN NOT EXISTS (
    SELECT 1 FROM step_runs s JOIN handoff_deliveries d ON d.from_step_run = s.review_of
    WHERE s.id = NEW.step_run_id AND d.id = NEW.delivery_id AND d.review = 'held'
      AND d.label = NEW.label AND NEW.taint >= d.taint
      AND (d.payload_kind = 'output' OR NEW.taint = 1))
BEGIN SELECT RAISE(ABORT, 'a review reads its producer''s held delivery, under its label, with at least its taint'); END;
CREATE TRIGGER review_inputs_taint_reader AFTER INSERT ON review_inputs
WHEN NEW.taint IS 1
BEGIN
    UPDATE step_runs SET taint = 1 WHERE id = NEW.step_run_id AND taint IS NOT 1;
END;
CREATE TRIGGER review_inputs_fixed BEFORE UPDATE ON review_inputs
BEGIN SELECT RAISE(ABORT, 'a review''s input never changes'); END;
CREATE TRIGGER review_inputs_kept BEFORE DELETE ON review_inputs
BEGIN SELECT RAISE(ABORT, 'a review''s input is never deleted'); END;

-- ---------------------------------------------------------------- verdicts

-- One verdict per producing attempt (AD-42, DR-126): from its review step
-- run (AI) or its Review item (a person, or its expiry), on the one
-- delivery, with a taint no lower than the reviewer's; never changed.
CREATE TABLE review_verdicts (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs(id),
    producer_step_run_id TEXT NOT NULL UNIQUE REFERENCES step_runs(id),
    review_step_run_id TEXT UNIQUE REFERENCES step_runs(id),
    item_id TEXT UNIQUE REFERENCES inbox_items(id),
    delivery_id TEXT NOT NULL UNIQUE REFERENCES handoff_deliveries(id),
    verdict TEXT NOT NULL CHECK (verdict IN ('approve', 'return', 'reject', 'unclear', 'timed_out', 'failed')),
    code TEXT CHECK (code IS NULL OR (length(code) BETWEEN 1 AND 32 AND code NOT GLOB '*[^a-z_]*')),
    note TEXT,
    branch TEXT,
    actor TEXT NOT NULL CHECK (json_valid(actor)),
    taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
    return_no INTEGER NOT NULL CHECK (return_no >= 0),
    created_at TEXT NOT NULL,
    CHECK ((review_step_run_id IS NULL) <> (item_id IS NULL)),
    CHECK (item_id IS NULL OR json_extract(actor, '$.kind') IN ('human', 'system')),
    CHECK ((verdict IN ('unclear', 'failed')) = (code IS NOT NULL)),
    CHECK (branch IS NULL OR verdict = 'return')
);
CREATE INDEX review_verdicts_by_run ON review_verdicts (run_id);

CREATE TRIGGER review_verdicts_journal BEFORE INSERT ON review_verdicts
WHEN NOT EXISTS (
    SELECT 1 FROM handoff_deliveries d
    WHERE d.id = NEW.delivery_id AND d.from_step_run = NEW.producer_step_run_id AND d.from_run = NEW.run_id)
  OR (NEW.review_step_run_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM step_runs r
    WHERE r.id = NEW.review_step_run_id AND r.review_of = NEW.producer_step_run_id
      AND r.run_id = NEW.run_id AND NEW.taint >= r.taint))
  OR (NEW.item_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM inbox_items i
    WHERE i.id = NEW.item_id AND i.review_delivery = NEW.delivery_id
      AND i.step_run_id = NEW.producer_step_run_id AND NEW.taint >= i.taint))
BEGIN SELECT RAISE(ABORT, 'a verdict names its producer, its reviewer and its delivery as the journal holds them, with at least the reviewer''s taint'); END;
CREATE TRIGGER review_verdicts_fixed BEFORE UPDATE ON review_verdicts
BEGIN SELECT RAISE(ABORT, 'a verdict never changes'); END;
CREATE TRIGGER review_verdicts_kept BEFORE DELETE ON review_verdicts
BEGIN SELECT RAISE(ABORT, 'a verdict is never deleted'); END;

-- ---------------------------------------------------------------- a person's Review item

-- A person reviewer's item names the held delivery it reviews, set when it
-- is made and never changed; once expired (Q3) it never changes again, so
-- it is never resolved, answered, applied or closed.
ALTER TABLE inbox_items ADD COLUMN review_delivery TEXT REFERENCES handoff_deliveries(id);
ALTER TABLE inbox_items ADD COLUMN expired_at TEXT;

CREATE TRIGGER inbox_items_review_made BEFORE INSERT ON inbox_items
WHEN NEW.expired_at IS NOT NULL
  OR (NEW.review_delivery IS NOT NULL AND (NEW.kind IS NOT 'review' OR NOT EXISTS (
        SELECT 1 FROM handoff_deliveries d
        WHERE d.id = NEW.review_delivery AND d.from_step_run = NEW.step_run_id AND d.review = 'held')))
BEGIN SELECT RAISE(ABORT, 'a hand-off''s Review item names its held delivery, and an item is made unexpired'); END;
CREATE TRIGGER inbox_items_review_delivery_fixed BEFORE UPDATE OF review_delivery ON inbox_items
WHEN NEW.review_delivery IS NOT OLD.review_delivery
BEGIN SELECT RAISE(ABORT, 'a Review item''s delivery never changes'); END;
CREATE TRIGGER inbox_items_expire_once BEFORE UPDATE OF expired_at ON inbox_items
WHEN NEW.expired_at IS NOT OLD.expired_at
  AND (OLD.expired_at IS NOT NULL OR NEW.expired_at IS NULL OR OLD.review_delivery IS NULL
       OR OLD.status IS NOT 'open' OR OLD.closed IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'only an open hand-off Review item expires, once'); END;
CREATE TRIGGER inbox_items_expired_never_change BEFORE UPDATE ON inbox_items
WHEN OLD.expired_at IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an expired Inbox item never changes'); END;

-- ---------------------------------------------------------------- the return note

-- A `review_note` input (D8) names its verdict, a return with a note of
-- the same run, under `review-note:<step>@<attempt>`, with at least the
-- verdict's taint, and taints its reader; it never changes.
ALTER TABLE step_inputs ADD COLUMN from_verdict TEXT REFERENCES review_verdicts(id);

CREATE TRIGGER step_inputs_review_note_edge BEFORE INSERT ON step_inputs
WHEN (NEW.kind IS 'review_note') <> (NEW.from_verdict IS NOT NULL)
  OR (NEW.from_verdict IS NOT NULL AND (
        NEW.from_step_run IS NOT NULL OR NEW.from_item IS NOT NULL
        OR NEW.from_row IS NOT NULL OR NEW.from_delivery IS NOT NULL
        OR NEW.taint < COALESCE((SELECT taint FROM review_verdicts WHERE id = NEW.from_verdict), 2)
        OR NEW.label IS NOT (
            SELECT 'review-note:' || p.step_key || '@' || p.attempt
            FROM review_verdicts v JOIN step_runs p ON p.id = v.producer_step_run_id
            WHERE v.id = NEW.from_verdict)
        OR NOT EXISTS (
            SELECT 1 FROM review_verdicts v JOIN step_runs s ON s.id = NEW.step_run_id
            WHERE v.id = NEW.from_verdict AND v.run_id = s.run_id
              AND v.verdict = 'return' AND v.note IS NOT NULL)))
BEGIN SELECT RAISE(ABORT, 'a review_note input names its return verdict, under its label, with at least its taint'); END;
CREATE TRIGGER step_inputs_review_note_taints_reader AFTER INSERT ON step_inputs
WHEN NEW.kind IS 'review_note' AND NEW.taint IS 1
BEGIN
    UPDATE step_runs SET taint = 1 WHERE id = NEW.step_run_id AND taint IS NOT 1;
END;
CREATE TRIGGER step_inputs_review_note_fixed BEFORE UPDATE ON step_inputs
WHEN OLD.kind IS 'review_note' OR NEW.kind IS 'review_note'
  OR OLD.from_verdict IS NOT NULL OR NEW.from_verdict IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a review_note input never changes, and no other input becomes one'); END;
