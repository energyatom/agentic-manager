-- 0040: call and step caps have safe defaults that are on (epic 4 story 31;
-- AD-9, RULE-11; DR-324).
--
-- The call and step caps of a run are counts, not money. A breach record
-- now says how its numbers read: `money` (micro-units of its currency, as
-- every breach before this migration) or `count` (the count so far in
-- `spend_micro`, 1 in `reservation_micro`, the cap in `cap_micro`).
-- Additive: one column with a default; no row is copied or rewritten, and
-- the table's index and its no-update and no-delete triggers stay.
ALTER TABLE budget_breaches ADD COLUMN unit TEXT NOT NULL DEFAULT 'money'
    CHECK (unit IN ('money', 'count'));
