-- 0049: the approved grant set (epic 4 story 18, '4.18a'; AD-7, AD-15,
-- AD-16; DR-037, DR-038, DR-133). Additive only.
--
-- The config files a person approved on this Mac, as a versioned, hashed,
-- append-only record: every start compares the project it is about to
-- use with the latest version and is held while anything widens. A
-- version is written only by the store's typed approval command (a
-- person's first-load confirmation or Reload) and by the follow-on of an
-- app write inside the config History commit; never changed or deleted.
-- `hash` is sha256 over the version's files sorted by path, each as path,
-- NUL, its length as 8 bytes big-endian, its bytes; the reader recomputes
-- it and refuses a version whose hash does not match.

CREATE TABLE approved_grant_sets (
    version INTEGER PRIMARY KEY CHECK (version >= 1),
    approved_at TEXT NOT NULL,
    actor TEXT NOT NULL CHECK (json_valid(actor)),
    reason TEXT NOT NULL CHECK (reason IN ('create', 'first_load', 'reload', 'apply')),
    hash TEXT NOT NULL CHECK (length(hash) = 64)
);

CREATE TABLE approved_grant_files (
    version INTEGER NOT NULL REFERENCES approved_grant_sets(version),
    path TEXT NOT NULL CHECK (length(path) > 0),
    bytes BLOB NOT NULL,
    PRIMARY KEY (version, path)
);

CREATE TRIGGER approved_grant_sets_in_order BEFORE INSERT ON approved_grant_sets
WHEN NEW.version <> COALESCE((SELECT MAX(version) FROM approved_grant_sets), 0) + 1
BEGIN
    SELECT RAISE(ABORT, 'approved_grant_sets: a version follows the latest one');
END;

CREATE TRIGGER approved_grant_sets_no_update BEFORE UPDATE ON approved_grant_sets
BEGIN SELECT RAISE(ABORT, 'approved_grant_sets is append-only'); END;

CREATE TRIGGER approved_grant_sets_no_delete BEFORE DELETE ON approved_grant_sets
BEGIN SELECT RAISE(ABORT, 'approved_grant_sets is append-only'); END;

CREATE TRIGGER approved_grant_files_no_update BEFORE UPDATE ON approved_grant_files
BEGIN SELECT RAISE(ABORT, 'approved_grant_files is append-only'); END;

CREATE TRIGGER approved_grant_files_no_delete BEFORE DELETE ON approved_grant_files
BEGIN SELECT RAISE(ABORT, 'approved_grant_files is append-only'); END;

-- The hash (the formula above) of every tracked file as the config writer
-- read them just before an intent's write; NULL when it did not read them.
-- An app write moves the approved set only when this is the set's hash
-- (review round 1 of PR 213).
ALTER TABLE config_intents ADD COLUMN tracked_before_sha256 TEXT
    CHECK (tracked_before_sha256 IS NULL OR length(tracked_before_sha256) = 64);
