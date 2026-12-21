//! Story 5.1 (AD-14): the open project's company name and teams as its
//! current config declares them, for `GET /api/v1/org` (the shell's
//! toolbar, sidebar and Org route). Read from the config files each time,
//! like the budgets route, so an edit shows on the next ask.

use std::path::{Path, PathBuf};

use am_api::{OrgDto, TeamDto};

/// The org of the project at `root`, or why its config cannot be read.
pub fn project_org(root: &Path) -> Result<OrgDto, String> {
    let loaded = am_config::load(root).map_err(|e| e.to_string())?;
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
    Ok(OrgDto {
        company: company.name.clone(),
        teams,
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
