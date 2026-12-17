-- 0050: the import Proposal (epic 4 story 11, part b, '4.11b'; AD-15,
-- AD-16, AD-38). Additive only.
--
-- A person's `agentic import` records the exact bytes of every file the
-- import plan reads, each with its sha256, and the set's hash (the formula
-- of 0049: sha256 over the files sorted by path, each as path, NUL, its
-- length as 8 bytes big-endian, its bytes). The reader checks both again
-- and refuses a record that does not match. Its own record, beside
-- `proposals` (which keeps its run-less refusal). Applied at most once, by
-- a person, through the UI-class route; nothing here is ever changed or
-- deleted.

CREATE TABLE import_proposals (
    id TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    actor TEXT NOT NULL CHECK (json_valid(actor)),
    source TEXT NOT NULL,
    files_hash TEXT NOT NULL CHECK (length(files_hash) = 64)
);

CREATE TABLE import_proposal_files (
    proposal_id TEXT NOT NULL REFERENCES import_proposals(id),
    path TEXT NOT NULL CHECK (length(path) > 0),
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    bytes BLOB NOT NULL,
    PRIMARY KEY (proposal_id, path)
);

CREATE TABLE import_applications (
    proposal_id TEXT PRIMARY KEY REFERENCES import_proposals(id),
    applied_at TEXT NOT NULL,
    actor TEXT NOT NULL CHECK (json_valid(actor)),
    history_ids TEXT NOT NULL CHECK (json_valid(history_ids)),
    seed_files TEXT NOT NULL CHECK (json_valid(seed_files))
);

CREATE TRIGGER import_proposals_no_update BEFORE UPDATE ON import_proposals
BEGIN SELECT RAISE(ABORT, 'import_proposals is append-only'); END;

CREATE TRIGGER import_proposals_no_delete BEFORE DELETE ON import_proposals
BEGIN SELECT RAISE(ABORT, 'import_proposals is append-only'); END;

CREATE TRIGGER import_proposal_files_no_update BEFORE UPDATE ON import_proposal_files
BEGIN SELECT RAISE(ABORT, 'import_proposal_files is append-only'); END;

CREATE TRIGGER import_proposal_files_no_delete BEFORE DELETE ON import_proposal_files
BEGIN SELECT RAISE(ABORT, 'import_proposal_files is append-only'); END;

CREATE TRIGGER import_applications_no_update BEFORE UPDATE ON import_applications
BEGIN SELECT RAISE(ABORT, 'import_applications is append-only'); END;

CREATE TRIGGER import_applications_no_delete BEFORE DELETE ON import_applications
BEGIN SELECT RAISE(ABORT, 'import_applications is append-only'); END;
