//! Story 5.1 (AD-14): the open project's company name and teams as its
//! current config declares them, for `GET /api/v1/org` (the shell's
//! toolbar, sidebar and Org route). Read from the config files each time,
//! like the budgets route, so an edit shows on the next ask.
//!
//! Story 5.8: the hats, and the CEO goals and guidance notes still in force
//! by the clock it is given, with the hash of `company.yaml` an edit of
//! them carries back.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::{GoalDto, GuidanceDto, HatDto, OrgDto, SeatDto, TeamDto};
use am_domain::Clock;
use am_domain::redaction::shown_model;

/// "Goal G1", as the page and the toast name a CEO goal.
pub(crate) fn goal_label(id: &str) -> String {
    format!("Goal {}", id.to_uppercase())
}

/// "Note N1", the same for a guidance note.
pub(crate) fn note_label(id: &str) -> String {
    format!("Note {}", id.to_uppercase())
}

/// The org of the project at `root` now, or why its config cannot be read.
pub fn project_org(root: &Path) -> Result<OrgDto, String> {
    org_at(root, crate::cli::system_clock().now())
}

/// [`project_org`] at `now`. The old Accounts file alone does not stop it
/// (story 5.5b): that project is held, and the shell this draws is the way
/// to the Accounts page's Migrate….
/// Nor do config files from an earlier version of the app (story 5.33): the
/// org is then the one the waiting update would give, or, while that cannot
/// be read either, the company's name alone.
fn org_at(root: &Path, now: jiff::Timestamp) -> Result<OrgDto, String> {
    // Read before the load: a change in between leaves an old hash, and an
    // edit on an old hash is refused.
    let company_file = std::fs::read(root.join("company.yaml")).unwrap_or_default();
    let company_sha256 = am_config::sha256_hex(&company_file);
    let listing = am_config::migration_listing(root).map_err(|e| e.to_string())?;
    if !listing.waits() {
        let loaded = am_config::load(root).map_err(|e| e.to_string())?;
        return loaded_org(root, loaded, now, company_sha256);
    }
    let mut files = am_config::grant_files(root);
    for offer in listing.offers {
        files.insert(offer.file, offer.after);
    }
    for file in listing.no_path {
        files.remove(&file.file);
    }
    files.remove(am_config::LEGACY_ACCOUNTS_FILE);
    let updated = am_config::snapshot_of_files(root, files).map_err(|e| e.to_string())?;
    if updated.snapshot.is_some() {
        return loaded_org(root, updated, now, company_sha256);
    }
    let company = am_config::read_company(root).map_err(|e| e.to_string())?;
    Ok(OrgDto {
        company: company.name.unwrap_or_default(),
        teams: Vec::new(),
        seats: Vec::new(),
        hats: Vec::new(),
        goals: Vec::new(),
        guidance: Vec::new(),
        company_sha256,
    })
}

fn loaded_org(
    root: &Path,
    mut loaded: am_config::Loaded,
    now: jiff::Timestamp,
    company_sha256: String,
) -> Result<OrgDto, String> {
    if loaded.snapshot.is_none() {
        let mut files = am_config::grant_files(root);
        if files.remove(am_config::LEGACY_ACCOUNTS_FILE).is_some() {
            loaded = am_config::snapshot_of_files(root, files).map_err(|e| e.to_string())?;
        }
    }
    let Some(snapshot) = loaded.snapshot else {
        let problems: Vec<String> = loaded
            .findings
            .iter()
            .filter(|f| f.severity == am_config::Severity::Error)
            .map(|f| format!("{}: {}", f.file, f.message))
            .collect();
        return Err(if problems.is_empty() {
            "it does not load".into()
        } else {
            problems.join("; ")
        });
    };
    let company = snapshot.company();
    let teams = company
        .teams
        .iter()
        .map(|team| TeamDto {
            id: team.id.clone(),
            name: team.name.clone(),
            description: team.description.clone(),
            parent: team.parent.clone(),
            seat_count: u32::try_from(
                snapshot
                    .seats()
                    .values()
                    .filter(|seat| seat.team == team.id)
                    .count(),
            )
            .unwrap_or(u32::MAX),
        })
        .collect();
    // Story 5.2: the seats, each with the keys of the workflow steps it runs
    // (a `step.updated` event names a step key, not a seat).
    let seats = snapshot
        .seats()
        .values()
        .map(|seat| {
            let mut step_keys: Vec<String> = snapshot
                .workflows()
                .values()
                .flat_map(|workflow| workflow.steps.iter())
                .filter(|step| step.seat.as_deref() == Some(seat.id.as_str()))
                .map(|step| step.id.clone())
                .collect();
            step_keys.sort();
            step_keys.dedup();
            SeatDto {
                id: seat.id.clone(),
                name: seat.name.clone(),
                role: seat.role.clone(),
                team: seat.team.clone(),
                reports_to: seat.reports_to.clone(),
                human: seat.role == crate::routing::HUMAN_ROLE,
                account: seat.model.as_ref().map(|m| m.account.clone()),
                model: seat.model.as_ref().map(|m| shown_model(&m.model)),
                tint: seat.avatar.as_ref().map(|a| a.tint.clone()),
                step_keys,
            }
        })
        .collect();
    Ok(OrgDto {
        company: company.name.clone(),
        teams,
        seats,
        hats: company
            .hats
            .iter()
            .map(|hat| HatDto {
                id: hat.id.clone(),
                name: hat.name.clone(),
                seat: snapshot.hat_seat(hat),
            })
            .collect(),
        goals: snapshot
            .active_goals(now)
            .into_iter()
            .map(|goal| GoalDto {
                label: goal_label(&goal.id),
                id: goal.id,
                text: goal.text,
                team: goal.team,
                target: goal.target,
                period: goal.period,
                ends: goal.ends.map(|day| day.to_string()),
            })
            .collect(),
        guidance: snapshot
            .active_guidance(now)
            .into_iter()
            .map(|note| GuidanceDto {
                label: note_label(&note.id),
                days_left: snapshot
                    .days_left(&note, now)
                    .and_then(|days| u32::try_from(days).ok()),
                id: note.id,
                text: note.text,
                team: note.team,
                seat: note.seat,
            })
            .collect(),
        company_sha256,
    })
}

/// The Org route's source: the project folder's current config, read at the
/// clock's now.
pub struct ProjectOrg {
    root: PathBuf,
    clock: Arc<dyn Clock>,
}

impl ProjectOrg {
    pub fn new(root: PathBuf) -> ProjectOrg {
        ProjectOrg::with_clock(root, crate::cli::system_clock())
    }

    /// [`ProjectOrg::new`] on `clock` (story 5.8): what has ended is gone.
    pub fn with_clock(root: PathBuf, clock: Arc<dyn Clock>) -> ProjectOrg {
        ProjectOrg { root, clock }
    }
}

impl am_server::OrgSource for ProjectOrg {
    fn org(&self) -> Result<OrgDto, String> {
        org_at(&self.root, self.clock.now())
    }
}
