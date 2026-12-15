-- 0045: external-effect calls wait for your approval (epic 4 story 8;
-- AD-8, AD-10, AD-11, AD-15, AD-25, AD-28; RULE-10).
--
-- Additive and forward-only: one new table, its index and its integrity
-- triggers. Nothing is rewritten, moved or dropped.

-- An external-effect tool call held for a person's decision, one per
-- Approval item (an attempt asks one). The payload (tool, host, the
-- arguments exactly as the model sent them, their size, sha256 and first
-- record) is written once and never changes; Approve once runs exactly
-- these bytes. `tool_call_id` and `call_seq` are the place the call takes
-- in `tool_calls` once it is denied, begun or returned (no row before).
-- Status moves only forward: held -> approved | denied; approved ->
-- running | returned; running -> done | returned. A call approved or begun
-- when its process ended is `returned` by the next resume, never run again
-- (AD-8). Never deleted.
CREATE TABLE tool_approvals (
    id TEXT PRIMARY KEY,
    item_id TEXT NOT NULL UNIQUE REFERENCES inbox_items(id),
    run_id TEXT NOT NULL REFERENCES runs(id),
    step_run_id TEXT NOT NULL UNIQUE REFERENCES step_runs(id),
    tool_call_id TEXT NOT NULL UNIQUE,
    call_seq INTEGER NOT NULL CHECK (call_seq >= 1),
    model_call_id TEXT NOT NULL,
    tool TEXT NOT NULL,
    host TEXT,
    arguments_json TEXT NOT NULL,
    arguments_sha256 TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    first_record TEXT,
    status TEXT NOT NULL CHECK (status IN ('held', 'approved', 'denied', 'running', 'done', 'returned')),
    decided_by TEXT,
    created_at TEXT NOT NULL,
    decided_at TEXT,
    finished_at TEXT
);

CREATE INDEX tool_approvals_run ON tool_approvals (run_id);

CREATE TRIGGER tool_approvals_held_on_insert BEFORE INSERT ON tool_approvals
WHEN NEW.status <> 'held' OR NEW.decided_by IS NOT NULL OR NEW.decided_at IS NOT NULL
    OR NEW.finished_at IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a held call is written held, undecided'); END;

CREATE TRIGGER tool_approvals_payload_fixed BEFORE UPDATE OF id, item_id, run_id,
    step_run_id, tool_call_id, call_seq, model_call_id, tool, host, arguments_json,
    arguments_sha256, size_bytes, first_record, created_at ON tool_approvals
BEGIN SELECT RAISE(ABORT, 'a held call''s payload never changes'); END;

CREATE TRIGGER tool_approvals_forward_only BEFORE UPDATE OF status ON tool_approvals
WHEN NOT (
    (OLD.status = 'held' AND NEW.status IN ('approved', 'denied'))
    OR (OLD.status = 'approved' AND NEW.status IN ('running', 'returned'))
    OR (OLD.status = 'running' AND NEW.status IN ('done', 'returned'))
)
BEGIN SELECT RAISE(ABORT, 'a held call''s status moves only forward, once'); END;

CREATE TRIGGER tool_approvals_decided_once BEFORE UPDATE OF decided_by, decided_at ON tool_approvals
WHEN OLD.decided_at IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a held call is decided once'); END;

CREATE TRIGGER tool_approvals_no_delete BEFORE DELETE ON tool_approvals
BEGIN SELECT RAISE(ABORT, 'a held call is never deleted'); END;
