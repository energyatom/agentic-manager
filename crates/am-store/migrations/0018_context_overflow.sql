-- 0018: context overflow pauses with a Question (epic 3 story 10; AD-7,
-- AD-8, AD-10, AD-27, AD-28, AD-31; plan decision 1, D7).
--
-- Additive and forward-only: one new table, five new columns and their
-- triggers. Nothing is rewritten, moved or dropped; AD-7's pre-migration
-- copy is taken first. Rows from before this version keep NULL in every
-- new column.

-- One record per overflow pause: which turn and link of the attempt did
-- not fit, the counts, the window it was checked against and its source,
-- and the Question it raised. Append-only but for one fill of `choice` and
-- `applied_at` by the engine's apply (its "done" mark).
CREATE TABLE context_overflows (
    id TEXT PRIMARY KEY,
    step_run_id TEXT NOT NULL UNIQUE REFERENCES step_runs(id),
    turn INTEGER NOT NULL CHECK (turn >= 1),
    link_index INTEGER NOT NULL CHECK (link_index >= 0),
    account TEXT NOT NULL,
    model TEXT NOT NULL,
    prompt_tokens INTEGER NOT NULL CHECK (prompt_tokens >= 0),
    output_tokens INTEGER NOT NULL CHECK (output_tokens >= 0),
    window INTEGER NOT NULL CHECK (window BETWEEN 1 AND 16777216),
    window_source TEXT NOT NULL
        CHECK (window_source IN ('loaded', 'loaded_on_demand', 'provider', 'capabilities', 'default')),
    -- The read's D13 warning (the engine's words, never a response body),
    -- kept here as a call row keeps it, since an overflow makes no call.
    warning TEXT,
    -- How many calls the attempt had made when it paused: a call past this
    -- count was made after the overflow (review round 1, C1).
    calls_before INTEGER NOT NULL DEFAULT 0 CHECK (calls_before >= 0),
    item_id TEXT NOT NULL UNIQUE REFERENCES inbox_items(id),
    choice TEXT CHECK (choice IS NULL OR choice IN ('split_input', 'use_fallback')),
    applied_at TEXT,
    created_at TEXT NOT NULL,
    CHECK ((choice IS NULL) = (applied_at IS NULL))
);

CREATE TRIGGER context_overflows_no_delete BEFORE DELETE ON context_overflows
BEGIN SELECT RAISE(ABORT, 'context_overflows is append-only'); END;

CREATE TRIGGER context_overflows_never_replaced BEFORE INSERT ON context_overflows
WHEN EXISTS (
    SELECT 1 FROM context_overflows
    WHERE id = NEW.id OR step_run_id = NEW.step_run_id OR item_id = NEW.item_id
)
BEGIN SELECT RAISE(ABORT, 'context_overflows is append-only: a record is never replaced'); END;

-- A record is made unapplied.
CREATE TRIGGER context_overflows_made_unapplied BEFORE INSERT ON context_overflows
WHEN NEW.choice IS NOT NULL OR NEW.applied_at IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an overflow record is made unapplied'); END;

-- Only `choice` and `applied_at` change, once, from NULL, and only to the
-- choice its Question was answered with.
CREATE TRIGGER context_overflows_fixed BEFORE UPDATE ON context_overflows
WHEN NEW.id IS NOT OLD.id
  OR NEW.step_run_id IS NOT OLD.step_run_id
  OR NEW.turn IS NOT OLD.turn
  OR NEW.link_index IS NOT OLD.link_index
  OR NEW.account IS NOT OLD.account
  OR NEW.model IS NOT OLD.model
  OR NEW.prompt_tokens IS NOT OLD.prompt_tokens
  OR NEW.output_tokens IS NOT OLD.output_tokens
  OR NEW.window IS NOT OLD.window
  OR NEW.window_source IS NOT OLD.window_source
  OR NEW.warning IS NOT OLD.warning
  OR NEW.calls_before IS NOT OLD.calls_before
  OR NEW.item_id IS NOT OLD.item_id
  OR NEW.created_at IS NOT OLD.created_at
  OR OLD.applied_at IS NOT NULL
  OR OLD.choice IS NOT NULL
  OR NEW.applied_at IS NULL
  OR NEW.choice IS NULL
  OR NOT EXISTS (
      SELECT 1 FROM inbox_items
      WHERE id = OLD.item_id AND status = 'resolved' AND choice = NEW.choice
  )
BEGIN SELECT RAISE(ABORT, 'an overflow record changes once: its choice and applied_at, from the answer'); END;

-- A Question's offered choices (a JSON array of fixed ids) and the one a
-- person chose.
ALTER TABLE inbox_items ADD COLUMN choices TEXT;
ALTER TABLE inbox_items ADD COLUMN choice TEXT;

-- Offered choices are set when the item is made, on a Question only, as a
-- non-empty JSON array of known ids with no repeat; an item is made with
-- no choice.
CREATE TRIGGER inbox_items_choices_made BEFORE INSERT ON inbox_items
WHEN NEW.choice IS NOT NULL
  OR (NEW.choices IS NOT NULL AND (
        NEW.kind <> 'question'
     OR NOT json_valid(NEW.choices)
     OR json_type(NEW.choices) <> 'array'
     OR json_array_length(NEW.choices) = 0
     OR EXISTS (
          SELECT 1 FROM json_each(NEW.choices)
          WHERE value NOT IN ('split_input', 'use_fallback') OR type <> 'text'
        )
     OR (SELECT COUNT(*) FROM json_each(NEW.choices))
          <> (SELECT COUNT(DISTINCT value) FROM json_each(NEW.choices))
  ))
BEGIN SELECT RAISE(ABORT, 'a Question offers its choices when it is made, each a known id once, and is made with none chosen'); END;

CREATE TRIGGER inbox_items_choices_fixed BEFORE UPDATE OF choices ON inbox_items
WHEN NEW.choices IS NOT OLD.choices
BEGIN SELECT RAISE(ABORT, 'a Question''s offered choices never change'); END;

-- A choice is set once, with the resolve, and only to one the item offers.
CREATE TRIGGER inbox_items_choice_once BEFORE UPDATE OF choice ON inbox_items
WHEN NEW.choice IS NOT OLD.choice AND (
       OLD.choice IS NOT NULL
    OR NEW.choice IS NULL
    OR OLD.choices IS NULL
    OR NEW.status <> 'resolved'
    OR NOT EXISTS (SELECT 1 FROM json_each(OLD.choices) WHERE value = NEW.choice)
)
BEGIN SELECT RAISE(ABORT, 'a Question''s choice is one it offers, set once when a person answers it'); END;

-- The window a call was checked against, its source and the read's warning
-- (the engine's words, never a response body); NULL for an unchecked link.
-- Set only by the reservation.
ALTER TABLE model_calls ADD COLUMN context_window INTEGER
    CHECK (context_window IS NULL OR context_window BETWEEN 1 AND 16777216);
ALTER TABLE model_calls ADD COLUMN context_source TEXT
    CHECK (context_source IS NULL
        OR context_source IN ('loaded', 'loaded_on_demand', 'provider', 'capabilities', 'default'));
ALTER TABLE model_calls ADD COLUMN context_warning TEXT;

CREATE TRIGGER model_calls_window_fixed BEFORE UPDATE ON model_calls
WHEN NEW.context_window IS NOT OLD.context_window
  OR NEW.context_source IS NOT OLD.context_source
  OR NEW.context_warning IS NOT OLD.context_warning
BEGIN SELECT RAISE(ABORT, 'a call''s window, its source and its warning are set at its reservation and never change'); END;
