-- 0048: a Proposal's application (epic 4 story 34, '4.33b'; AD-7, AD-10,
-- AD-15, AD-16, AD-28; owner, 2026-12-15). Additive only.
--
-- A person applies a Proposal through the config writer's own apply order:
-- the intent names the Proposal it applies (`config_intents.proposal_id`,
-- one pending intent per Proposal), and the commit that turns that intent
-- into its History entry records the application in the same transaction.
-- An application names exactly the History entry its own intent made: the
-- triggers refuse any row whose entry is not an `edit` of a file the
-- Proposal names, made by a person at or after the Proposal was created;
-- the Proposal is `ordinary` and the application's person is the entry's.
-- An application is never changed or deleted. An Undo is a later
-- `undo` History entry naming the applied one; it is read from History,
-- never stored twice.

ALTER TABLE config_intents ADD COLUMN proposal_id TEXT REFERENCES proposals(id);

CREATE UNIQUE INDEX config_intents_one_per_proposal
    ON config_intents (proposal_id) WHERE proposal_id IS NOT NULL;

CREATE TABLE proposal_applications (
    proposal_id TEXT PRIMARY KEY REFERENCES proposals(id),
    item_id TEXT NOT NULL REFERENCES inbox_items(id),
    history_id TEXT NOT NULL UNIQUE REFERENCES config_history(id),
    applied_by TEXT NOT NULL,
    applied_at TEXT NOT NULL
);

CREATE TRIGGER proposal_applications_bound BEFORE INSERT ON proposal_applications
WHEN NOT EXISTS (
    SELECT 1
    FROM config_history h, proposals p
    WHERE h.id = NEW.history_id
      AND p.id = NEW.proposal_id
      AND p.item_id = NEW.item_id
      AND p.class = 'ordinary'
      AND h.kind = 'edit'
      AND h.ref_entry IS NULL
      AND json_valid(h.actor)
      AND json_extract(h.actor, '$.kind') = 'human'
      AND json_valid(NEW.applied_by)
      AND json_extract(NEW.applied_by, '$.kind') = 'human'
      AND json_extract(NEW.applied_by, '$.person') IS json_extract(h.actor, '$.person')
      AND json_extract(NEW.applied_by, '$.hat') IS json_extract(h.actor, '$.hat')
      AND h.at >= p.created_at
      AND EXISTS (
          SELECT 1 FROM json_each(p.patches_json) f
          WHERE json_extract(f.value, '$.file') = h.file
      )
)
BEGIN
    SELECT RAISE(ABORT, 'a Proposal application names only its own change: a person''s edit of a file it names, made after it');
END;

CREATE TRIGGER proposal_applications_no_update BEFORE UPDATE ON proposal_applications
BEGIN SELECT RAISE(ABORT, 'proposal_applications is append-only'); END;

CREATE TRIGGER proposal_applications_no_delete BEFORE DELETE ON proposal_applications
BEGIN SELECT RAISE(ABORT, 'proposal_applications is append-only'); END;
