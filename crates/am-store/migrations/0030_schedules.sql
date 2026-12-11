-- 0030: schedules fire runs (epic 4 story 1; AD-7, AD-18, AD-19, AD-24).
--
-- Forward-only. A trigger is its workflow id and its index in that
-- workflow's `triggers:` list: two columns on `triggers`, unique together
-- where set (the spike's rows have neither). One schedule notice per
-- (trigger, interrupted run) (DR-241, owner 2026-12-12), unique in the
-- store. A run start's idempotency key names the one run it started
-- (owner answer 5).
ALTER TABLE triggers ADD COLUMN workflow TEXT;
ALTER TABLE triggers ADD COLUMN trigger_index INTEGER;
CREATE UNIQUE INDEX triggers_workflow_index
    ON triggers (workflow, trigger_index) WHERE workflow IS NOT NULL;

CREATE TABLE schedule_notices (
    trigger_id TEXT NOT NULL,
    run_id TEXT NOT NULL REFERENCES runs(id),
    item_id TEXT NOT NULL REFERENCES inbox_items(id),
    created_at TEXT NOT NULL,
    PRIMARY KEY (trigger_id, run_id)
);

CREATE TABLE run_start_keys (
    idempotency_key TEXT PRIMARY KEY,
    workflow TEXT NOT NULL,
    run_id TEXT NOT NULL,
    created_at TEXT NOT NULL
);
