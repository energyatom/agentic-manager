-- 0052 (story 4.18c; owner, 2026-12-17: PR 217 questions 1 and 13; AD-15,
-- AD-16, AD-28). The run journal gains each destination's base URL path,
-- as the approval record (0050) holds it; a row from before has none
-- (''). `run_accounts` stays append-only: its triggers are unchanged.
ALTER TABLE run_accounts ADD COLUMN path TEXT NOT NULL DEFAULT '';

-- The hold is an Inbox notice. `notices` is rebuilt exactly as 0043 did,
-- only to widen its `kind` CHECK with `config_held`; the rows are counted
-- before the copy and after the rename, and a difference fails the step.
CREATE TEMP TABLE notices_0052_before (n INTEGER NOT NULL);
INSERT INTO notices_0052_before (n) SELECT COUNT(*) FROM notices;

CREATE TABLE notices_0052 (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('config_invalid', 'schedule_invalid', 'budget_alert', 'fire_skipped', 'load_cleanup_failed', 'load_parser_not_started', 'load_duplicate_left', 'config_held')),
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

INSERT INTO notices_0052 (id, kind, title, body, detail, detail_untrusted, created_at, status, dismissed_by, dismissed_at)
SELECT id, kind, title, body, detail, detail_untrusted, created_at, status, dismissed_by, dismissed_at
FROM notices ORDER BY rowid;

DROP TABLE notices;
ALTER TABLE notices_0052 RENAME TO notices;

CREATE INDEX notices_open ON notices (status, created_at);

CREATE TEMP TABLE notices_0052_check (ok INTEGER NOT NULL CHECK (ok = 1));
INSERT INTO notices_0052_check (ok)
SELECT (SELECT n FROM notices_0052_before) = (SELECT COUNT(*) FROM notices);

DROP TABLE notices_0052_check;
DROP TABLE notices_0052_before;
