//! Story 5.10 (R3, R23; AD-15, AD-16, AD-46; DR-545): the org chart's desk,
//! the `am_server::OrgDesk` behind adding, moving and removing seats and
//! teams.
//!
//! - Each change is one edit of one file through the sheet's own editor
//!   ([`crate::config_edit`]), so it has the same Undo, and the config
//!   writer decides what widens and whether the project stays valid.
//! - The person confirms a move to another team and a copy always (owner,
//!   2026-12-30, Q3), and anything else the writer says widens (a picked
//!   cloud Account). A shipped role on the default model asks nothing.
//! - A seat's file is deleted only by the person, only while it holds the
//!   bytes they saw (Q1), and only when nothing uses the seat; what does is
//!   named.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use am_api::{OrgChangeDto, OrgChangedDto, RoleDto, RolesDto, SeatRemovalDto};
use am_config::{
    ConfigCreate, ConfigEdit, ConfigSnapshot, EditOp, ModelRef, NewSeat, NewSeatModel, Seat,
    WriteError, role_templates, sha256_hex,
};
use am_domain::redaction::shown_model;
use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, HistoryEntry};
use am_server::{EditRefusal, EditRefusalKind, OrgDesk, OrgPlan};

use crate::config_edit::{COMPANY, Editor, invalid, plain_id, refusal_of, refuse};
use crate::routing::HUMAN_ROLE;
use crate::touch::capability_name;

/// The role whose seat heads its team.
const HEAD_ROLE: &str = "Head";

/// What the desk works with: the open project.
pub struct OrgDeskParts {
    pub root: PathBuf,
    /// The sheet's editor, so a change shares its Undo.
    pub editor: Arc<Editor>,
}

/// The desk over `parts`.
pub fn desk(parts: OrgDeskParts) -> Arc<dyn OrgDesk> {
    Arc::new(Desk(parts))
}

struct Desk(OrgDeskParts);

/// The one write a change makes.
enum Write {
    Create(NewSeat),
    Copy(ConfigCreate),
    Edit(ConfigEdit, String),
    Remove(String, String),
}

/// A change, checked as far as the desk can: its write and its words.
struct Draft {
    write: Write,
    /// The chart node it makes.
    node: Option<String>,
    /// What the toast and Undo call it.
    label: String,
    words: String,
    /// What the person confirms even when nothing widens.
    ask: Option<String>,
}

fn no_seat(id: &str) -> EditRefusal {
    refuse(
        EditRefusalKind::NotFound,
        format!("There is no seat {id} in this project. Nothing was written."),
    )
}

fn no_team(id: &str) -> EditRefusal {
    refuse(
        EditRefusalKind::NotFound,
        format!("There is no team {id} in this project. Nothing was written."),
    )
}

/// A name as it is written: trimmed, one line, not empty.
fn named(name: &str) -> Result<String, EditRefusal> {
    match name.trim() {
        "" => Err(invalid("The name is empty.")),
        n if n.chars().any(char::is_control) => Err(invalid("The name takes one line.")),
        n => Ok(n.to_string()),
    }
}

/// An id made of `name`'s letters and digits (`or` when it has none) that
/// `taken` does not hold: `scout`, `scout-2`, …
fn free_id(name: &str, or: &str, taken: impl Fn(&str) -> bool) -> String {
    let words: Vec<String> = name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let base = if words.is_empty() {
        or.to_string()
    } else {
        // A file's name has a longest length; the seat's keeps all of it.
        let cut: String = words.join("-").chars().take(60).collect();
        cut.trim_end_matches('-').to_string()
    };
    let mut id = base.clone();
    let mut n = 2;
    while taken(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn set(key: &str, value: Option<&str>) -> EditOp {
    let path = vec![key.to_string()];
    match value {
        Some(value) => EditOp::Set {
            path,
            value: value.into(),
        },
        None => EditOp::Remove { path },
    }
}

/// Whom `seat` reports to on the chart: the seat its file names, else its
/// team's Head.
fn manager_of(snapshot: &ConfigSnapshot, seat: &Seat) -> Option<String> {
    seat.reports_to.clone().or_else(|| {
        snapshot
            .seats()
            .values()
            .find(|s| s.team == seat.team && s.role == HEAD_ROLE && s.id != seat.id)
            .filter(|_| seat.role != HEAD_ROLE)
            .map(|s| s.id.clone())
    })
}

/// Everything in the project that names `id`, in words.
fn uses_of(snapshot: &ConfigSnapshot, id: &str) -> Vec<String> {
    let mut uses = Vec::new();
    for workflow in snapshot.workflows().values() {
        for step in &workflow.steps {
            let at = format!("{}, step {}", workflow.name, step.id);
            if step.seat.as_deref() == Some(id) || step.seats.iter().any(|s| s == id) {
                uses.push(at.clone());
            }
            let review = step.handoff.as_ref().and_then(|h| h.review.as_ref());
            if review.is_some_and(|r| r.seat == id) {
                uses.push(format!("{at} (its review)"));
            }
        }
    }
    for source in snapshot.sources().values() {
        if source.owner_seat == id {
            let name = source.name.as_ref().unwrap_or(&source.id);
            uses.push(format!("Source {name}"));
        }
    }
    let company = snapshot.company();
    for hat in &company.hats {
        if hat.seat.as_deref() == Some(id) {
            uses.push(format!("Hat {}", hat.name));
        }
    }
    for note in &company.guidance {
        if note.seat.as_deref() == Some(id) {
            uses.push(crate::org::note_label(&note.id));
        }
    }
    for seat in snapshot.seats().values() {
        if seat.reports_to.as_deref() == Some(id) {
            uses.push(format!("{} reports to it", seat.name));
        }
    }
    uses
}

impl Desk {
    fn snapshot(&self) -> Result<ConfigSnapshot, EditRefusal> {
        am_config::load(&self.0.root)
            .ok()
            .and_then(|loaded| loaded.snapshot)
            .ok_or_else(|| self.0.editor.does_not_load())
    }

    fn bytes(&self, file: &str) -> Vec<u8> {
        std::fs::read(self.0.root.join(file)).unwrap_or_default()
    }

    fn entries(&self) -> Result<Vec<HistoryEntry>, EditRefusal> {
        self.0.editor.entries().map_err(|why| {
            refuse(
                EditRefusalKind::Failed,
                format!("History cannot be read: {why}. Nothing was written."),
            )
        })
    }

    /// Every id `company.yaml` ever gave anything, as History has it. A
    /// removed team's stays its own: the documents it owned are kept under
    /// it, and a new team of that id would take them over unasked.
    fn team_ids_before(&self) -> Result<BTreeSet<String>, EditRefusal> {
        let mut ids = BTreeSet::new();
        for entry in self.entries()?.iter().filter(|e| e.file == COMPANY) {
            for bytes in [&entry.before, &entry.after] {
                // Each `id:`, also of a `{ id: x, … }` or before a comment;
                // older bytes may no longer load, so they are not parsed.
                let text = String::from_utf8_lossy(bytes);
                ids.extend(text.split(['\n', '{', '}', ',']).filter_map(|part| {
                    let part = part.trim_start().trim_start_matches("- ").trim_start();
                    let id = part.strip_prefix("id:")?;
                    let id = id.split(" #").next().unwrap_or(id).trim();
                    Some(id.trim_matches(['"', '\'']).to_string())
                }));
            }
        }
        Ok(ids)
    }

    /// An id for a new seat named `name`. One a removed seat had stays its
    /// own: its runs, spend and memory are kept under it.
    fn seat_id(&self, snapshot: &ConfigSnapshot, name: &str) -> Result<String, EditRefusal> {
        let entries = self.entries()?;
        let had: BTreeSet<String> = entries.into_iter().map(|e| e.file).collect();
        Ok(free_id(name, "seat", |id| {
            let file = format!("seats/{id}.md");
            snapshot.seats().contains_key(id)
                || had.contains(&file)
                || std::fs::symlink_metadata(self.0.root.join(file)).is_ok()
        }))
    }

    fn draft(&self, change: &OrgChangeDto) -> Result<Draft, EditRefusal> {
        // The hash first: a file that changes after it was read is refused
        // by the writer.
        let sha = |file: &str| sha256_hex(&self.bytes(file));
        match change {
            OrgChangeDto::CreateSeat {
                name,
                role,
                team,
                reports_to,
                model,
            } => {
                let snapshot = self.snapshot()?;
                let name = named(name)?;
                let template = role_templates::seats()
                    .into_iter()
                    .find(|s| s.id == *role)
                    .ok_or_else(|| {
                        invalid(&format!("There is no role template {role} in this app."))
                    })?;
                let model = match model {
                    Some(_) if template.role == HUMAN_ROLE => {
                        return Err(invalid("A person's seat has no model."));
                    }
                    Some(m) => {
                        // Story 12.67: the marker the dialog was given.
                        if let Some(words) = crate::accounts::hidden_model(&m.model) {
                            return Err(invalid(&format!("{words}.")));
                        }
                        NewSeatModel::Pick(ModelRef {
                            account: m.account.clone(),
                            model: m.model.clone(),
                        })
                    }
                    None if snapshot.company().default_model.is_some() => {
                        NewSeatModel::CompanyDefault
                    }
                    None => NewSeatModel::Template,
                };
                let id = self.seat_id(&snapshot, &name)?;
                Ok(Draft {
                    node: Some(format!("seat:{id}")),
                    label: format!("Add {name}"),
                    words: format!("Adds the seat {name}, a {}.", template.role),
                    ask: None,
                    write: Write::Create(NewSeat {
                        role: role.clone(),
                        id,
                        name,
                        team: team.clone(),
                        reports_to: reports_to.clone(),
                        model,
                    }),
                })
            }
            OrgChangeDto::DuplicateSeat { seat } => {
                let snapshot = self.snapshot()?;
                let from = snapshot.seats().get(seat).ok_or_else(|| no_seat(seat))?;
                let file = format!("seats/{seat}.md");
                let writer = self.0.editor.writer_of(&file)?;
                let name = format!("{} copy", from.name);
                let id = self.seat_id(&snapshot, &name)?;
                Ok(Draft {
                    write: Write::Copy(writer.copy_of_seat(&file, &id, &name).map_err(refusal_of)?),
                    node: Some(format!("seat:{id}")),
                    label: format!("Duplicate {}", from.name),
                    words: format!("Adds the seat {name}."),
                    ask: Some(format!(
                        "Makes a second seat, {name}, with everything {} has: its model, tools, hosts, folders and budget.",
                        from.name
                    )),
                })
            }
            OrgChangeDto::MoveSeat { seat, under, team } => {
                // Before the hash: a path would read another file.
                if !plain_id(seat) {
                    return Err(no_seat(seat));
                }
                let file = format!("seats/{seat}.md");
                let before = sha(&file);
                let snapshot = self.snapshot()?;
                self.moved(&snapshot, seat, under.as_deref(), team.as_deref())
                    .map(|(ops, label, words, ask)| Draft {
                        write: Write::Edit(
                            ConfigEdit {
                                file,
                                ops,
                                body: None,
                            },
                            before,
                        ),
                        node: None,
                        label,
                        words,
                        ask,
                    })
            }
            OrgChangeDto::RemoveSeat {
                seat,
                before_sha256,
            } => {
                let snapshot = self.snapshot()?;
                let from = snapshot.seats().get(seat).ok_or_else(|| no_seat(seat))?;
                let uses = uses_of(&snapshot, seat);
                if !uses.is_empty() {
                    return Err(invalid(&format!(
                        "{} is still used: {}. Change each of them first.",
                        from.name,
                        uses.join("; ")
                    )));
                }
                Ok(Draft {
                    write: Write::Remove(format!("seats/{seat}.md"), before_sha256.clone()),
                    node: None,
                    label: format!("Remove {}", from.name),
                    words: format!("Deletes {}'s file. History keeps it.", from.name),
                    ask: None,
                })
            }
            OrgChangeDto::AddTeam { name, parent } => {
                let before = sha(COMPANY);
                let snapshot = self.snapshot()?;
                let teams = &snapshot.company().teams;
                let name = named(name)?;
                let had = self.team_ids_before()?;
                let id = free_id(&name, "team", |id| {
                    teams.iter().any(|t| t.id == id) || had.contains(id)
                });
                let mut team = serde_json::json!({ "id": id, "name": name });
                if let Some(parent) = parent {
                    if !teams.iter().any(|t| t.id == *parent) {
                        return Err(no_team(parent));
                    }
                    team["parent"] = parent.as_str().into();
                }
                let op = if teams.is_empty() {
                    EditOp::Set {
                        path: vec!["teams".into()],
                        value: vec![team].into(),
                    }
                } else {
                    EditOp::Set {
                        path: vec!["teams".into(), teams.len().to_string()],
                        value: team,
                    }
                };
                Ok(Draft {
                    write: Write::Edit(company_edit(op), before),
                    node: Some(format!("team:{id}")),
                    label: format!("Add {name}"),
                    words: format!("Adds the team {name}."),
                    ask: None,
                })
            }
            OrgChangeDto::RemoveTeam { team } => {
                let before = sha(COMPANY);
                let snapshot = self.snapshot()?;
                let teams = &snapshot.company().teams;
                let at = teams
                    .iter()
                    .position(|t| t.id == *team)
                    .ok_or_else(|| no_team(team))?;
                let name = &teams[at].name;
                let seats = snapshot.seats().values().filter(|s| s.team == *team);
                match seats.count() {
                    0 => {}
                    1 => {
                        return Err(invalid(&format!(
                            "{name} has 1 seat; move or remove it first."
                        )));
                    }
                    n => {
                        return Err(invalid(&format!(
                            "{name} has {n} seats; move or remove them first."
                        )));
                    }
                }
                Ok(Draft {
                    write: Write::Edit(
                        company_edit(EditOp::Remove {
                            path: vec!["teams".into(), at.to_string()],
                        }),
                        before,
                    ),
                    node: None,
                    label: format!("Remove {name}"),
                    words: format!("Removes the team {name}."),
                    ask: None,
                })
            }
        }
    }

    /// The edit of a move, with its label, its words and, to another team,
    /// what the person confirms. A Head keeps the team it heads when it
    /// goes under another seat.
    #[allow(clippy::type_complexity)]
    fn moved(
        &self,
        snapshot: &ConfigSnapshot,
        id: &str,
        under: Option<&str>,
        team: Option<&str>,
    ) -> Result<(Vec<EditOp>, String, String, Option<String>), EditRefusal> {
        let seats = snapshot.seats();
        let seat = seats.get(id).ok_or_else(|| no_seat(id))?;
        let name = &seat.name;
        let (to_team, to_boss, place) = match (under, team) {
            (Some(boss), None) => {
                let boss = seats.get(boss).ok_or_else(|| no_seat(boss))?;
                if boss.id == seat.id {
                    return Err(invalid(&format!("{name} cannot report to itself.")));
                }
                let mut seen = BTreeSet::new();
                let mut above = manager_of(snapshot, boss);
                while let Some(next) = above.filter(|a| seen.insert(a.clone())) {
                    if next == seat.id {
                        return Err(invalid(&format!(
                            "{} reports to {name}, so {name} cannot report to {}.",
                            boss.name, boss.name
                        )));
                    }
                    above = seats.get(&next).and_then(|s| manager_of(snapshot, s));
                }
                let to = if seat.role == HEAD_ROLE {
                    &seat.team
                } else {
                    &boss.team
                };
                (
                    to.as_str(),
                    Some(boss.id.as_str()),
                    format!("under {}", boss.name),
                )
            }
            (None, Some(team)) => (team, None, String::new()),
            _ => return Err(invalid("A move names one seat or one team to go to.")),
        };
        let team_name = |id: &str| {
            let teams = &snapshot.company().teams;
            let team = teams.iter().find(|t| t.id == id);
            team.map(|t| t.name.clone()).ok_or_else(|| no_team(id))
        };
        let to_name = team_name(to_team)?;
        let place = if place.is_empty() {
            format!("to {to_name}")
        } else {
            place
        };
        let mut ops = Vec::new();
        let other_team = seat.team != to_team;
        if other_team {
            ops.push(set("team", Some(to_team)));
        }
        if seat.reports_to.as_deref() != to_boss {
            ops.push(set("reports_to", to_boss));
        }
        if ops.is_empty() {
            return Err(refuse(
                EditRefusalKind::NoChange,
                format!("{name} is there already. Nothing was written."),
            ));
        }
        let ask = if other_team {
            Some(format!(
                "Moves {name} from {} to {to_name}: it then works for that team, with that team's tables and hand-offs.",
                team_name(&seat.team)?
            ))
        } else {
            None
        };
        Ok((
            ops,
            format!("Move {name}"),
            format!("Moves {name} {place}."),
            ask,
        ))
    }

    /// The writer's own checks of `draft`: its diff and what it widens.
    fn check(&self, draft: &Draft) -> Result<(String, Vec<Widening>), EditRefusal> {
        let editor = &self.0.editor;
        match &draft.write {
            Write::Create(seat) => editor.writer()?.check_new_seat(seat),
            Write::Copy(create) => editor.writer()?.check_create(create),
            Write::Edit(edit, sha) => {
                let writer = editor.writer_of(&edit.file)?;
                writer
                    .preview_edit(edit.clone(), sha)
                    .and_then(|diff| Ok((diff, writer.classify_edit(edit)?)))
            }
            Write::Remove(file, sha) => editor.writer_of(file)?.check_removal(file, sha),
        }
        .map_err(refusal_of)
    }
}

fn company_edit(op: EditOp) -> ConfigEdit {
    ConfigEdit {
        file: COMPANY.into(),
        ops: vec![op],
        body: None,
    }
}

impl OrgDesk for Desk {
    fn roles(&self) -> Result<RolesDto, String> {
        let snapshot = self.snapshot().map_err(|e| e.words)?;
        let default = snapshot.company().default_model.as_ref();
        let roles = role_templates::seats().into_iter().map(|seat| {
            let human = seat.role == HUMAN_ROLE;
            let (model, model_from) = match (default, seat.model) {
                _ if human => (None, None),
                (Some(d), _) => (
                    Some(shown_model(&d.model)),
                    Some("company default".to_string()),
                ),
                (None, own) => {
                    let from = own
                        .as_ref()
                        .map(|_| format!("Recommended for {}", seat.role));
                    (own.map(|m| m.model), from)
                }
            };
            RoleDto {
                id: seat.id,
                name: seat.role,
                human,
                capabilities: seat
                    .capabilities
                    .iter()
                    .filter(|(_, setting)| setting.on)
                    .map(|(c, _)| capability_name(*c).to_string())
                    .collect(),
                model,
                model_from,
            }
        });
        Ok(RolesDto {
            roles: roles.collect(),
        })
    }

    fn removal(&self, id: &str) -> Result<Option<SeatRemovalDto>, String> {
        if !plain_id(id) {
            return Ok(None);
        }
        // Hashed before the load, so the hash is never newer than what the
        // dialog says.
        let before_sha256 = sha256_hex(&self.bytes(&format!("seats/{id}.md")));
        let snapshot = self.snapshot().map_err(|e| e.words)?;
        Ok(snapshot.seats().get(id).map(|seat| SeatRemovalDto {
            seat: seat.id.clone(),
            name: seat.name.clone(),
            uses: uses_of(&snapshot, id),
            before_sha256,
        }))
    }

    fn plan(&self, change: &OrgChangeDto) -> Result<OrgPlan, EditRefusal> {
        let draft = self.draft(change)?;
        let (diff, widenings) = self.check(&draft)?;
        // The widenings' own sentences say what a change gives; `ask` is
        // there for one that gives nothing.
        let mut effects: Vec<String> = widenings.iter().map(|w| w.sentence.clone()).collect();
        if effects.is_empty() {
            effects.extend(draft.ask);
        }
        Ok(OrgPlan {
            diff,
            words: draft.words,
            confirm: !effects.is_empty(),
            effects,
            widenings,
        })
    }

    fn apply(
        &self,
        by: Actor,
        change: OrgChangeDto,
        consent: Option<WideningConsent>,
    ) -> Result<OrgChangedDto, EditRefusal> {
        if !matches!(by, Actor::Human { .. }) {
            return Err(refuse(
                EditRefusalKind::Refused,
                "Only a person changes the org chart. Nothing was written.",
            ));
        }
        let editor = &self.0.editor;
        let draft = self.draft(&change)?;
        if draft.ask.is_some() && consent.is_none() {
            self.check(&draft)?;
            return Err(refuse(
                EditRefusalKind::Refused,
                format!(
                    "{} needs your confirmation. Nothing was written.",
                    draft.label
                ),
            ));
        }
        let consent = consent.as_ref();
        let written: Result<_, WriteError> = match draft.write {
            Write::Create(seat) => editor.writer()?.create_seat(by, &seat, consent),
            Write::Copy(create) => match consent {
                Some(consent) => editor.writer()?.create_confirmed(by, create, consent),
                None => editor.writer()?.create(by, create),
            },
            Write::Edit(edit, sha) => {
                let writer = editor.writer_of(&edit.file)?;
                match consent {
                    Some(consent) => {
                        writer.apply_with_audit_confirmed(by, edit, &sha, Vec::new(), consent)
                    }
                    None => writer.apply_with_audit(by, edit, &sha, Vec::new()),
                }
            }
            Write::Remove(file, sha) => {
                let writer = editor.writer_of(&file)?;
                writer.remove_seat(by, &file, &sha, consent)
            }
        };
        let entry = written.map_err(refusal_of)?;
        Ok(OrgChangedDto {
            edited: editor.edited(&entry, &draft.label),
            node: draft.node,
        })
    }
}
