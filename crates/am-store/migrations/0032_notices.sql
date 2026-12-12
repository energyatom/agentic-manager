-- 0032: notices not tied to a run (epic 4 story 1, Q8 addendum; owner
-- 2026-12-12; AD-10, AD-28).
--
-- Additive and forward-only: one new table, no existing row touched. A
-- notice tells a person something the app did that no run or step owns
-- (for now: schedules paused because the project's config does not load,
-- or because one schedule's timing cannot be worked out).
-- Its detail holds the config loader's finding, which quotes the project's
-- files: untrusted data at rest (AD-10), always marked so. Only a person
-- dismisses a notice, once.
CREATE TABLE notices (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('config_invalid', 'schedule_invalid')),
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    detail TEXT NOT NULL,
    detail_untrusted INTEGER NOT NULL DEFAULT 1 CHECK (detail_untrusted = 1),
    created_at TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'dismissed')),
    dismissed_by TEXT,
    dismissed_at TEXT,
    CHECK ((status = 'open') = (dismissed_at IS NULL)),
    CHECK ((dismissed_by IS NULL) = (dismissed_at IS NULL))
);

CREATE INDEX notices_open ON notices (status, created_at);
