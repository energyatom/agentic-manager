//! Story 5.1 (AD-14): the open project's company name and teams as its
//! current config declares them, for `GET /api/v1/org` (the shell's
//! toolbar, sidebar and Org route). Read from the config files each time,
//! like the budgets route, so an edit shows on the next ask.

use std::path::{Path, PathBuf};

use am_api::{OrgDto, SeatDto, TeamDto};

/// The org of the project at `root`, or why its config cannot be read. The
/// old Accounts file alone does not stop it (story 5.5b): that project is
/// held, and the shell this draws is the way to the Accounts page's Migrate….
/// Nor do config files from an earlier version of the app (story 5.33): the
/// org is then the one the waiting update would give, or, while that cannot
/// be read either, the company's name alone.
pub fn project_org(root: &Path) -> Result<OrgDto, String> {
    let listing = am_config::migration_listing(root).map_err(|e| e.to_string())?;
    if !listing.waits() {
        return loaded_org(root, am_config::load(root).map_err(|e| e.to_string())?);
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
        return loaded_org(root, updated);
    }
    let company = am_config::read_company(root).map_err(|e| e.to_string())?;
    Ok(OrgDto {
        company: company.name.unwrap_or_default(),
        teams: Vec::new(),
        seats: Vec::new(),
    })
}

fn loaded_org(root: &Path, mut loaded: am_config::Loaded) -> Result<OrgDto, String> {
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
                model: seat.model.as_ref().map(|m| m.model.clone()),
                tint: seat.avatar.as_ref().map(|a| a.tint.clone()),
                step_keys,
            }
        })
        .collect();
    Ok(OrgDto {
        company: company.name.clone(),
        teams,
        seats,
    })
}

/// The Org route's source: the project folder's current config.
pub struct ProjectOrg {
    root: PathBuf,
}

impl ProjectOrg {
    pub fn new(root: PathBuf) -> ProjectOrg {
        ProjectOrg { root }
    }
}

impl am_server::OrgSource for ProjectOrg {
    fn org(&self) -> Result<OrgDto, String> {
        project_org(&self.root)
    }
}
