-- 0016: crash resume after kill -9 (epic 3 story 9; AD-8, AD-9, AD-10,
-- AD-24, AD-25; owner answers 2026-12-01: Q1 option 1, Q5 option 1 with its
-- three conditions, Q6 option 1). Additive and forward-only.
--
-- `turn_replies`: the assistant message of a settled tool turn (its text and
-- its tool calls, never any thinking text: DR-221), committed with the
-- call's settlement, with the attempt's taint marked at rest. A resume
-- rebuilds the attempt's conversation from these rows and the tool calls'
-- results, so only the call in flight at a kill is sent again.
CREATE TABLE turn_replies (
    call_id TEXT PRIMARY KEY REFERENCES model_calls(id),
    step_run_id TEXT NOT NULL REFERENCES step_runs(id),
    text TEXT NOT NULL,
    tool_calls_json TEXT NOT NULL,
    taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
    created_at TEXT NOT NULL
);

CREATE TRIGGER turn_replies_no_update BEFORE UPDATE ON turn_replies
BEGIN SELECT RAISE(ABORT, 'turn_replies is append-only'); END;
CREATE TRIGGER turn_replies_no_delete BEFORE DELETE ON turn_replies
BEGIN SELECT RAISE(ABORT, 'turn_replies is append-only'); END;
CREATE TRIGGER turn_replies_never_replaced BEFORE INSERT ON turn_replies
WHEN EXISTS (SELECT 1 FROM turn_replies WHERE call_id = NEW.call_id OR rowid = NEW.rowid)
BEGIN SELECT RAISE(ABORT, 'turn_replies is append-only: a reply is never replaced'); END;

-- An untrusted tool result's text, journaled on its call's row when it
-- finishes, always tainted (AD-10); set once, with the finish, never after.
ALTER TABLE tool_calls ADD COLUMN result_text TEXT;
ALTER TABLE tool_calls ADD COLUMN result_taint INTEGER CHECK (result_taint IS NULL OR result_taint IN (0, 1));

CREATE TRIGGER tool_calls_result_text_not_on_insert BEFORE INSERT ON tool_calls
WHEN NEW.result_text IS NOT NULL OR NEW.result_taint IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'a tool call''s result is journaled when it finishes'); END;

CREATE TRIGGER tool_calls_result_text_once BEFORE UPDATE OF result_text, result_taint ON tool_calls
WHEN (NEW.result_text IS NOT OLD.result_text OR NEW.result_taint IS NOT OLD.result_taint)
  AND (OLD.status IS NOT 'issued'
    OR NEW.status NOT IN ('succeeded', 'failed')
    OR NEW.result_kind IS NOT 'untrusted'
    OR NEW.result_text IS NULL
    OR NEW.result_taint IS NOT 1)
BEGIN SELECT RAISE(ABORT, 'a tool call''s journaled result is set once, with its finish, untrusted and tainted'); END;

-- One record per resume: the run, when, and the amounts of the calls it
-- marked lost (each settled at its reservation), summed from the ledger.
CREATE TABLE run_resumes (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs(id),
    at TEXT NOT NULL,
    lost_usd INTEGER NOT NULL,
    lost_company INTEGER NOT NULL,
    currency TEXT NOT NULL
);

-- The calls a resume marked lost; a call is named by one record only.
CREATE TABLE resume_lost_calls (
    resume_id TEXT NOT NULL REFERENCES run_resumes(id),
    call_id TEXT NOT NULL UNIQUE REFERENCES model_calls(id)
);

CREATE TRIGGER run_resumes_no_update BEFORE UPDATE ON run_resumes
BEGIN SELECT RAISE(ABORT, 'run_resumes is append-only'); END;
CREATE TRIGGER run_resumes_no_delete BEFORE DELETE ON run_resumes
BEGIN SELECT RAISE(ABORT, 'run_resumes is append-only'); END;
CREATE TRIGGER run_resumes_never_replaced BEFORE INSERT ON run_resumes
WHEN EXISTS (SELECT 1 FROM run_resumes WHERE id = NEW.id OR rowid = NEW.rowid)
BEGIN SELECT RAISE(ABORT, 'run_resumes is append-only: a record is never replaced'); END;
CREATE TRIGGER resume_lost_calls_no_update BEFORE UPDATE ON resume_lost_calls
BEGIN SELECT RAISE(ABORT, 'resume_lost_calls is append-only'); END;
CREATE TRIGGER resume_lost_calls_no_delete BEFORE DELETE ON resume_lost_calls
BEGIN SELECT RAISE(ABORT, 'resume_lost_calls is append-only'); END;
CREATE TRIGGER resume_lost_calls_never_replaced BEFORE INSERT ON resume_lost_calls
WHEN EXISTS (SELECT 1 FROM resume_lost_calls WHERE call_id = NEW.call_id OR rowid = NEW.rowid)
BEGIN SELECT RAISE(ABORT, 'resume_lost_calls is append-only: a lost call is named by one record'); END;
