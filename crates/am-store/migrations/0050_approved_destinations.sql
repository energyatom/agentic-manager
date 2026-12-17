-- 0050: where each listed Account sends its calls, as a person approved it
-- (epic 4 story 18, '4.18b'; AD-15, AD-16, AD-17; DR-093, DR-100, DR-066).
-- Additive only.
--
-- Each version of the approved grant set carries the destinations of the
-- listed Accounts the project uses: provider, scheme, host, port and the
-- base URL's path (no trailing `/`; empty for none), one row per Account.
-- A run calls a listed Account only when the latest version holds its
-- destination as it is now; a change holds the project until a person
-- confirms it (Reload). Rows are written only with their version (a
-- person's approval carries a new list or the latest one forward; an app
-- write's follow-on carries the latest one forward) and never changed or
-- deleted. `destinations_sha256` is sha256 over the rows sorted by Account
-- id, each as id, NUL, provider, NUL, scheme, NUL, host, NUL, port in
-- decimal, NUL, path, then a newline; the reader recomputes it and refuses
-- a version whose rows do not match. NULL (a version written before this
-- migration) means no record at all, carried forward as no record: a start
-- that would use a cloud Account on it is held until a Reload records one.

ALTER TABLE approved_grant_sets ADD COLUMN destinations_sha256 TEXT
    CHECK (destinations_sha256 IS NULL OR length(destinations_sha256) = 64);

CREATE TABLE approved_destinations (
    version INTEGER NOT NULL REFERENCES approved_grant_sets(version),
    account_id TEXT NOT NULL CHECK (length(account_id) > 0),
    provider TEXT NOT NULL,
    scheme TEXT NOT NULL CHECK (scheme IN ('http', 'https')),
    host TEXT NOT NULL CHECK (length(host) > 0),
    port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    path TEXT NOT NULL CHECK (path = '' OR substr(path, 1, 1) = '/'),
    PRIMARY KEY (version, account_id)
);

CREATE TRIGGER approved_destinations_no_update BEFORE UPDATE ON approved_destinations
BEGIN SELECT RAISE(ABORT, 'approved_destinations is append-only'); END;

CREATE TRIGGER approved_destinations_no_delete BEFORE DELETE ON approved_destinations
BEGIN SELECT RAISE(ABORT, 'approved_destinations is append-only'); END;
