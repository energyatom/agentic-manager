-- 0023: the owner's document hold (epic 3 story 16b; AD-7, AD-8, AD-10,
-- AD-29 "Held versions", AD-42; owner, 2026-12-03: "Its version is saved
-- as "awaiting review", shown to the reviewer, never current, never handed
-- off or read by later steps until approved. On approve it becomes current
-- and raises its Draft. On return or fail it stays in history marked as
-- such, never deleted.").
--
-- Additive and forward-only: one column on `document_versions` (every old
-- version reads `unreviewed`), one new trigger, and three triggers made
-- again: 0012's `document_versions_name_their_attempt` and 0020's
-- `step_runs_versioned_output_fixed` gain the `waiting_review` exemption,
-- and 0012's `document_versions_no_update` lets the review column alone
-- move. No table is rebuilt; AD-7's pre-migration copy is taken first.

-- A version's review state: `unreviewed` (no review gate), or
-- `awaiting_review` while its attempt waits for its review, then
-- `approved`, `returned` or `failed`. Only `unreviewed` or `approved` is
-- current, handed off or read.
ALTER TABLE document_versions ADD COLUMN review TEXT NOT NULL DEFAULT 'unreviewed'
    CHECK (review IN ('unreviewed', 'awaiting_review', 'approved', 'returned', 'failed'));

-- Still append-only: no column but `review` ever changes (0012's
-- `document_versions_no_delete` keeps every row).
DROP TRIGGER document_versions_no_update;
CREATE TRIGGER document_versions_no_update BEFORE UPDATE ON document_versions
WHEN NEW.rowid IS NOT OLD.rowid OR NEW.id IS NOT OLD.id OR NEW.document_id IS NOT OLD.document_id
  OR NEW.version IS NOT OLD.version OR NEW.run_id IS NOT OLD.run_id OR NEW.attempt IS NOT OLD.attempt
  OR NEW.step_run_id IS NOT OLD.step_run_id OR NEW.taint IS NOT OLD.taint OR NEW.bytes IS NOT OLD.bytes
  OR NEW.created_at IS NOT OLD.created_at OR NEW.source_call_seq IS NOT OLD.source_call_seq
BEGIN SELECT RAISE(ABORT, 'document_versions is append-only'); END;

-- The review state moves one way, once: `awaiting_review` to `approved`,
-- `returned` or `failed`.
CREATE TRIGGER document_versions_review_one_way BEFORE UPDATE OF review ON document_versions
WHEN NEW.review IS NOT OLD.review
 AND NOT (OLD.review = 'awaiting_review' AND NEW.review IN ('approved', 'returned', 'failed'))
BEGIN SELECT RAISE(ABORT, 'a version''s review moves only from awaiting_review to approved, returned or failed'); END;

-- A version names its own attempt (0012), which either succeeded (the
-- version `unreviewed`) or waits for its review (the version
-- `awaiting_review`); it carries at least that attempt's taint.
DROP TRIGGER document_versions_name_their_attempt;
CREATE TRIGGER document_versions_name_their_attempt BEFORE INSERT ON document_versions
WHEN NOT EXISTS (
    SELECT 1 FROM step_runs
    WHERE id = NEW.step_run_id AND run_id = NEW.run_id AND attempt = NEW.attempt
      AND writes_document = NEW.document_id
      AND ((status = 'succeeded' AND NEW.review = 'unreviewed')
           OR (status = 'waiting_review' AND NEW.review = 'awaiting_review'))
      AND taint <= NEW.taint
)
BEGIN SELECT RAISE(ABORT, 'a version names its own succeeded (or, held, waiting_review) attempt, which journaled its document, and carries at least its taint'); END;

-- A version's text stays at rest (0012): a versioned attempt's output
-- never changes, and its status moves only out of `waiting_review` to an
-- end its verdict, stop or refusal names; to `succeeded` only once its
-- version is `approved` (the version is marked first).
DROP TRIGGER step_runs_versioned_output_fixed;
CREATE TRIGGER step_runs_versioned_output_fixed BEFORE UPDATE OF output, status ON step_runs
WHEN EXISTS (SELECT 1 FROM document_versions WHERE step_run_id = OLD.id)
 AND NOT (OLD.status = 'waiting_review' AND NEW.output IS OLD.output
          AND NEW.status IN ('waiting_review', 'succeeded', 'looped_back', 'failed', 'cancelled')
          AND (NEW.status IS NOT 'succeeded'
               OR EXISTS (SELECT 1 FROM document_versions WHERE step_run_id = OLD.id AND review = 'approved')))
BEGIN SELECT RAISE(ABORT, 'a versioned attempt''s output and status never change, and a held one succeeds only with its version approved'); END;

-- Owner item (b), the general rule (AD-42 "Approve makes current what was
-- seen"): a verdict records the version its reviewer was shown, the held
-- delivery's own document version (NULL for any other payload).
ALTER TABLE review_verdicts ADD COLUMN version_id TEXT REFERENCES document_versions(id);
CREATE TRIGGER review_verdicts_shown_version BEFORE INSERT ON review_verdicts
WHEN NEW.version_id IS NOT (SELECT payload_document_version FROM handoff_deliveries WHERE id = NEW.delivery_id)
BEGIN SELECT RAISE(ABORT, 'a verdict records the version its delivery carries, the one its reviewer was shown'); END;
