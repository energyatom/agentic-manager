-- 0024: the tools offered to an attempt (epic 3 story 13; AD-8, AD-24).
--
-- Additive and forward-only: one new append-only table. ToolGate's offer
-- is fixed for an attempt, so the names are journaled once per attempt
-- (insert-or-ignore on a later turn), on their own command, and the run's
-- journal shows what the model was offered.
CREATE TABLE attempt_tools (
    step_run_id TEXT NOT NULL REFERENCES step_runs(id),
    tool TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (step_run_id, tool)
);

CREATE TRIGGER attempt_tools_no_update BEFORE UPDATE ON attempt_tools
BEGIN SELECT RAISE(ABORT, 'attempt_tools is append-only'); END;
CREATE TRIGGER attempt_tools_no_delete BEFORE DELETE ON attempt_tools
BEGIN SELECT RAISE(ABORT, 'attempt_tools is append-only'); END;
