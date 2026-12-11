-- 0030: provider words are untrusted at rest (epic 4 story 28; DR-299,
-- owner 2026-12-11; AD-7, AD-10).
--
-- Additive and forward-only. A try's left words (`model_calls.left_words`)
-- and a Failure item's words (`inbox_items.body`) may hold a provider's own
-- words (Ollama's stream error); the engine cannot tell which do, so every
-- one is marked untrusted and handed out as `UntrustedData`. Taint only
-- rises (AD-10): a call's mark is always 1, and an item's mark is never
-- lowered. No row is rewritten: rows made before this migration are marked
-- by the column defaults. AD-7's pre-migration copy is the backup.
ALTER TABLE model_calls ADD COLUMN left_words_untrusted INTEGER NOT NULL DEFAULT 1 CHECK (left_words_untrusted = 1);
ALTER TABLE inbox_items ADD COLUMN body_untrusted INTEGER NOT NULL DEFAULT 1 CHECK (body_untrusted IN (0, 1));

CREATE TRIGGER inbox_items_body_untrusted_only_rises BEFORE UPDATE OF body_untrusted ON inbox_items
WHEN NEW.body_untrusted < OLD.body_untrusted
BEGIN SELECT RAISE(ABORT, 'inbox_items.body_untrusted only rises'); END;
