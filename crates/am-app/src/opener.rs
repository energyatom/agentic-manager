//! The served folder as the server sees it (AD-32, story 5.16): waiting for
//! its company in the pre-open state, or open. am-server reaches it only
//! through its port [`ProjectOpener`]: the project's status, the first-run
//! wizard's data, its create of the company, which opens the project in the
//! same process and keeps every session, and a later step done. Story 5.19:
//! a project that stays closed is held with why, and a person's decision
//! opens it the same way; and the open project's `.gitignore` line.
//!
//! The words of a status or a refusal here are for the page.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use am_api::{
    CreateCompanyBody, ProjectActionDto, ProjectDecisionDto, ProjectDecisionKindDto,
    ProjectIgnoreDto, ProjectStatusDto, WizardDto,
};
use am_domain::runtime::OPEN_MARKER;
use am_domain::{Actor, BoxFuture};
use am_server::{AppState, CreateRefusal, CreateRefusalKind, ProjectOpener};
use am_store::{StoreError, WriteCommand};

use crate::locale::{currencies, currency_of};
use crate::runtime::{
    Action, DecideRefusal, DecideRefusalKind, Held, NewCompanyInput, Opened, PreOpen, Reason,
    company_exists,
};
use crate::serve::{Host, Running, closed_line};

/// The last step of the wizard this app has.
const LAST_STEP: u8 = 2;
/// Words the wizard never shows: it needs no other tool than the app.
const NOT_ON_THE_PAGE: [&str; 3] = ["terminal", "command", "agentic "];

/// The served folder's state.
pub(crate) enum Folder {
    /// No project is open in it. After a create whose project could not be
    /// opened, it holds a `company.yaml`.
    PreOpen(Box<PreOpen>),
    /// Its project stays closed until a person decides, or for good (story
    /// 5.19).
    Held(Box<Held>),
    Open(Box<Running>),
    /// Not begun, or the server is ending.
    Closed,
}

/// The opener of one served folder. A create or a decision holds the state
/// until the project is open, so a stop meanwhile waits for it and then
/// closes it.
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

    /// `work` on the held folder, in a thread that may wait; its refusal in
    /// the page's words.
    fn off_the_executor(
        &self,
        state: &AppState,
        work: impl FnOnce(&Host, &mut Folder, &AppState) -> Result<ProjectStatusDto, CreateRefusal>
        + Send
        + 'static,
    ) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>> {
        let (host, folder, state) = (self.host.clone(), self.folder.clone(), state.clone());
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                work(&host, &mut lock(&folder), &state)
                    .map_err(|e| for_the_page(&host, e, NOT_OPENED))
            })
            .await
            .unwrap_or_else(|_| Err(refused(CreateRefusalKind::Failed, NOT_OPENED)))
        })
    }
}

fn lock(folder: &Mutex<Folder>) -> MutexGuard<'_, Folder> {
    folder.lock().unwrap_or_else(PoisonError::into_inner)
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
        decision: None,
    };
    match folder {
        Folder::Held(held) => {
            let decision = decision_of(held);
            let refusal = decision.is_none().then(|| page_words(held.words(), CLOSED));
            Ok(ProjectStatusDto {
                decision,
                ..dto("not-open", held.root(), refusal.as_deref(), None)
            })
        }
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

/// What the page says of a closed project whose own words are not for it.
const CLOSED: &str = "The app cannot open it as it is now. Nothing was changed.";

/// `words` as a sentence of the page, or `instead` when they name another
/// tool.
fn page_words(words: &str, instead: &str) -> String {
    let low = words.to_lowercase();
    if NOT_ON_THE_PAGE.iter().any(|w| low.contains(w)) {
        return instead.into();
    }
    let mut chars = words.chars();
    let mut said: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    said.push_str(chars.as_str());
    if !said.ends_with(['.', '!', '?']) {
        said.push('.');
    }
    said
}

/// `refusal` as the page shows it. What names another tool goes to the
/// server's own output instead.
fn for_the_page(host: &Host, refusal: CreateRefusal, instead: &str) -> CreateRefusal {
    let words = page_words(&refusal.words, instead);
    if words == instead {
        (host.output.warn)(&format!("agentic: {}", refusal.words));
    }
    CreateRefusal { words, ..refusal }
}

/// Story 5.19: the decision that opens the held folder's project, if one
/// does. The other Mac's name comes from a file in the folder: cut to a
/// line's length.
fn decision_of(held: &Held) -> Option<ProjectDecisionDto> {
    let reason = held.reason()?;
    let mut dto = ProjectDecisionDto {
        kind: ProjectDecisionKindDto::AnotherMac,
        mac: None,
        since: None,
        folder: None,
        recorded_id: None,
        found_id: None,
        actions: reason.actions().iter().map(|a| action_dto(*a)).collect(),
        waiting: held.waiting().map(action_dto),
        shown: held.shown(),
    };
    match reason {
        Reason::AnotherMac { marker } => {
            // A marker that cannot be read has no id, and names no Mac.
            if !marker.mac_id.is_empty() {
                dto.mac = Some(marker.mac_name.chars().take(80).collect());
            }
            let since = marker.opened_at.parse::<jiff::Timestamp>().ok();
            dto.since = since.map(am_store::ts);
        }
        Reason::DiskAway { recorded, .. } => {
            dto.kind = ProjectDecisionKindDto::DiskAway;
            dto.folder = Some(recorded.path.display().to_string());
        }
        Reason::IdChanged { recorded, found } => {
            dto.kind = ProjectDecisionKindDto::IdChanged;
            dto.recorded_id = Some(recorded.to_string());
            dto.found_id = found.as_ref().map(|f| f.chars().take(80).collect());
        }
        Reason::Copy { original, .. } => {
            dto.kind = ProjectDecisionKindDto::Copy;
            dto.folder = Some(original.path.display().to_string());
        }
    }
    Some(dto)
}

fn action_dto(action: Action) -> ProjectActionDto {
    match action {
        Action::OpenHere => ProjectActionDto::OpenHere,
        Action::ConfirmMove => ProjectActionDto::ConfirmMove,
        Action::KeepState => ProjectActionDto::KeepState,
        Action::TreatAsNew => ProjectActionDto::TreatAsNew,
    }
}

fn action_of(action: ProjectActionDto) -> Action {
    match action {
        ProjectActionDto::OpenHere => Action::OpenHere,
        ProjectActionDto::ConfirmMove => Action::ConfirmMove,
        ProjectActionDto::KeepState => Action::KeepState,
        ProjectActionDto::TreatAsNew => Action::TreatAsNew,
    }
}

const NOT_OPENED: &str =
    "The project could not be opened here. Quit the app and open it again on this folder.";

/// Hands the project a decision or *Check again* `opened` to the running
/// server; none: the folder is held on, for the reason it has now.
fn settle(
    host: &Host,
    folder: &mut Folder,
    state: &AppState,
    opened: Option<Opened>,
) -> Result<ProjectStatusDto, CreateRefusal> {
    let Folder::Held(held) = folder else {
        return status_of(folder);
    };
    let Some(opened) = opened else {
        (host.output.warn)(&closed_line(held));
        return status_of(folder);
    };
    let root = held.root().to_path_buf();
    match host.hand_over(state, opened, &root) {
        Ok(running) => {
            *folder = Folder::Open(Box::new(running));
            status_of(folder)
        }
        Err(e) => {
            (host.output.warn)(&format!("agentic: {e}"));
            held.close_with(NOT_OPENED);
            Err(refused(CreateRefusalKind::Failed, NOT_OPENED))
        }
    }
}

/// *Check again*: reads why the held folder stays closed once more.
fn check(
    host: &Host,
    folder: &mut Folder,
    state: &AppState,
) -> Result<ProjectStatusDto, CreateRefusal> {
    let Folder::Held(held) = folder else {
        return status_of(folder);
    };
    let before = held.shown();
    let opened = held
        .check(host.identity())
        .map_err(|e| refused(CreateRefusalKind::Failed, &e.0))?;
    if opened.is_none() && held.shown() == before {
        return status_of(folder);
    }
    settle(host, folder, state, opened)
}

/// Carries out a person's decision on the held folder.
fn decide(
    host: &Host,
    folder: &mut Folder,
    state: &AppState,
    action: Action,
    shown: &str,
) -> Result<ProjectStatusDto, CreateRefusal> {
    let Folder::Held(held) = folder else {
        return Err(refused(
            CreateRefusalKind::DecisionChanged,
            "Nothing waits for a decision here any more. Nothing was done.",
        ));
    };
    match held.decide(host.identity(), action, shown) {
        Ok(opened) => settle(host, folder, state, opened),
        Err(DecideRefusal {
            kind,
            words,
            opened,
        }) => {
            // Nothing keeps it closed any more: it opens, undecided.
            if let Some(opened) = opened {
                settle(host, folder, state, Some(*opened))?;
            }
            let kind = match kind {
                DecideRefusalKind::Changed | DecideRefusalKind::NotOffered => {
                    CreateRefusalKind::DecisionChanged
                }
                DecideRefusalKind::Failed => CreateRefusalKind::Failed,
            };
            Err(refused(kind, &words))
        }
    }
}

const NOT_CREATED: &str =
    "The company could not be created. Quit the app, open it again on this folder and try again.";

/// Creates the company in the held folder and opens the project in `state`.
fn create(
    host: &Host,
    folder: &mut Folder,
    state: &AppState,
    input: &NewCompanyInput,
) -> Result<ProjectStatusDto, CreateRefusal> {
    let held = match folder {
        Folder::PreOpen(held) => held,
        Folder::Open(_) | Folder::Held(_) => return Err(company_exists()),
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
            decision: None,
        })
    }

    fn check(&self, state: &AppState) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>> {
        self.off_the_executor(state, check)
    }

    fn decide(
        &self,
        state: &AppState,
        by: Actor,
        action: ProjectActionDto,
        shown: String,
    ) -> BoxFuture<Result<ProjectStatusDto, CreateRefusal>> {
        if !matches!(by, Actor::Human { .. }) {
            return Box::pin(async {
                Err(refused(
                    CreateRefusalKind::Invalid,
                    "Only a person decides how a project opens. Nothing was done.",
                ))
            });
        }
        self.off_the_executor(state, move |host, folder, state| {
            decide(host, folder, state, action_of(action), &shown)
        })
    }

    fn ignore(&self) -> Result<ProjectIgnoreDto, CreateRefusal> {
        let folder = lock(&self.folder);
        let Folder::Open(running) = &*folder else {
            return Err(refused(CreateRefusalKind::Invalid, "No project is open."));
        };
        let offer =
            am_config::lacks_ignore_line(&running.root, OPEN_MARKER).unwrap_or_else(|why| {
                tracing::warn!("no line is offered: {why}");
                false
            });
        Ok(ProjectIgnoreDto { offer })
    }

    fn add_ignore(&self, by: Actor) -> Result<ProjectIgnoreDto, CreateRefusal> {
        let folder = lock(&self.folder);
        let Folder::Open(running) = &*folder else {
            return Err(refused(CreateRefusalKind::Invalid, "No project is open."));
        };
        let failed = |why: String| {
            let refusal = refused(CreateRefusalKind::Failed, &why);
            for_the_page(&self.host, refusal, "The line could not be added.")
        };
        // Listed meanwhile (a second click, or by hand): nothing to do.
        if !am_config::lacks_ignore_line(&running.root, OPEN_MARKER).map_err(failed)? {
            return Ok(ProjectIgnoreDto { offer: false });
        }
        // The entry comes before the file changes, so it says what was
        // decided, not what was reached.
        let audit = WriteCommand::Audit {
            action: "project.ignore_added".into(),
            target: running.opened.project_id.to_string(),
            outcome: format!("add {OPEN_MARKER}"),
            hash: None,
            args: std::collections::BTreeMap::from([("file".into(), ".gitignore".into())]),
        };
        let writer = running.opened.store.writer();
        am_config::add_ignore_line(&by, &running.root, OPEN_MARKER, || {
            writer
                .exec(by.clone(), audit)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .map_err(failed)?;
        Ok(ProjectIgnoreDto { offer: false })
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
            // Search, page reading and folder access are not built yet, so
            // none is listed (owner, 2026-12-26): each joins with its epic
            // 12 story.
            built_in: Vec::new(),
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
                    .map_err(|e| for_the_page(&host, e, NOT_CREATED))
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
}
