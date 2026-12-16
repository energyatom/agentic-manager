//! Story 4.17 (AD-15): the earlier tests' own writes through the config
//! writer (rigs standing in for an earlier app write or a hand edit), made
//! as the person confirming exactly what each one widens, so those tests
//! keep testing what they tested. A refusal of the write itself comes back
//! as before.
#![allow(dead_code)]

use am_config::{ConfigCreate, ConfigEdit, ConfigWriter, WriteError};
use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, AuditNote, HistoryEntry};

fn shown(found: Result<Vec<Widening>, WriteError>) -> WideningConsent {
    WideningConsent::listed(&found.unwrap_or_default())
}

pub trait ConfirmAll {
    fn apply_any(&self, a: Actor, e: ConfigEdit) -> Result<HistoryEntry, WriteError>;
    fn apply_with_audit_any(
        &self,
        a: Actor,
        e: ConfigEdit,
        sha: &str,
        audit: Vec<AuditNote>,
    ) -> Result<HistoryEntry, WriteError>;
    fn create_any(&self, a: Actor, c: ConfigCreate) -> Result<HistoryEntry, WriteError>;
    fn undo_any(&self, a: Actor, id: &str) -> Result<HistoryEntry, WriteError>;
    fn restore_any(&self, a: Actor, id: &str) -> Result<HistoryEntry, WriteError>;
}

impl ConfirmAll for ConfigWriter {
    fn apply_any(&self, a: Actor, e: ConfigEdit) -> Result<HistoryEntry, WriteError> {
        let c = shown(self.classify_edit(&e));
        self.apply_confirmed(a, e, &c)
    }

    fn apply_with_audit_any(
        &self,
        a: Actor,
        e: ConfigEdit,
        sha: &str,
        audit: Vec<AuditNote>,
    ) -> Result<HistoryEntry, WriteError> {
        let c = shown(self.classify_edit(&e));
        self.apply_with_audit_confirmed(a, e, sha, audit, &c)
    }

    fn create_any(&self, a: Actor, c: ConfigCreate) -> Result<HistoryEntry, WriteError> {
        let consent = shown(self.classify_create(&c));
        self.create_confirmed(a, c, &consent)
    }

    fn undo_any(&self, a: Actor, id: &str) -> Result<HistoryEntry, WriteError> {
        let c = shown(self.classify_undo(id));
        self.undo_confirmed(a, id, &c)
    }

    fn restore_any(&self, a: Actor, id: &str) -> Result<HistoryEntry, WriteError> {
        let c = shown(self.classify_restore(id));
        self.restore_confirmed(a, id, &c)
    }
}

/// The same, through a project's config session.
pub trait SessionConfirmAll {
    fn apply_any(&self, a: Actor, e: ConfigEdit) -> Result<HistoryEntry, WriteError>;
}

impl SessionConfirmAll for am_config::ConfigSession {
    fn apply_any(&self, a: Actor, e: ConfigEdit) -> Result<HistoryEntry, WriteError> {
        let c = shown(self.classify_edit(&e));
        self.apply_confirmed(a, e, &c)
    }
}
