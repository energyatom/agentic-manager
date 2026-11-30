-- user 0003 (story 2.6, DR-086; owner Q5(a), 2026-11-30): two indexes on the
-- audit log, so an Account's confirmation records are read by one indexed
-- statement (`am_store::user::CONFIG_NOTES_SQL`) instead of a scan of every
-- row. Additive: no row is touched and the hash chain is unchanged. AD-7's
-- pre-migration copy is taken first; there is no way back to version 2 but
-- that copy.
CREATE INDEX audit_log_by_target_action ON audit_log (target, action, seq);
CREATE INDEX audit_log_by_action ON audit_log (action, seq);
