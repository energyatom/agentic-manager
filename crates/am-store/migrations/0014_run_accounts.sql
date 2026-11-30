-- 0014: a run's Accounts pin and destinations (story 2.6, DR-092; AD-15
-- *Key use*, AD-16). A run pins the sha256 of this Mac's user Accounts file
-- it was planned from beside its `config_hash`, and journals each Account it
-- may call: the provider, the endpoint (scheme, host, port) and whether a
-- key is stored for it (`none` or `stored`; never a key). Written by the
-- command that creates the run, in its transaction. Append-only. Rows from
-- before this version keep NULL and have no destinations.
ALTER TABLE runs ADD COLUMN accounts_sha256 TEXT;
CREATE TABLE run_accounts (
    run_id TEXT NOT NULL REFERENCES runs(id),
    account_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    scheme TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL,
    key_state TEXT NOT NULL CHECK (key_state IN ('none', 'stored')),
    PRIMARY KEY (run_id, account_id)
);
CREATE TRIGGER run_accounts_no_update BEFORE UPDATE ON run_accounts
BEGIN SELECT RAISE(ABORT, 'run_accounts is append-only'); END;
CREATE TRIGGER run_accounts_no_delete BEFORE DELETE ON run_accounts
BEGIN SELECT RAISE(ABORT, 'run_accounts is append-only'); END;
