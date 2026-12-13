-- Story 4.5: the run a catch-up fire started or queued, so that pausing its
-- schedule can cancel the ones still queued (a paused trigger never catches
-- up). NULL for every other fire.
ALTER TABLE fires ADD COLUMN run_id TEXT;

-- Owner answers to PR 158 (2026-12-13): skipped schedule fires are a
-- notice. `notices` is rebuilt exactly as 0035 did, only to widen its
-- `kind` CHECK with `fire_skipped`; the rows are counted before the
-- copy and after the rename, and a difference fails the step.
CREATE TEMP TABLE notices_0038_before (n INTEGER NOT NULL);
INSERT INTO notices_0038_before (n) SELECT COUNT(*) FROM notices;

CREATE TABLE notices_0038 (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('config_invalid', 'schedule_invalid', 'budget_alert', 'fire_skipped')),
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

INSERT INTO notices_0038 (id, kind, title, body, detail, detail_untrusted, created_at, status, dismissed_by, dismissed_at)
SELECT id, kind, title, body, detail, detail_untrusted, created_at, status, dismissed_by, dismissed_at
FROM notices ORDER BY rowid;

DROP TABLE notices;
ALTER TABLE notices_0038 RENAME TO notices;

CREATE INDEX notices_open ON notices (status, created_at);

CREATE TEMP TABLE notices_0038_check (ok INTEGER NOT NULL CHECK (ok = 1));
INSERT INTO notices_0038_check (ok)
SELECT (SELECT n FROM notices_0038_before) = (SELECT COUNT(*) FROM notices);

DROP TABLE notices_0038_check;
DROP TABLE notices_0038_before;
