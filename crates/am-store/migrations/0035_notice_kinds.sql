-- 0035: the 80% alert as a notice (epic 4 story 3; owner-approved rebuild,
-- 2026-12-12; AD-7, AD-10, AD-28).
--
-- One step, one transaction: `notices` is rebuilt (SQLite's own procedure:
-- create, copy, drop, rename) only to widen its `kind` CHECK with
-- `budget_alert`. Every row keeps its id, kind, title, body, detail,
-- untrusted mark, created_at, status and dismissal. The rows are counted
-- before the copy and after the rename; when the counts differ, the
-- CHECK on a TEMP table fails the step and its transaction rolls back
-- (the pre-migration backup holds the database as it was).

CREATE TEMP TABLE notices_0035_before (n INTEGER NOT NULL);
INSERT INTO notices_0035_before (n) SELECT COUNT(*) FROM notices;

CREATE TABLE notices_0035 (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('config_invalid', 'schedule_invalid', 'budget_alert')),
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

INSERT INTO notices_0035 (id, kind, title, body, detail, detail_untrusted, created_at, status, dismissed_by, dismissed_at)
SELECT id, kind, title, body, detail, detail_untrusted, created_at, status, dismissed_by, dismissed_at
FROM notices ORDER BY rowid;

DROP TABLE notices;
ALTER TABLE notices_0035 RENAME TO notices;

CREATE INDEX notices_open ON notices (status, created_at);

CREATE TEMP TABLE notices_0035_check (ok INTEGER NOT NULL CHECK (ok = 1));
INSERT INTO notices_0035_check (ok)
SELECT (SELECT n FROM notices_0035_before) = (SELECT COUNT(*) FROM notices);

DROP TABLE notices_0035_check;
DROP TABLE notices_0035_before;
