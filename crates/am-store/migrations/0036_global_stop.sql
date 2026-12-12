-- 0036: Stop everything holds across restarts (epic 4 story 4; R6; AD-20
-- as amended 2026-12-12: "only an explicit Human release command clears
-- the stop flag").
--
-- Additive and forward-only: one table holding at most one row, the
-- persisted global stop flag. The row exists while Stop everything holds
-- and is removed by the person's release (the audit log keeps both:
-- `stop.set` and `stop.released`). Nothing else changes; schedules paused
-- with reason stop use the existing `triggers.state` (`paused:stop`).
CREATE TABLE global_stop (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    set_at TEXT NOT NULL,
    -- The actor as JSON (a person's, the writer checks).
    set_by TEXT NOT NULL,
    -- The stop request's nonce when the stop came through `agentic serve`.
    nonce TEXT,
    -- How many schedules the last set paused with reason stop.
    paused INTEGER NOT NULL DEFAULT 0 CHECK (paused >= 0)
);
