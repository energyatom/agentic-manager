//! Story 5.10 (DR-545; owner, 2026-12-30; AD-15, AD-16): the seat files
//! that come and go with the org chart. A new seat is written from a role
//! template shipped in this binary. A seat's file is deleted by its removal
//! and by the Undo of its create, and by nothing else: only for a person,
//! only `seats/<id>.md`, only while it holds the bytes the person saw, with
//! those bytes in its History entry. The Undo of a removal puts exactly
//! them back, and needs the consent to whatever they give the seat again.
//! A child of `writer`, so it reads the writer's private state.

use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, HistoryEntry, HistoryKind};
use serde_json::{Value, json};

use super::{Change, ConfigCreate, ConfigWriter, WriteError, added_errors, secret_lines_of};
use crate::canon::{self, FileKind};
use crate::entities::ModelRef;
use crate::linediff;
use crate::widening::Patch;

/// The model a new seat's file names.
#[derive(Debug, Clone, PartialEq)]
pub enum NewSeatModel {
    /// None: the company's default model runs it.
    CompanyDefault,
    /// The role template's own.
    Template,
    /// This one, with no fallback.
    Pick(ModelRef),
}

/// A seat to create from the role template `role` (its folder name).
#[derive(Debug, Clone, PartialEq)]
pub struct NewSeat {
    pub role: String,
    /// The file is `seats/<id>.md`.
    pub id: String,
    pub name: String,
    pub team: String,
    pub reports_to: Option<String>,
    pub model: NewSeatModel,
}

impl ConfigWriter {
    /// Creates `seats/<id>.md` from a shipped role template. The template's
    /// own capabilities and their tools are not widening (AD-15: "a seat
    /// created from a role template shipped in the binary"); anything else
    /// it widens (a picked cloud Account) needs `consent`.
    pub fn create_seat(
        &self,
        actor: Actor,
        seat: &NewSeat,
        consent: Option<&WideningConsent>,
    ) -> Result<HistoryEntry, WriteError> {
        let (create, patch) = self.new_seat(seat)?;
        self.create_with(actor, create, consent, &patch)
    }

    /// The diff of [`ConfigWriter::create_seat`] and what it would widen,
    /// after its every check, writing nothing.
    pub fn check_new_seat(&self, seat: &NewSeat) -> Result<(String, Vec<Widening>), WriteError> {
        let (create, patch) = self.new_seat(seat)?;
        self.checked(create, &patch)
    }

    /// The create of `seats/<id>.md` with the bytes of the seat file `file`,
    /// under another name. Every create's checks apply to it, and nothing a
    /// copy widens is excused.
    pub fn copy_of_seat(
        &self,
        file: &str,
        id: &str,
        name: &str,
    ) -> Result<ConfigCreate, WriteError> {
        if self.user || self.resolve(file)? != FileKind::Seat {
            return Err(WriteError::BadPath {
                file: file.to_string(),
                reason: "not a seat's file".into(),
            });
        }
        let text = String::from_utf8(self.read(file)?)
            .map_err(|_| WriteError::BadEdit(format!("{file} is not UTF-8 text")))?;
        let mut doc = canon::parse(FileKind::Seat, &text)
            .map_err(|e| WriteError::BadEdit(format!("{file}: {e}")))?;
        canon::apply(&mut doc.tree, &["name".to_string()], Some(&json!(name)))
            .map_err(WriteError::BadEdit)?;
        Ok(ConfigCreate {
            file: format!("seats/{id}.md"),
            bytes: canon::emit(&doc).map_err(WriteError::BadEdit)?.into_bytes(),
            audit: Vec::new(),
        })
    }

    /// The diff of a plain create (a copy of a seat) and what it widens.
    pub fn check_create(
        &self,
        create: &ConfigCreate,
    ) -> Result<(String, Vec<Widening>), WriteError> {
        self.checked(create.clone(), &self.plain())
    }

    fn checked(
        &self,
        create: ConfigCreate,
        patch: &Patch,
    ) -> Result<(String, Vec<Widening>), WriteError> {
        let _one = self.serial()?;
        let file = create.file.clone();
        let (change, found, _) = self.checked_create(create, patch)?;
        Ok((linediff::unified(&file, b"", &change.after), found))
    }

    fn new_seat(&self, seat: &NewSeat) -> Result<(ConfigCreate, Patch), WriteError> {
        let role = &seat.role;
        let text = crate::role_templates::seat_text(role).ok_or_else(|| {
            WriteError::BadEdit(format!("there is no role template '{role}' in this app"))
        })?;
        let mut doc = canon::parse(FileKind::Seat, text)
            .map_err(|e| WriteError::BadEdit(format!("the role template '{role}': {e}")))?;
        let mut keys: Vec<(&str, Option<Value>)> = vec![
            ("name", Some(json!(seat.name))),
            ("team", Some(json!(seat.team))),
            ("reports_to", seat.reports_to.as_ref().map(|to| json!(to))),
        ];
        match &seat.model {
            NewSeatModel::Template => {}
            NewSeatModel::CompanyDefault => keys.extend([("model", None), ("fallback", None)]),
            NewSeatModel::Pick(m) => keys.extend([
                (
                    "model",
                    Some(json!({"account": m.account, "model": m.model})),
                ),
                ("fallback", None),
            ]),
        }
        for (key, value) in keys {
            if value.is_none() && !canon::has_top_key(&doc.tree, key) {
                continue;
            }
            canon::apply(&mut doc.tree, &[key.to_string()], value.as_ref())
                .map_err(WriteError::BadEdit)?;
        }
        let create = ConfigCreate {
            file: format!("seats/{}.md", seat.id),
            bytes: canon::emit(&doc).map_err(WriteError::BadEdit)?.into_bytes(),
            audit: Vec::new(),
        };
        let patch = Patch {
            shipped_seat: Some(seat.id.clone()),
            ..self.plain()
        };
        Ok((create, patch))
    }

    /// Deletes the seat file `file` for a person, as a `removal` entry that
    /// keeps its bytes. Refused, with nothing deleted, when the file does
    /// not hold the bytes whose sha256 is `before_sha256`, when it holds a
    /// secret-looking value, and while anything in the project still names
    /// the seat (the findings say where).
    pub fn remove_seat(
        &self,
        actor: Actor,
        file: &str,
        before_sha256: &str,
        consent: Option<&WideningConsent>,
    ) -> Result<HistoryEntry, WriteError> {
        let change = || self.removal(file, before_sha256);
        let _one = self.serial()?;
        self.seat_step(actor, file, change, consent)
    }

    /// The diff of [`ConfigWriter::remove_seat`] and what it would widen,
    /// after its every check but the actor's, writing nothing.
    pub fn check_removal(
        &self,
        file: &str,
        before_sha256: &str,
    ) -> Result<(String, Vec<Widening>), WriteError> {
        let _one = self.serial()?;
        let change = self.removal(file, before_sha256)?;
        let (found, _) = self.check_seat_step(file, &change)?;
        Ok((linediff::unified(file, &change.before, b""), found))
    }

    /// Entry `id`, the diff its Undo would write and what that would widen,
    /// after the Undo's every check, writing nothing.
    pub fn check_undo(
        &self,
        id: &str,
    ) -> Result<(HistoryEntry, String, Vec<Widening>), WriteError> {
        let _one = self.serial()?;
        let entry = self.entry(id)?;
        let file = entry.file.clone();
        let change = self.undo_change(entry.clone())?;
        let found = if self.is_seat_step(&entry) {
            self.check_seat_step(&file, &change)?.0
        } else {
            self.step_checks(&file, &change.before, &change.after)?;
            self.classify_change(&file, &change.after, &self.plain())?
        };
        let diff = linediff::unified(&file, &change.before, &change.after);
        Ok((entry, diff, found))
    }

    /// Whether the Undo of `entry` deletes a seat's file or puts it back.
    pub(super) fn is_seat_step(&self, entry: &HistoryEntry) -> bool {
        !self.user
            && canon::kind_of(&entry.file) == Some(FileKind::Seat)
            && match entry.kind {
                HistoryKind::Create | HistoryKind::Removal => true,
                HistoryKind::Undo => entry.before.is_empty() || entry.after.is_empty(),
                _ => false,
            }
    }

    fn removal(&self, file: &str, before_sha256: &str) -> Result<Change, WriteError> {
        if self.user || self.resolve(file)? != FileKind::Seat {
            return Err(WriteError::BadPath {
                file: file.to_string(),
                reason: "not a seat's file; the app removes nothing else".into(),
            });
        }
        let before = self.read(file)?;
        if super::sha256_hex(&before) != before_sha256 {
            return Err(WriteError::ChangedOnDisk {
                files: vec![file.to_string()],
            });
        }
        Ok(Change {
            kind: HistoryKind::Removal,
            ref_entry: None,
            before,
            after: Vec::new(),
            audit: Vec::new(),
        })
    }

    /// Deletes a seat's file or puts it back, as `change` says, for a
    /// person only. The caller holds the writer's lock.
    pub(super) fn seat_step(
        &self,
        actor: Actor,
        file: &str,
        change: impl FnOnce() -> Result<Change, WriteError>,
        consent: Option<&WideningConsent>,
    ) -> Result<HistoryEntry, WriteError> {
        if !matches!(actor, Actor::Human { .. }) {
            return Err(WriteError::AgentWrite {
                actor: actor.describe(),
            });
        }
        for p in self.history.pending_intents()? {
            if p.intent.file == file {
                self.settle(p)?;
            }
        }
        let mut change = change()?;
        let (found, tracked) = self.check_seat_step(file, &change)?;
        self.classified();
        change.audit.extend(self.consented(found, consent)?);
        if change.after.is_empty() {
            self.remove_step(actor, file, change, tracked)
        } else {
            self.place_step(actor, file, change, tracked)
        }
    }

    /// What `change` widens and the hash of the tracked files it was judged
    /// against; refused when either side holds a secret-looking value or
    /// the project gets an error it does not have now.
    fn check_seat_step(
        &self,
        file: &str,
        change: &Change,
    ) -> Result<(Vec<Widening>, Option<String>), WriteError> {
        for bytes in [&change.before, &change.after] {
            let lines = secret_lines_of(Some(FileKind::Seat), file, bytes);
            if !lines.is_empty() {
                return Err(WriteError::Secret {
                    file: file.to_string(),
                    lines,
                });
            }
        }
        let now = self.scan();
        let mut then = now.clone();
        if change.after.is_empty() {
            then.remove(file);
        } else {
            then.insert(file.to_string(), change.after.clone());
        }
        let findings = added_errors(
            self.errors_exact(now.clone())?,
            self.errors_exact(then.clone())?,
        );
        if !findings.is_empty() {
            return Err(WriteError::Invalid {
                file: file.to_string(),
                findings,
            });
        }
        let tracked = self.tracked_hash_of(&now);
        let found = self.classify_files(file, now, then, &self.plain())?;
        Ok((found, tracked))
    }
}
