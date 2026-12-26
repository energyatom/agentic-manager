-- Story 5.16 (AD-32): the first-run wizard's progress, one row per step a
-- person completed, in the project's own store. No row means the project
-- was never in the wizard. The writer takes a step only after the one
-- before it; a row is never changed or deleted.
CREATE TABLE wizard_steps (
    step INTEGER PRIMARY KEY CHECK (step BETWEEN 1 AND 4),
    done_by TEXT NOT NULL CHECK (length(done_by) > 0),
    done_at TEXT NOT NULL CHECK (length(done_at) > 0)
);

CREATE TRIGGER wizard_steps_no_update BEFORE UPDATE ON wizard_steps
BEGIN SELECT RAISE(ABORT, 'a completed wizard step is never changed'); END;

CREATE TRIGGER wizard_steps_no_delete BEFORE DELETE ON wizard_steps
BEGIN SELECT RAISE(ABORT, 'a completed wizard step is never deleted'); END;
