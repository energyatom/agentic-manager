-- Story 4.5: the run a catch-up fire started or queued, so that pausing its
-- schedule can cancel the ones still queued (a paused trigger never catches
-- up). NULL for every other fire.
ALTER TABLE fires ADD COLUMN run_id TEXT;
