-- 0029: an AI review at its return limit escalates to a person (epic 4
-- story 26; AD-42 "Escalation to a person", amended 2026-12-09; AD-7,
-- AD-15, AD-28).
--
-- Forward-only. 0022 made `review_verdicts` one verdict per producing
-- attempt and per delivery (column UNIQUE). An escalation needs a second
-- one: the AI reviewer's return past `max_returns` is journaled on the
-- held attempt, and the person's decision on the Review item it raised is
-- a second row on the same attempt and delivery. SQLite cannot drop a
-- column constraint, so the table is rebuilt with its own procedure
-- (create, copy, drop, rename), as 0028 did; the migrator runs the step
-- with foreign keys off, and AD-7's pre-migration copy is taken first.
--
-- Every column and every other constraint is kept. In place of the two
-- column UNIQUEs: at most one AI verdict and at most one item verdict per
-- attempt and per delivery (partial unique indexes), and a second row on
-- an attempt only from a Review item after that attempt's AI verdict
-- escalated. "Escalated" is not stored: an AI return or unclear verdict of
-- the gate whose number is past the pinned `review_max_returns`. After it,
-- no AI verdict of that gate is taken; before it, no Review item is made on
-- a gate an AI reviews.
--
-- Every row is copied as it is. Dropping the table dropped its triggers and
-- its index; they are made again exactly as 0022, 0023 and 0027 made them,
-- after the copy. 0022's `step_inputs_review_note_edge` reads the table,
-- and SQLite's rename checks every trigger, so it is dropped before the
-- rename and made again, word for word, after it.
CREATE TABLE review_verdicts_0029 (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs(id),
    producer_step_run_id TEXT NOT NULL REFERENCES step_runs(id),
    review_step_run_id TEXT UNIQUE REFERENCES step_runs(id),
    item_id TEXT UNIQUE REFERENCES inbox_items(id),
    delivery_id TEXT NOT NULL REFERENCES handoff_deliveries(id),
    verdict TEXT NOT NULL CHECK (verdict IN ('approve', 'return', 'reject', 'unclear', 'timed_out', 'failed')),
    code TEXT CHECK (code IS NULL OR (length(code) BETWEEN 1 AND 32 AND code NOT GLOB '*[^a-z_]*')),
    note TEXT,
    branch TEXT,
    actor TEXT NOT NULL CHECK (json_valid(actor)),
    taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
    return_no INTEGER NOT NULL CHECK (return_no >= 0),
    created_at TEXT NOT NULL,
    version_id TEXT REFERENCES document_versions(id),
    shown_attempt TEXT REFERENCES step_runs(id),
    shown_kinds TEXT,
    shown_bytes INTEGER,
    CHECK ((review_step_run_id IS NULL) <> (item_id IS NULL)),
    CHECK (item_id IS NULL OR json_extract(actor, '$.kind') IN ('human', 'system')),
    CHECK ((verdict IN ('unclear', 'failed')) = (code IS NOT NULL)),
    CHECK (branch IS NULL OR verdict = 'return')
);
INSERT INTO review_verdicts_0029 (id, run_id, producer_step_run_id, review_step_run_id, item_id, delivery_id, verdict, code, note, branch, actor, taint, return_no, created_at, version_id, shown_attempt, shown_kinds, shown_bytes)
    SELECT id, run_id, producer_step_run_id, review_step_run_id, item_id, delivery_id, verdict, code, note, branch, actor, taint, return_no, created_at, version_id, shown_attempt, shown_kinds, shown_bytes
    FROM review_verdicts;
DROP TRIGGER step_inputs_review_note_edge;
DROP TABLE review_verdicts;
ALTER TABLE review_verdicts_0029 RENAME TO review_verdicts;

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

CREATE INDEX review_verdicts_by_run ON review_verdicts (run_id);

-- 0022's one verdict per attempt and per delivery, now per kind of
-- reviewer: one AI verdict and one item verdict at most.
CREATE UNIQUE INDEX review_verdicts_one_ai_per_producer ON review_verdicts (producer_step_run_id) WHERE review_step_run_id IS NOT NULL;
CREATE UNIQUE INDEX review_verdicts_one_ai_per_delivery ON review_verdicts (delivery_id) WHERE review_step_run_id IS NOT NULL;
CREATE UNIQUE INDEX review_verdicts_one_item_per_producer ON review_verdicts (producer_step_run_id) WHERE item_id IS NOT NULL;
CREATE UNIQUE INDEX review_verdicts_one_item_per_delivery ON review_verdicts (delivery_id) WHERE item_id IS NOT NULL;

-- 0022, word for word.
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

-- 0023, word for word.
CREATE TRIGGER review_verdicts_shown_version BEFORE INSERT ON review_verdicts
WHEN NEW.version_id IS NOT (SELECT payload_document_version FROM handoff_deliveries WHERE id = NEW.delivery_id)
BEGIN SELECT RAISE(ABORT, 'a verdict records the version its delivery carries, the one its reviewer was shown'); END;

-- 0027, word for word.
CREATE TRIGGER review_verdicts_shown_copied BEFORE INSERT ON review_verdicts
WHEN (NEW.shown_attempt, NEW.shown_kinds, NEW.shown_bytes) IS NOT (
    SELECT producer_step_run_id, kinds, bytes FROM review_shown
     WHERE (NEW.review_step_run_id IS NOT NULL AND review_step_run_id = NEW.review_step_run_id)
        OR (NEW.item_id IS NOT NULL AND item_id = NEW.item_id))
BEGIN SELECT RAISE(ABORT, 'a verdict copies the shown record of its review'); END;

-- Story 4.26: a second verdict on an attempt is a person's, on the Review
-- item its AI verdict escalated to.
CREATE TRIGGER review_verdicts_second_only_escalated BEFORE INSERT ON review_verdicts
WHEN EXISTS (SELECT 1 FROM review_verdicts WHERE producer_step_run_id = NEW.producer_step_run_id)
 AND NOT (NEW.item_id IS NOT NULL AND EXISTS (
    SELECT 1 FROM review_verdicts v
      JOIN step_runs p ON p.id = v.producer_step_run_id
      JOIN run_hand_offs h ON h.run_id = v.run_id AND h.from_step = p.step_key AND h.review_seat IS NOT NULL
     WHERE v.producer_step_run_id = NEW.producer_step_run_id AND v.review_step_run_id IS NOT NULL
       AND v.verdict IN ('return', 'unclear') AND v.return_no > h.review_max_returns))
BEGIN SELECT RAISE(ABORT, 'an attempt has one verdict, and a second only from the person its AI review escalated to'); END;

-- Story 4.26: once a gate escalated, no AI verdict of it is taken.
CREATE TRIGGER review_verdicts_no_ai_after_escalation BEFORE INSERT ON review_verdicts
WHEN NEW.review_step_run_id IS NOT NULL AND EXISTS (
    SELECT 1 FROM review_verdicts v
      JOIN step_runs p ON p.id = v.producer_step_run_id
      JOIN step_runs q ON q.id = NEW.producer_step_run_id
      JOIN run_hand_offs h ON h.run_id = v.run_id AND h.from_step = p.step_key AND h.review_seat IS NOT NULL
     WHERE v.run_id = NEW.run_id AND p.step_key = q.step_key AND v.review_step_run_id IS NOT NULL
       AND v.verdict IN ('return', 'unclear') AND v.return_no > h.review_max_returns)
BEGIN SELECT RAISE(ABORT, 'a gate that escalated to a person takes no AI verdict'); END;

-- Story 4.26: a hand-off's Review item on a gate an AI reviews is made only
-- after that gate escalated.
CREATE TRIGGER inbox_items_review_only_escalated BEFORE INSERT ON inbox_items
WHEN NEW.review_delivery IS NOT NULL AND EXISTS (
    SELECT 1 FROM step_runs p
      JOIN run_hand_offs h ON h.run_id = p.run_id AND h.from_step = p.step_key AND h.review_seat IS NOT NULL
     WHERE p.id = NEW.step_run_id AND h.review_person = 0)
 AND NOT EXISTS (
    SELECT 1 FROM review_verdicts v
      JOIN step_runs p ON p.id = v.producer_step_run_id
      JOIN step_runs q ON q.id = NEW.step_run_id
      JOIN run_hand_offs h ON h.run_id = v.run_id AND h.from_step = p.step_key AND h.review_seat IS NOT NULL
     WHERE v.run_id = q.run_id AND p.step_key = q.step_key AND v.review_step_run_id IS NOT NULL
       AND v.verdict IN ('return', 'unclear') AND v.return_no > h.review_max_returns)
BEGIN SELECT RAISE(ABORT, 'a gate an AI reviews raises a Review item only once it escalated to a person'); END;
