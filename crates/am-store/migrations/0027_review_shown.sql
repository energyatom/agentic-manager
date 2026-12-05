-- 0027: a reviewer sees the producing step's inputs (epic 4 story 22;
-- AD-42 "Reviewer sees the producing step's inputs" and "Reviewer's
-- reach", AD-36, AD-10, AD-43; amended 2026-12-05).
--
-- Additive and forward-only: one new table, three columns on
-- `review_verdicts`, and the triggers that keep the writer's rules for the
-- record. No table is rebuilt and no existing trigger changes; AD-7's
-- pre-migration copy is taken first. The record's kinds name `documents`
-- (AD-42's third kind) so epic 7 story 2, which brings the named-document
-- input and its read site, needs no rebuild of this table; until then no
-- review is shown a document.

-- ---------------------------------------------------------------- the record

-- What one review was shown (never the text, never a copy of the edges,
-- AD-43): the producing attempt whose own edges were shown, the kinds
-- (`handoff`, `rows`, `documents`, sorted, joined by `,`; empty when
-- none) and the bytes of payload plus inputs. Keyed by the AI review's
-- step run or by the person's Review item, once; fixed and kept.
CREATE TABLE review_shown (
    id INTEGER PRIMARY KEY,
    review_step_run_id TEXT UNIQUE REFERENCES step_runs(id),
    item_id TEXT UNIQUE REFERENCES inbox_items(id),
    producer_step_run_id TEXT NOT NULL REFERENCES step_runs(id),
    kinds TEXT NOT NULL CHECK (kinds IN ('', 'documents', 'handoff', 'rows',
        'documents,handoff', 'documents,rows', 'handoff,rows', 'documents,handoff,rows')),
    bytes INTEGER NOT NULL CHECK (bytes BETWEEN 0 AND 1048576),
    created_at TEXT NOT NULL,
    CHECK ((review_step_run_id IS NULL) <> (item_id IS NULL))
);

-- The producing attempt is an attempt (no branch, no review) of the step
-- the review reviews, in the same run.
CREATE TRIGGER review_shown_producer BEFORE INSERT ON review_shown
WHEN NOT EXISTS (
    SELECT 1 FROM step_runs p JOIN step_runs reviewed
      ON reviewed.run_id = p.run_id AND reviewed.step_key = p.step_key
     AND reviewed.branch_key = '' AND p.branch_key = '' AND p.review_of IS NULL
    WHERE p.id = NEW.producer_step_run_id
      AND ((NEW.review_step_run_id IS NOT NULL AND reviewed.id = (
              SELECT review_of FROM step_runs WHERE id = NEW.review_step_run_id))
        OR (NEW.item_id IS NOT NULL AND reviewed.id = (
              SELECT step_run_id FROM inbox_items WHERE id = NEW.item_id AND review_delivery IS NOT NULL))))
BEGIN SELECT RAISE(ABORT, 'a review''s shown record names an attempt of the step it reviews'); END;
CREATE TRIGGER review_shown_fixed BEFORE UPDATE ON review_shown
BEGIN SELECT RAISE(ABORT, 'a review''s shown record never changes'); END;
CREATE TRIGGER review_shown_kept BEFORE DELETE ON review_shown
BEGIN SELECT RAISE(ABORT, 'a review''s shown record is never deleted'); END;

-- A verdict copies its review's record (NULL on every old verdict and on
-- a review that recorded none).
ALTER TABLE review_verdicts ADD COLUMN shown_attempt TEXT REFERENCES step_runs(id);
ALTER TABLE review_verdicts ADD COLUMN shown_kinds TEXT;
ALTER TABLE review_verdicts ADD COLUMN shown_bytes INTEGER;

CREATE TRIGGER review_verdicts_shown_copied BEFORE INSERT ON review_verdicts
WHEN (NEW.shown_attempt, NEW.shown_kinds, NEW.shown_bytes) IS NOT (
    SELECT producer_step_run_id, kinds, bytes FROM review_shown
     WHERE (NEW.review_step_run_id IS NOT NULL AND review_step_run_id = NEW.review_step_run_id)
        OR (NEW.item_id IS NOT NULL AND item_id = NEW.item_id))
BEGIN SELECT RAISE(ABORT, 'a verdict copies the shown record of its review'); END;
