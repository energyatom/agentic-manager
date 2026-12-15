-- 0047: Proposal items with no step run (epic 4 story 33, '4.33a'; AD-7,
-- AD-15, AD-28; owner, 2026-12-15).
--
-- A person's re-proposal makes a Proposal and its Inbox item with no step
-- run, so `inbox_items.run_id` and `step_run_id` and `proposals.run_id`,
-- `step_run_id` and `call_seq` become nullable. SQLite cannot change a
-- column's constraints, so both tables are rebuilt by its own procedure
-- (create, copy, drop, rename), in this step's one transaction (the
-- migrator's, with foreign keys off and `foreign_key_check` counted before
-- and after). Owner's rules: the rows of both tables and of every table
-- that refers to them are counted before and checked after (a mismatch
-- fails a CHECK and rolls the whole step back), `UNIQUE (step_run_id,
-- kind)` is kept (NULLs are distinct, so any number of step-run-less
-- Proposal items fit), and every index and trigger is recreated by its
-- latest text. The six triggers on other tables whose bodies name
-- `inbox_items` are dropped first and recreated verbatim last, since a
-- rename re-reads every trigger. The table checks allow a run-less
-- Proposal item (epic 8's Assistant), and the reader refuses one until then.

CREATE TEMP TABLE m0047_before (tbl TEXT PRIMARY KEY, n INTEGER NOT NULL);
INSERT INTO m0047_before (tbl, n)
SELECT 'inbox_items', COUNT(*) FROM inbox_items
UNION ALL SELECT 'proposals', COUNT(*) FROM proposals
UNION ALL SELECT 'step_inputs', COUNT(*) FROM step_inputs
UNION ALL SELECT 'context_overflows', COUNT(*) FROM context_overflows
UNION ALL SELECT 'review_shown', COUNT(*) FROM review_shown
UNION ALL SELECT 'review_verdicts', COUNT(*) FROM review_verdicts
UNION ALL SELECT 'schedule_notices', COUNT(*) FROM schedule_notices
UNION ALL SELECT 'budget_raises', COUNT(*) FROM budget_raises
UNION ALL SELECT 'budget_breaches', COUNT(*) FROM budget_breaches
UNION ALL SELECT 'tool_approvals', COUNT(*) FROM tool_approvals;

DROP TRIGGER context_overflows_fixed;
DROP TRIGGER context_overflows_never_applied_when_closed;
DROP TRIGGER step_runs_writes_set_at_start;
DROP TRIGGER step_runs_document_set_at_start;
DROP TRIGGER review_shown_producer;
DROP TRIGGER review_verdicts_journal;

CREATE TABLE inbox_items_0047 (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('review', 'approval', 'draft', 'question', 'budget_ask', 'failure', 'proposal')),
    status TEXT NOT NULL CHECK (status IN ('open', 'resolved')),
    run_id TEXT REFERENCES runs(id),
    step_run_id TEXT REFERENCES step_runs(id),
    payload TEXT REFERENCES step_runs(id),
    taint INTEGER NOT NULL DEFAULT 0 CHECK (taint IN (0, 1)),
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL,
    resolved_at TEXT,
    resolved_by TEXT,
    max_returns INTEGER CHECK (max_returns BETWEEN 0 AND 5),
    decision TEXT,
    note TEXT,
    choices TEXT,
    choice TEXT,
    closed TEXT CHECK (closed IS NULL OR closed IN ('run_cancelled')),
    closed_at TEXT,
    closed_by TEXT,
    review_delivery TEXT REFERENCES handoff_deliveries(id),
    expired_at TEXT,
    body_untrusted INTEGER NOT NULL DEFAULT 1 CHECK (body_untrusted IN (0, 1)),
    closed_refused TEXT CHECK (closed_refused IS NULL OR closed_refused = 'review_refused'),
    closed_refused_at TEXT,
    closed_refused_by TEXT,
    UNIQUE (step_run_id, kind),
    CHECK (
        (status = 'open' AND decision IS NULL AND note IS NULL AND resolved_by IS NULL AND resolved_at IS NULL)
        OR (status = 'resolved' AND decision IS NOT NULL AND resolved_by IS NOT NULL AND resolved_at IS NOT NULL)
    ),
    CHECK (step_run_id IS NOT NULL OR kind = 'proposal'),
    CHECK (run_id IS NOT NULL OR kind = 'proposal'),
    CHECK (run_id IS NOT NULL OR step_run_id IS NULL)
);

INSERT INTO inbox_items_0047 (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at, resolved_at, resolved_by, max_returns, decision, note, choices, choice, closed, closed_at, closed_by, review_delivery, expired_at, body_untrusted, closed_refused, closed_refused_at, closed_refused_by)
SELECT id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at, resolved_at, resolved_by, max_returns, decision, note, choices, choice, closed, closed_at, closed_by, review_delivery, expired_at, body_untrusted, closed_refused, closed_refused_at, closed_refused_by
FROM inbox_items ORDER BY rowid;

CREATE TABLE proposals_0047 (
    id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL UNIQUE REFERENCES inbox_items(id),
    run_id TEXT REFERENCES runs(id),
    step_run_id TEXT UNIQUE REFERENCES step_runs(id),
    call_seq INTEGER CHECK (call_seq >= 1),
    created_by TEXT NOT NULL,
    class TEXT NOT NULL CHECK (class IN ('tainted_origin', 'ordinary')),
    patches_json TEXT NOT NULL CHECK (json_valid(patches_json)),
    summary TEXT NOT NULL,
    privilege_widening INTEGER NOT NULL CHECK (privilege_widening IN (0, 1)),
    sources_json TEXT NOT NULL CHECK (json_valid(sources_json)),
    snapshot_hash TEXT NOT NULL,
    estimate_micro INTEGER CHECK (estimate_micro IS NULL OR estimate_micro >= 0),
    predecessor_id TEXT REFERENCES proposals(id),
    created_at TEXT NOT NULL,
    CHECK ((step_run_id IS NULL) = (call_seq IS NULL))
);

INSERT INTO proposals_0047 (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, estimate_micro, predecessor_id, created_at)
SELECT id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, estimate_micro, predecessor_id, created_at
FROM proposals ORDER BY rowid;

DROP TABLE proposals;
DROP TABLE inbox_items;
ALTER TABLE inbox_items_0047 RENAME TO inbox_items;
ALTER TABLE proposals_0047 RENAME TO proposals;

-- Every index and trigger of the two tables, by its latest text.
CREATE INDEX inbox_items_by_status ON inbox_items (status, created_at);
CREATE TRIGGER inbox_items_body_untrusted_only_rises BEFORE UPDATE OF body_untrusted ON inbox_items
WHEN NEW.body_untrusted < OLD.body_untrusted
BEGIN SELECT RAISE(ABORT, 'inbox_items.body_untrusted only rises'); END;
CREATE TRIGGER inbox_items_choice_once BEFORE UPDATE OF choice ON inbox_items
WHEN NEW.choice IS NOT OLD.choice AND (
       OLD.choice IS NOT NULL
    OR NEW.choice IS NULL
    OR OLD.choices IS NULL
    OR NEW.status <> 'resolved'
    OR NOT EXISTS (SELECT 1 FROM json_each(OLD.choices) WHERE value = NEW.choice)
)
BEGIN SELECT RAISE(ABORT, 'a Question''s choice is one it offers, set once when a person answers it'); END;
CREATE TRIGGER inbox_items_choices_fixed BEFORE UPDATE OF choices ON inbox_items
WHEN NEW.choices IS NOT OLD.choices
BEGIN SELECT RAISE(ABORT, 'a Question''s offered choices never change'); END;
CREATE TRIGGER inbox_items_choices_made BEFORE INSERT ON inbox_items
WHEN NEW.choice IS NOT NULL
  OR (NEW.choices IS NOT NULL AND (
        NEW.kind <> 'question'
     OR NOT json_valid(NEW.choices)
     OR json_type(NEW.choices) <> 'array'
     OR json_array_length(NEW.choices) = 0
     OR EXISTS (
          SELECT 1 FROM json_each(NEW.choices)
          WHERE value NOT IN ('split_input', 'use_fallback', 'continue_with_finished', 'retry_branches', 'fail_run')
             OR type <> 'text'
        )
     OR (SELECT COUNT(*) FROM json_each(NEW.choices))
          <> (SELECT COUNT(DISTINCT value) FROM json_each(NEW.choices))
     -- The overflow's choices and the fan-in's never mix (review round 1).
     OR (EXISTS (SELECT 1 FROM json_each(NEW.choices) WHERE value IN ('split_input', 'use_fallback'))
         AND EXISTS (SELECT 1 FROM json_each(NEW.choices)
                     WHERE value IN ('continue_with_finished', 'retry_branches', 'fail_run')))
  ))
BEGIN SELECT RAISE(ABORT, 'a Question offers its choices when it is made, each a known id once, and is made with none chosen'); END;
CREATE TRIGGER inbox_items_close_once BEFORE UPDATE OF closed, closed_at, closed_by ON inbox_items
WHEN (NEW.closed IS NOT OLD.closed OR NEW.closed_at IS NOT OLD.closed_at OR NEW.closed_by IS NOT OLD.closed_by)
  AND (
       OLD.closed IS NOT NULL
    OR NEW.closed IS NULL
    OR NEW.closed_at IS NULL
    OR NEW.closed_by IS NULL
    OR NEW.status IS NOT OLD.status
    OR NEW.decision IS NOT OLD.decision
    OR NEW.note IS NOT OLD.note
    OR NEW.resolved_at IS NOT OLD.resolved_at
    OR NEW.resolved_by IS NOT OLD.resolved_by
    OR NEW.choice IS NOT OLD.choice
    OR EXISTS (
        SELECT 1 FROM runs
        WHERE id = OLD.run_id
          AND (finished_at IS NOT NULL OR status IN ('succeeded', 'failed', 'cancelled'))
    )
  )
BEGIN SELECT RAISE(ABORT, 'an Inbox item is closed once, whole, decided nothing, while its run is unfinished'); END;
CREATE TRIGGER inbox_items_close_refused_once BEFORE UPDATE OF closed_refused, closed_refused_at, closed_refused_by ON inbox_items
WHEN (NEW.closed_refused IS NOT OLD.closed_refused OR NEW.closed_refused_at IS NOT OLD.closed_refused_at OR NEW.closed_refused_by IS NOT OLD.closed_refused_by)
  AND (
       NEW.closed_refused IS NULL
    OR NEW.closed_refused_at IS NULL
    OR NEW.closed_refused_by IS NULL
    OR json_extract(NEW.closed_refused_by, '$.kind') IS NOT 'human'
    OR OLD.kind <> 'review'
    OR OLD.status <> 'open'
    OR OLD.closed IS NOT NULL
    OR OLD.expired_at IS NOT NULL
    OR NEW.status IS NOT OLD.status
    OR NEW.decision IS NOT OLD.decision
    OR NEW.note IS NOT OLD.note
    OR NEW.resolved_at IS NOT OLD.resolved_at
    OR NEW.resolved_by IS NOT OLD.resolved_by
    OR NEW.taint IS NOT OLD.taint
    OR NEW.choice IS NOT OLD.choice
    OR NEW.closed IS NOT OLD.closed
    OR NEW.expired_at IS NOT OLD.expired_at
    OR NOT EXISTS (
        SELECT 1 FROM handoff_deliveries d JOIN step_runs p ON p.id = OLD.step_run_id
        WHERE d.id = OLD.review_delivery AND d.review = 'failed' AND p.status = 'failed'
    )
    OR EXISTS (SELECT 1 FROM review_verdicts WHERE item_id = OLD.id)
  )
BEGIN SELECT RAISE(ABORT, 'only the Review item a refused review left open is closed so, once, whole, by a person, deciding nothing'); END;
CREATE TRIGGER inbox_items_closed_never_change BEFORE UPDATE ON inbox_items
WHEN OLD.closed IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an Inbox item closed by a stop never changes'); END;
CREATE TRIGGER inbox_items_expire_once BEFORE UPDATE OF expired_at ON inbox_items
WHEN NEW.expired_at IS NOT OLD.expired_at
  AND (OLD.expired_at IS NOT NULL OR NEW.expired_at IS NULL OR OLD.review_delivery IS NULL
       OR OLD.status IS NOT 'open' OR OLD.closed IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'only an open hand-off Review item expires, once'); END;
CREATE TRIGGER inbox_items_expired_never_change BEFORE UPDATE ON inbox_items
WHEN OLD.expired_at IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an expired Inbox item never changes'); END;
CREATE TRIGGER inbox_items_fixed_fields BEFORE UPDATE OF id, kind, run_id, step_run_id, payload, title, body, created_at, max_returns ON inbox_items
BEGIN SELECT RAISE(ABORT, 'an Inbox item''s own fields never change'); END;
CREATE TRIGGER inbox_items_made_unclosed BEFORE INSERT ON inbox_items
WHEN NEW.closed IS NOT NULL OR NEW.closed_at IS NOT NULL OR NEW.closed_by IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an Inbox item is made with no close'); END;
CREATE TRIGGER inbox_items_made_unrefused BEFORE INSERT ON inbox_items
WHEN NEW.closed_refused IS NOT NULL OR NEW.closed_refused_at IS NOT NULL OR NEW.closed_refused_by IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an Inbox item is made with no close'); END;
CREATE TRIGGER inbox_items_never_replaced BEFORE INSERT ON inbox_items
WHEN EXISTS (
    SELECT 1 FROM inbox_items
    WHERE id = NEW.id OR (step_run_id = NEW.step_run_id AND kind = NEW.kind)
)
BEGIN SELECT RAISE(ABORT, 'an Inbox item is never replaced'); END;
CREATE TRIGGER inbox_items_refused_never_change BEFORE UPDATE ON inbox_items
WHEN OLD.closed_refused IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an Inbox item closed after a refused review never changes'); END;
CREATE TRIGGER inbox_items_resolved_never_change BEFORE UPDATE ON inbox_items
WHEN OLD.status = 'resolved' AND (
       OLD.closed IS NOT NULL
    OR NEW.closed IS NULL
    OR NEW.status IS NOT OLD.status
    OR NEW.decision IS NOT OLD.decision
    OR NEW.note IS NOT OLD.note
    OR NEW.resolved_at IS NOT OLD.resolved_at
    OR NEW.resolved_by IS NOT OLD.resolved_by
    OR NEW.taint IS NOT OLD.taint
    OR NEW.choices IS NOT OLD.choices
    OR NEW.choice IS NOT OLD.choice
)
BEGIN SELECT RAISE(ABORT, 'a resolved Inbox item never changes'); END;
CREATE TRIGGER inbox_items_review_delivery_fixed BEFORE UPDATE OF review_delivery ON inbox_items
WHEN NEW.review_delivery IS NOT OLD.review_delivery
BEGIN SELECT RAISE(ABORT, 'a Review item''s delivery never changes'); END;
CREATE TRIGGER inbox_items_review_made BEFORE INSERT ON inbox_items
WHEN NEW.expired_at IS NOT NULL
  OR (NEW.review_delivery IS NOT NULL AND (NEW.kind IS NOT 'review' OR NOT EXISTS (
        SELECT 1 FROM handoff_deliveries d
        WHERE d.id = NEW.review_delivery AND d.from_step_run = NEW.step_run_id AND d.review = 'held')))
BEGIN SELECT RAISE(ABORT, 'a hand-off''s Review item names its held delivery, and an item is made unexpired'); END;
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
CREATE TRIGGER inbox_items_taint_only_rises BEFORE UPDATE OF taint ON inbox_items
WHEN NEW.taint < OLD.taint
BEGIN SELECT RAISE(ABORT, 'inbox_items.taint only rises'); END;

CREATE INDEX proposals_run ON proposals (run_id);
CREATE TRIGGER proposals_never_change BEFORE UPDATE ON proposals
BEGIN SELECT RAISE(ABORT, 'a Proposal never changes'); END;
CREATE TRIGGER proposals_no_delete BEFORE DELETE ON proposals
BEGIN SELECT RAISE(ABORT, 'a Proposal is never deleted'); END;

-- The six triggers on other tables, verbatim.
CREATE TRIGGER context_overflows_fixed BEFORE UPDATE ON context_overflows
WHEN NEW.id IS NOT OLD.id
  OR NEW.step_run_id IS NOT OLD.step_run_id
  OR NEW.turn IS NOT OLD.turn
  OR NEW.link_index IS NOT OLD.link_index
  OR NEW.account IS NOT OLD.account
  OR NEW.model IS NOT OLD.model
  OR NEW.prompt_tokens IS NOT OLD.prompt_tokens
  OR NEW.output_tokens IS NOT OLD.output_tokens
  OR NEW.window IS NOT OLD.window
  OR NEW.window_source IS NOT OLD.window_source
  OR NEW.warning IS NOT OLD.warning
  OR NEW.calls_before IS NOT OLD.calls_before
  OR NEW.item_id IS NOT OLD.item_id
  OR NEW.created_at IS NOT OLD.created_at
  OR OLD.applied_at IS NOT NULL
  OR OLD.choice IS NOT NULL
  OR NEW.applied_at IS NULL
  OR NEW.choice IS NULL
  OR NOT EXISTS (
      SELECT 1 FROM inbox_items
      WHERE id = OLD.item_id AND status = 'resolved' AND choice = NEW.choice
  )
BEGIN SELECT RAISE(ABORT, 'an overflow record changes once: its choice and applied_at, from the answer'); END;
CREATE TRIGGER context_overflows_never_applied_when_closed BEFORE UPDATE OF applied_at ON context_overflows
WHEN NEW.applied_at IS NOT NULL
  AND EXISTS (SELECT 1 FROM inbox_items WHERE id = OLD.item_id AND closed IS NOT NULL)
BEGIN SELECT RAISE(ABORT, 'the answer to a Question closed by a stop is never applied'); END;
CREATE TRIGGER step_runs_writes_set_at_start BEFORE UPDATE OF seat, writes_table ON step_runs
WHEN NOT (
       (OLD.status = 'queued' AND NEW.status = 'running')
    OR (OLD.status = 'running' AND NEW.status = 'running' AND OLD.started_at IS NULL
        AND EXISTS (SELECT 1 FROM inbox_items i WHERE i.step_run_id = OLD.id
                    AND i.kind = 'question' AND i.status = 'resolved'
                    AND i.choice = 'continue_with_finished' AND i.closed IS NULL
                    AND json_extract(i.resolved_by, '$.kind') = 'human')
        AND OLD.writes_document IS NULL)
  )
  OR OLD.seat IS NOT NULL OR OLD.writes_table IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an attempt''s writes are set only when it starts'); END;
CREATE TRIGGER step_runs_document_set_at_start BEFORE UPDATE OF writes_document ON step_runs
WHEN NEW.writes_document IS NOT OLD.writes_document AND (
    NOT (
           (OLD.status = 'queued' AND NEW.status = 'running')
        OR (OLD.status = 'running' AND NEW.status = 'running' AND OLD.started_at IS NULL
            AND EXISTS (SELECT 1 FROM inbox_items i WHERE i.step_run_id = OLD.id
                        AND i.kind = 'question' AND i.status = 'resolved'
                        AND i.choice = 'continue_with_finished' AND i.closed IS NULL
                        AND json_extract(i.resolved_by, '$.kind') = 'human')
            AND OLD.seat IS NULL AND OLD.writes_table IS NULL)
    )
    OR OLD.writes_document IS NOT NULL
)
BEGIN SELECT RAISE(ABORT, 'an attempt''s document is set only when it starts, and never changed'); END;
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

-- The owner's count check: every counted table holds exactly the rows it
-- held before; any mismatch fails the CHECK and the step rolls back.
CREATE TEMP TABLE m0047_check (ok INTEGER NOT NULL CHECK (ok = 1));
INSERT INTO m0047_check (ok)
SELECT b.n = CASE b.tbl
    WHEN 'inbox_items' THEN (SELECT COUNT(*) FROM inbox_items)
    WHEN 'proposals' THEN (SELECT COUNT(*) FROM proposals)
    WHEN 'step_inputs' THEN (SELECT COUNT(*) FROM step_inputs)
    WHEN 'context_overflows' THEN (SELECT COUNT(*) FROM context_overflows)
    WHEN 'review_shown' THEN (SELECT COUNT(*) FROM review_shown)
    WHEN 'review_verdicts' THEN (SELECT COUNT(*) FROM review_verdicts)
    WHEN 'schedule_notices' THEN (SELECT COUNT(*) FROM schedule_notices)
    WHEN 'budget_raises' THEN (SELECT COUNT(*) FROM budget_raises)
    WHEN 'budget_breaches' THEN (SELECT COUNT(*) FROM budget_breaches)
    WHEN 'tool_approvals' THEN (SELECT COUNT(*) FROM tool_approvals)
END
FROM m0047_before b;
INSERT INTO m0047_check (ok) SELECT COUNT(*) = 10 FROM m0047_before;

DROP TABLE m0047_check;
DROP TABLE m0047_before;
