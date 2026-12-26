//! The served folder as the server sees it (AD-32, story 5.16): waiting for
//! its company in the pre-open state, or open. am-server reaches it only
//! through its port [`ProjectOpener`]: the project's status, the first-run
//! wizard's data, its create of the company, which opens the project in the
//! same process and keeps every session, and a later step done.
//!
//! The words of a status or a refusal here are for the page.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use am_api::{BuiltInDto, CreateCompanyBody, ProjectStatusDto, WizardDto};
use am_domain::{Actor, BoxFuture};
use am_server::{AppState, CreateRefusal, CreateRefusalKind, ProjectOpener};
use am_store::{StoreError, WriteCommand};

use crate::locale::{currencies, currency_of};
use crate::runtime::{NewCompanyInput, PreOpen, company_exists};
use crate::serve::{Host, Running};

/// The last step of the wizard this app has.
const LAST_STEP: u8 = 2;
/// Words the wizard never shows: it needs no other tool than the app.
const NOT_ON_THE_PAGE: [&str; 3] = ["terminal", "command", "agentic "];

/// The served folder's state.
pub(crate) enum Folder {
    /// No project is open in it. After a create whose project could not be
    /// opened, it holds a `company.yaml`.
    PreOpen(Box<PreOpen>),
    Open(Box<Running>),
    /// Not begun, or the server is ending.
    Closed,
}

/// The opener of one served folder. A create holds the state until the
/// project is open, so a stop meanwhile waits for it and then closes it.
pub(crate) struct FolderOpener {
    host: Arc<Host>,
    folder: Arc<Mutex<Folder>>,
}

impl FolderOpener {
    pub(crate) fn new(host: Arc<Host>, folder: Folder) -> FolderOpener {
        FolderOpener {
            host,
            folder: Arc::new(Mutex::new(folder)),
        }
    }

    /// Puts `folder` in its place and returns what was there.
    pub(crate) fn replace(&self, folder: Folder) -> Folder {
        std::mem::replace(&mut *lock(&self.folder), folder)
    }
}

fn lock(folder: &Mutex<Folder>) -> MutexGuard<'_, Folder> {
    folder.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What every seat may be given without a key (RULE-20). Every one is
/// `ready`: nothing here can be starting before the bundled services are
/// supervised (epic 12). Web search is left out until story 12.18 builds
/// Local search (owner, 2026-12-26).
fn built_in() -> Vec<BuiltInDto> {
    [
        ("Browse & read pages", "Crawl"),
        ("Folder access", "your models read the files"),
    ]
    .map(|(name, provider)| BuiltInDto {
        name: name.into(),
        provider: provider.into(),
        state: "ready".into(),
    })
    .into()
}

fn refused(kind: CreateRefusalKind, words: &str) -> CreateRefusal {
    CreateRefusal {
        kind,
        words: words.into(),
    }
}

fn closing() -> CreateRefusal {
    refused(
        CreateRefusalKind::Failed,
        "The app is closing. Nothing was written.",
    )
}

/// The step to show after the completed `steps`: none for a project the
/// wizard did not make, and none once its last step is done.
fn next_step(steps: &[u8]) -> Option<u8> {
    let next = steps.iter().max()? + 1;
    (next <= LAST_STEP).then_some(next)
}

fn status_of(folder: &Folder) -> Result<ProjectStatusDto, CreateRefusal> {
    let dto = |project: &str, root: &Path, refusal: Option<&str>, step| ProjectStatusDto {
        project: project.into(),
        folder: Some(root.display().to_string()),
        refusal: refusal.map(str::to_string),
        step,
    };
    match folder {
        Folder::PreOpen(held) => {
            let root = held.root();
            let refusal = match am_config::read_company(root) {
                Err(am_config::CompanyRefusal::Empty) => None,
                Err(am_config::CompanyRefusal::NoCompanyYaml) => Some(
                    "This folder holds config files but no company.yaml, so it is not a company the app can open. Put its company.yaml back, or open the app on an empty folder to start a new company.",
                ),
                _ => Some(
                    "This folder now holds a company.yaml. Quit the app and open it again on this folder to open that company.",
                ),
            };
            let step = refusal.is_none().then_some(1);
            Ok(dto("not-open", root, refusal, step))
        }
        Folder::Open(running) => {
            // The project is open whether or not its steps can be read.
            let steps = running
                .opened
                .store
                .reader()
                .and_then(|r| r.wizard_steps())
                .unwrap_or_else(|e| {
                    tracing::warn!("the setup's progress could not be read: {e}");
                    Vec::new()
                });
            Ok(dto("open", &running.root, None, next_step(&steps)))
        }
        Folder::Closed => Err(closing()),
    }
}

/// `refusal` as the page shows it. What names another tool goes to the
/// server's own output instead.
fn for_the_page(host: &Host, refusal: CreateRefusal) -> CreateRefusal {
    let words = refusal.words.to_lowercase();
    if !NOT_ON_THE_PAGE.iter().any(|w| words.contains(w)) {
        return refusal;
    }
    (host.output.warn)(&format!("agentic: {}", refusal.words));
    refused(
        refusal.kind,
        "The company could not be created. Quit the app, open it again on this folder and try again.",
    )
}

/// Creates the company in the held folder and opens the project in `state`.
fn create(
    host: &Host,
    folder: &mut Folder,
    state: &AppState,
    input: &NewCompanyInput,
) -> Result<ProjectStatusDto, CreateRefusal> {
    let held = match folder {
        Folder::PreOpen(held) => held,
        Folder::Open(_) => return Err(company_exists()),
        Folder::Closed => return Err(closing()),
    };
    let opened = held.create(input)?;
    let root = held.root().to_path_buf();
    // From here on the company is made: a failure leaves it on disk for the
    // next start, and `opened` closes its store and removes the marker.
    let running = host.hand_over(state, opened, &root).map_err(|e| {
        (host.output.warn)(&format!("agentic: {e}"));
        refused(
            CreateRefusalKind::Failed,
            "The company was created, but it could not be opened here. Quit the app and open it again on this folder.",
        )
    })?;
    *folder = Folder::Open(Box::new(running));
    status_of(folder)
}

impl ProjectOpener for FolderOpener {
    fn status(&self) -> ProjectStatusDto {
        status_of(&lock(&self.folder)).unwrap_or_else(|e| ProjectStatusDto {
            project: "not-open".into(),
            folder: None,
            refusal: Some(e.words),
            step: None,
        })
    }

    fn wizard(&self) -> Result<WizardDto, CreateRefusal> {
        let status = status_of(&lock(&self.folder))?;
        let locale = (self.host.locale)();
        let folder = status.folder.unwrap_or_default();
        Ok(WizardDto {
            step: status.step,
            company_file: Path::new(&folder)
                .join("company.yaml")
                .display()
                .to_string(),
            timezone: locale.timezone,
            currency: locale
                .identifier
                .as_deref()
                .and_then(currency_of)
                .map(str::to_string),
            currencies: currencies().map(str::to_string).collect(),
            built_in: built_in(),
        })
    }

    fn create(
        &self,
        state: &AppState,
        by: Actor,
        body: CreateCompanyBody,
    ) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>> {
        let (host, folder, state) = (self.host.clone(), self.folder.clone(), state.clone());
        Box::pin(async move {
            if !matches!(by, Actor::Human { .. }) {
                return Err(refused(
                    CreateRefusalKind::Invalid,
                    "Only a person creates a company. Nothing was written.",
                ));
            }
            let input = NewCompanyInput {
                name: body.name,
                timezone: body.timezone,
                currency: body.currency,
            };
            tokio::task::spawn_blocking(move || {
                create(&host, &mut lock(&folder), &state, &input)
                    .map_err(|e| for_the_page(&host, e))
            })
            .await
            .unwrap_or_else(|_| {
                Err(refused(
                    CreateRefusalKind::Failed,
                    "The company could not be created. Quit the app and open it again on this folder.",
                ))
            })
        })
    }

    fn complete(&self, by: Actor, step: u8) -> Result<ProjectStatusDto, CreateRefusal> {
        let folder = lock(&self.folder);
        let Folder::Open(running) = &*folder else {
            return Err(refused(
                CreateRefusalKind::Invalid,
                "The company is not created yet. Nothing was written.",
            ));
        };
        // The create alone completes the first step.
        if step <= 1 {
            return Err(refused(
                CreateRefusalKind::Invalid,
                "The first step is done by creating the company. Nothing was written.",
            ));
        }
        if step > LAST_STEP {
            return Err(refused(
                CreateRefusalKind::Invalid,
                "The setup has no such step. Nothing was written.",
            ));
        }
        running
            .opened
            .store
            .writer()
            .exec(by, WriteCommand::CompleteWizardStep { step })
            .map_err(|e| match e {
                StoreError::Invalid(why) => refused(
                    CreateRefusalKind::Invalid,
                    &format!("The step could not be completed: {why}."),
                ),
                e => {
                    tracing::warn!("the setup's step {step} could not be recorded: {e}");
                    refused(
                        CreateRefusalKind::Failed,
                        "The step could not be saved. Try again.",
                    )
                }
            })?;
        status_of(&folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_step_after_the_completed_ones_is_shown_up_to_the_last() {
        assert_eq!(next_step(&[]), None, "not the wizard's project");
        assert_eq!(next_step(&[1]), Some(2));
        assert_eq!(next_step(&[1, 2]), None);
        assert_eq!(next_step(&[1, 2, 3]), None);
    }

    #[test]
    fn everything_built_in_is_named_with_what_does_it() {
        for b in built_in() {
            assert!(!b.name.is_empty() && !b.provider.is_empty());
            assert_eq!(b.state, "ready");
        }
    }
}
