//! Story 4.17 (AD-15): the writer's classification of its own writes, and
//! the refusal of a widening one without the person's consent. A child of
//! `writer`, so it reads the writer's private state.

use std::collections::BTreeMap;
use std::path::Path;

use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, AuditNote, HistoryEntry};

use super::{ConfigCreate, ConfigEdit, ConfigWriter, WriteError};
use crate::canon::{self, FileKind};
use crate::snapshot::ConfigSnapshot;
use crate::user_accounts::USER_ACCOUNTS_FILE;
use crate::widening::{Patch, accounts_widening, is_widening};
use crate::{LoadError, LoadOptions, load_exact};

/// The audit action of a widening write (AD-15 *Record*).
pub(crate) const WIDENED: &str = "config.widened";

fn gone(e: LoadError) -> WriteError {
    match e {
        LoadError::NotFound(p) | LoadError::NotADirectory(p) => WriteError::BadPath {
            file: p.display().to_string(),
            reason: "the project folder is gone".into(),
        },
    }
}

/// The widenings of taking the project at `root` from the tracked files
/// `now` to `then`, read from exactly those bytes (story 4.11 shares it
/// with the import's diff, which has no store-backed writer). A project
/// with no `company.yaml` before (a Blank project being made, or one whose
/// `company.yaml` was deleted by hand) is compared against an empty grant
/// set (AD-15 *Create*): everything the project grants is new, caps
/// against the loader's defaults.
pub(crate) fn classify_project(
    root: &Path,
    label: &str,
    now: BTreeMap<String, Vec<u8>>,
    then: BTreeMap<String, Vec<u8>>,
    patch: &Patch,
) -> Result<Vec<Widening>, LoadError> {
    let snapshot_of =
        |files: BTreeMap<String, Vec<u8>>| -> Result<Option<ConfigSnapshot>, LoadError> {
            Ok(load_exact(root, files, LoadOptions::default())?.snapshot)
        };
    let blank = !now.contains_key("company.yaml");
    let before = snapshot_of(now)?;
    let after = snapshot_of(then)?;
    let before = match (before, &after) {
        (None, Some(a)) if blank => Some(a.empty_grants()),
        (b, _) => b,
    };
    Ok(is_widening(before.as_ref(), after.as_ref(), label, patch))
}

impl ConfigWriter {
    /// The widenings of a write that takes the tracked files from `now` to
    /// `then`. A project with no `company.yaml` before (a Blank project
    /// being made, or one whose `company.yaml` was deleted by hand) is
    /// compared against an empty grant set (AD-15 *Create*): everything the
    /// project grants is new, caps against the loader's defaults.
    pub(super) fn classify_files(
        &self,
        label: &str,
        now: BTreeMap<String, Vec<u8>>,
        then: BTreeMap<String, Vec<u8>>,
        patch: &Patch,
    ) -> Result<Vec<Widening>, WriteError> {
        if self.user {
            let accounts = |files: &BTreeMap<String, Vec<u8>>| {
                files
                    .get(USER_ACCOUNTS_FILE)
                    .map(|b| {
                        crate::user_accounts::load_bytes(USER_ACCOUNTS_FILE, b)
                            .accounts
                            .accounts()
                            .to_vec()
                    })
                    .unwrap_or_default()
            };
            return Ok(accounts_widening(&accounts(&now), &accounts(&then), label));
        }
        classify_project(&self.root, label, now, then, patch).map_err(gone)
    }

    /// The widenings of writing `after` into `file`.
    pub(super) fn classify_change(
        &self,
        file: &str,
        after: &[u8],
        patch: &Patch,
    ) -> Result<Vec<Widening>, WriteError> {
        let now = self.scan();
        let mut then = now.clone();
        then.insert(file.to_string(), after.to_vec());
        self.classify_files(file, now, then, patch)
    }

    /// Refuses a write that widens without a consent covering exactly what
    /// it widens; otherwise the audit notes its commit records: one
    /// `config.widened` per widening (a project write; this Mac's Accounts
    /// writes are recorded by the CLI's own notes), and the approved grant
    /// set's hash of the very tracked files it classified (story 4.18a,
    /// review round 2, L1: the write's intent carries it, never a later
    /// scan's).
    pub(super) fn guard(
        &self,
        file: &str,
        after: &[u8],
        consent: Option<&WideningConsent>,
        patch: &Patch,
    ) -> Result<(Vec<AuditNote>, Option<String>), WriteError> {
        let now = self.scan();
        let tracked = self.tracked_hash_of(&now);
        let mut then = now.clone();
        then.insert(file.to_string(), after.to_vec());
        let found = self.classify_files(file, now, then, patch)?;
        self.classified();
        Ok((self.consented(found, consent)?, tracked))
    }

    /// [`ConfigWriter::guard`] over widenings already found.
    pub(super) fn consented(
        &self,
        found: Vec<Widening>,
        consent: Option<&WideningConsent>,
    ) -> Result<Vec<AuditNote>, WriteError> {
        if found.is_empty() {
            return Ok(Vec::new());
        }
        if !consent.is_some_and(|c| c.covers(&found)) {
            return Err(WriteError::Widening { widenings: found });
        }
        if self.user {
            return Ok(Vec::new());
        }
        Ok(found.iter().map(note).collect())
    }

    /// What `edit` would widen, writing nothing (AD-15: the list the
    /// person is shown before they confirm).
    pub fn classify_edit(&self, edit: &ConfigEdit) -> Result<Vec<Widening>, WriteError> {
        let (file, _, after) = self.edited(edit.clone(), None)?;
        self.classify_change(&file, &after, &Patch::plain())
    }

    /// What `edits` (each of another file) would widen together.
    pub fn classify_edits(&self, edits: &[ConfigEdit]) -> Result<Vec<Widening>, WriteError> {
        let now = self.scan();
        let mut then = now.clone();
        let mut files = Vec::new();
        for e in edits {
            if files.contains(&e.file) {
                return Err(WriteError::BadEdit(format!(
                    "{} is edited twice in one batch",
                    e.file
                )));
            }
            let (file, _, after) = self.edited(e.clone(), None)?;
            then.insert(file.clone(), after);
            files.push(file);
        }
        self.classify_files(&files.join(", "), now, then, &Patch::plain())
    }

    /// What `create` would widen, writing nothing.
    pub fn classify_create(&self, create: &ConfigCreate) -> Result<Vec<Widening>, WriteError> {
        self.classify_change(&create.file, &create.bytes, &Patch::plain())
    }

    /// What the Undo of entry `id` would widen, writing nothing.
    pub fn classify_undo(&self, id: &str) -> Result<Vec<Widening>, WriteError> {
        let entry = self.entry(id)?;
        self.classify_change(&entry.file, &entry.before, &Patch::plain())
    }

    /// What the Restore of entry `id` would widen, writing nothing.
    pub fn classify_restore(&self, id: &str) -> Result<Vec<Widening>, WriteError> {
        let entry = self.entry(id)?;
        self.classify_change(&entry.file, &entry.after, &Patch::plain())
    }

    /// [`ConfigWriter::restore`] of an entry whose Restore widens,
    /// confirmed.
    pub fn restore_confirmed(
        &self,
        actor: Actor,
        id: &str,
        consent: &WideningConsent,
    ) -> Result<HistoryEntry, WriteError> {
        self.restore_with(actor, id, Some(consent))
    }

    /// [`ConfigWriter::apply`] of a widening edit the person confirmed.
    pub fn apply_confirmed(
        &self,
        actor: Actor,
        edit: ConfigEdit,
        consent: &WideningConsent,
    ) -> Result<HistoryEntry, WriteError> {
        self.apply_checked(actor, edit, None, Vec::new(), Some(consent))
    }

    /// [`ConfigWriter::apply_with_audit`] of a widening edit the person
    /// confirmed (the CLI Account commands, by the typed id).
    pub fn apply_with_audit_confirmed(
        &self,
        actor: Actor,
        edit: ConfigEdit,
        before_sha256: &str,
        audit: Vec<AuditNote>,
        consent: &WideningConsent,
    ) -> Result<HistoryEntry, WriteError> {
        self.apply_checked(actor, edit, Some(before_sha256), audit, Some(consent))
    }

    /// [`ConfigWriter::create`] of a widening file the person confirmed.
    pub fn create_confirmed(
        &self,
        actor: Actor,
        create: ConfigCreate,
        consent: &WideningConsent,
    ) -> Result<HistoryEntry, WriteError> {
        self.create_with(actor, create, Some(consent), &Patch::plain())
    }

    /// [`ConfigWriter::undo`] of an entry whose Undo widens, confirmed.
    pub fn undo_confirmed(
        &self,
        actor: Actor,
        id: &str,
        consent: &WideningConsent,
    ) -> Result<HistoryEntry, WriteError> {
        self.undo_with(actor, id, Some(consent))
    }

    /// Creates `seats/<seat>.md` from the role template `role` shipped in
    /// this binary, on `team`. The template's own capabilities and their
    /// tools are not widening (AD-15: "a seat created from a role template
    /// shipped in the binary"); anything else it widens still needs the
    /// person's confirmation.
    pub fn create_from_role_template(
        &self,
        actor: Actor,
        role: &str,
        seat: &str,
        team: &str,
    ) -> Result<HistoryEntry, WriteError> {
        let text = crate::role_templates::seat_text(role).ok_or_else(|| {
            WriteError::BadEdit(format!("there is no role template '{role}' in this app"))
        })?;
        let mut doc = canon::parse(FileKind::Seat, text)
            .map_err(|e| WriteError::BadEdit(format!("the role template '{role}': {e}")))?;
        canon::apply(
            &mut doc.tree,
            &["team".to_string()],
            Some(&serde_json::Value::String(team.to_string())),
        )
        .map_err(WriteError::BadEdit)?;
        let bytes = canon::emit(&doc).map_err(WriteError::BadEdit)?.into_bytes();
        let patch = Patch {
            shipped_seat: Some(seat.to_string()),
            ..Patch::default()
        };
        self.create_with(
            actor,
            ConfigCreate {
                file: format!("seats/{seat}.md"),
                bytes,
                audit: Vec::new(),
            },
            None,
            &patch,
        )
    }
}

/// The `config.widened` audit note of `w`.
pub(crate) fn note(w: &Widening) -> AuditNote {
    AuditNote {
        action: WIDENED.to_string(),
        target: w.subject.clone(),
        args: BTreeMap::from([
            ("kind".to_string(), w.kind.as_str().to_string()),
            ("file".to_string(), w.file.clone()),
            ("value".to_string(), w.value.clone()),
        ]),
    }
}
