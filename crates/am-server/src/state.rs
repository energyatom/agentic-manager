//! The server's state (AD-13): the port, the allowed origins, the injected
//! clock, the open project's store path (and, since story 3.4, its writer,
//! for the Inbox's resolve), the event log, the CLI token and
//! the in-memory sign-in table (launch codes, sessions, the pairing code).
//! Nothing here is ever written to disk, a URL or a log, except the launch
//! code in the opened URL's fragment and the CLI token in its own file
//! (written by `agentic serve`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use am_domain::Clock;
use am_engine::scheduler::UnsavedStop;
use axum::http::{HeaderMap, Uri, header};
use jiff::{SignedDuration, Timestamp};

use crate::events::EventLog;
use crate::inbox::PinCheck;
use crate::pairing::{Pairing, PairingCode, PairingLocked};
use crate::secret::{CliToken, ct_eq, random_hex};
use crate::{EVENT_WINDOW, LAUNCH_CODE_TTL};

/// The real clock, when none is injected.
struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Whether `then` is no later than `now` and no more than `ttl` before it.
/// A time in the future (the clock stepped back since) is not within.
pub(crate) fn within(now: Timestamp, then: Timestamp, ttl: Duration) -> bool {
    let ttl = SignedDuration::from_secs(i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX));
    let age = now.duration_since(then);
    age >= SignedDuration::ZERO && age <= ttl
}

/// The sign-in table, behind one lock.
#[derive(Default)]
pub(crate) struct Auth {
    /// Outstanding launch codes and when each was issued.
    launch_codes: Vec<(String, Timestamp)>,
    /// Open sessions: (session id, CSRF value).
    sessions: Vec<(String, String)>,
    pub(crate) pairing: Pairing,
}

struct Shared {
    clock: Arc<dyn Clock>,
    /// Story 5.16 (AD-32): a folder is served and no project is open in it
    /// yet, so the guard answers most routes `project_not_open`.
    pre_open: AtomicBool,
    /// Story 5.16: am-app's opener of the served folder, released with the
    /// writer.
    project_opener: Mutex<Option<Arc<dyn crate::wizard::ProjectOpener>>>,
    project_db: Mutex<Option<PathBuf>>,
    /// Story 3.4: the open project's writer, released at shutdown
    /// ([`AppState::release_project_writer`]).
    project_writer: Mutex<Option<am_store::Writer>>,
    /// Story 3.4, review R1: the check that the project's config is still
    /// the snapshot a run pinned (am-app's), released with the writer.
    pin_check: Mutex<Option<Arc<dyn PinCheck>>>,
    /// Story 4.33b: am-app's Proposal applier, released with the writer.
    proposal_applier: Mutex<Option<Arc<dyn crate::proposal::ProposalApplier>>>,
    /// Story 4.18a: am-app's config reloader, released with the writer.
    config_reloader: Mutex<Option<Arc<dyn crate::reload::ConfigReloader>>>,
    /// Story 5.33: am-app's config updater, released with the writer.
    config_updater: Mutex<Option<Arc<dyn crate::config_update::ConfigUpdater>>>,
    /// Story 4.11b: am-app's import applier, released with the writer.
    import_applier: Mutex<Option<Arc<dyn crate::import::ImportApplier>>>,
    /// Epic org-seats-ui story 11: am-app's import desk, released with the
    /// writer.
    import_desk: Mutex<Option<Arc<dyn crate::import::ImportDesk>>>,
    /// Story 5.3: am-app's seat sheet editor, released with the writer.
    config_editor: Mutex<Option<Arc<dyn crate::config_edit::ConfigEditor>>>,
    /// Story 5.5a: am-app's Accounts desk, released with the writer.
    accounts_desk: Mutex<Option<Arc<dyn crate::accounts::AccountsDesk>>>,
    /// Story 5.4: am-app's model desk, released with the writer.
    model_desk: Mutex<Option<Arc<dyn crate::models::ModelDesk>>>,
    /// Story 5.9: am-app's access desk, released with the writer.
    access_desk: Mutex<Option<Arc<dyn crate::seat_access::AccessDesk>>>,
    /// Story 5.10: am-app's org desk, released with the writer.
    org_desk: Mutex<Option<Arc<dyn crate::org_change::OrgDesk>>>,
    run_driver: Mutex<Option<Arc<dyn am_domain::RunDriver>>>,
    /// Story 12.32: the hold that a stop which could not be saved sets.
    unsaved_stop: Mutex<UnsavedStop>,
    budget_source: Mutex<Option<Arc<dyn BudgetSource>>>,
    workflow_source: Mutex<Option<Arc<dyn WorkflowSource>>>,
    source_status: Mutex<Option<Arc<dyn SourceStatus>>>,
    /// Story 12.1: am-app's Sources desk, released with the writer.
    source_desk: Mutex<Option<Arc<dyn SourceDesk>>>,
    org_source: Mutex<Option<Arc<dyn OrgSource>>>,
    events: EventLog,
    cli_token: CliToken,
    auth: Mutex<Auth>,
    /// Story 4.3: the sessions' event sockets and Raise once's tokens.
    confirm: Mutex<crate::confirm::Registry>,
    /// Story 4.8: the tools an approved external-effect call runs with
    /// (the binary's: none), and the approved calls running now, which
    /// Stop everything cancels.
    approval_tools: am_engine::approval::ApprovalTools,
    approvals_running: Mutex<Vec<Arc<crate::approval::Running>>>,
    /// Story 4.27 (DR-329): the Host or Origin refusal's log-line budget.
    refusal_log: Mutex<crate::guard::RefusalLog>,
    /// Story 4.14: what opens the default browser for `agentic open`
    /// (am-app's adapter), and when the last accepted open was.
    browser_launcher: Option<Arc<dyn crate::open::BrowserLauncher>>,
    last_open: Mutex<Option<Timestamp>>,
}

/// The server's state; clones share it (the allowed origins excepted,
/// which are fixed before serving).
#[derive(Clone)]
pub struct AppState {
    port: u16,
    extra_origins: Vec<String>,
    shared: Arc<Shared>,
}

/// Builds an [`AppState`]: the clock (system by default), the event window
/// (10 000 by default), the open project's `state.db` (none by default)
/// and extra allowed origins.
pub struct AppStateBuilder {
    port: u16,
    clock: Option<Arc<dyn Clock>>,
    event_window: usize,
    pre_open: bool,
    project_opener: Option<Arc<dyn crate::wizard::ProjectOpener>>,
    project_db: Option<PathBuf>,
    project_writer: Option<am_store::Writer>,
    pin_check: Option<Arc<dyn PinCheck>>,
    proposal_applier: Option<Arc<dyn crate::proposal::ProposalApplier>>,
    config_reloader: Option<Arc<dyn crate::reload::ConfigReloader>>,
    config_updater: Option<Arc<dyn crate::config_update::ConfigUpdater>>,
    import_applier: Option<Arc<dyn crate::import::ImportApplier>>,
    import_desk: Option<Arc<dyn crate::import::ImportDesk>>,
    config_editor: Option<Arc<dyn crate::config_edit::ConfigEditor>>,
    accounts_desk: Option<Arc<dyn crate::accounts::AccountsDesk>>,
    model_desk: Option<Arc<dyn crate::models::ModelDesk>>,
    access_desk: Option<Arc<dyn crate::seat_access::AccessDesk>>,
    org_desk: Option<Arc<dyn crate::org_change::OrgDesk>>,
    run_driver: Option<Arc<dyn am_domain::RunDriver>>,
    unsaved_stop: UnsavedStop,
    budget_source: Option<Arc<dyn BudgetSource>>,
    workflow_source: Option<Arc<dyn WorkflowSource>>,
    source_status: Option<Arc<dyn SourceStatus>>,
    source_desk: Option<Arc<dyn SourceDesk>>,
    org_source: Option<Arc<dyn OrgSource>>,
    approval_tools: am_engine::approval::ApprovalTools,
    extra_origins: Vec<String>,
    browser_launcher: Option<Arc<dyn crate::open::BrowserLauncher>>,
}

/// Story 4.2 (AD-4, AD-9): the project's caps as its current config
/// declares them, with the company currency and the budget week and month
/// the clock is in now (company time). am-app implements it; without one,
/// `GET /api/v1/budgets` refuses in words.
pub trait BudgetSource: Send + Sync {
    /// `(caps, currency, week, month)`, or why the config cannot be read.
    fn budgets(&self) -> Result<(am_store::Budgets, String, String, String), String>;
}

/// Epic org-seats-ui story 7: the project's workflows as its current config
/// declares them, each with what a run may cost now, for `GET
/// /api/v1/workflows`. am-app implements it; without one, the route refuses
/// in words.
pub trait WorkflowSource: Send + Sync {
    /// The workflows by id, or why the config cannot be read.
    fn workflows(&self) -> am_domain::BoxFuture<Result<Vec<am_api::WorkflowDto>, String>>;
}

/// Story 4.32 (AD-39): one Local Repository Source's drop-folder status,
/// for `GET /api/v1/sources/{id}/status`. am-app implements it; without
/// one, the route refuses in words. `Ok(None)`: no such Source.
pub trait SourceStatus: Send + Sync {
    fn status(&self, source: &str) -> Result<Option<am_api::SourceStatusDto>, String>;
}

/// Story 12.1 (AD-39): the project's Sources as its current config
/// declares them, and a person's test or load of one. am-app implements
/// it; without one, the routes refuse in words. `Ok(None)`: no such Source.
pub trait SourceDesk: Send + Sync {
    fn list(&self) -> Result<Vec<am_api::SourceDto>, String>;
    /// Reads the Source as a load does, and stores nothing.
    fn test(
        &self,
        source: String,
    ) -> am_domain::BoxFuture<Result<Option<am_api::SourceTestDto>, SourceRefusal>>;
    /// Starts a load and answers its run id; the load goes on.
    fn load(&self, source: String) -> am_domain::BoxFuture<Result<Option<String>, SourceRefusal>>;
}

/// Why a Source was not tested or loaded, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceRefusal {
    /// Only a person at a terminal loads it.
    Terminal(String),
    Refused(String),
}

/// Story 5.1 (AD-4, AD-14): the open project's company name and teams as
/// its current config declares them, for `GET /api/v1/org`. am-app
/// implements it; without one, the route refuses in words.
pub trait OrgSource: Send + Sync {
    /// The org, or why the config cannot be read.
    fn org(&self) -> Result<am_api::OrgDto, String>;
}

/// What `slot` holds now.
fn held<T: Clone>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Puts `value` into `slot`.
fn install<T>(slot: &Mutex<Option<T>>, value: Option<T>) {
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = value;
}

impl AppStateBuilder {
    /// Story 5.16 (AD-32): am-app's opener of the served folder, behind
    /// `GET /api/v1/status` and the wizard's routes. Without one, no folder
    /// is served and the wizard's routes refuse.
    pub fn project_opener(mut self, opener: Arc<dyn crate::wizard::ProjectOpener>) -> Self {
        self.project_opener = Some(opener);
        self
    }

    /// Story 5.16 (AD-32): whether the server starts with its folder's
    /// project not open; [`AppState::open_project`] ends that state.
    pub fn pre_open(mut self, pre_open: bool) -> Self {
        self.pre_open = pre_open;
        self
    }

    /// Story 5.1: the source of the Org route's company and teams.
    pub fn org_source(mut self, source: Arc<dyn OrgSource>) -> Self {
        self.org_source = Some(source);
        self
    }

    /// Story 4.8 (AD-11): the tools an approved external-effect call runs
    /// with. `agentic serve` gives the binary's (`ApprovalTools::shipped`,
    /// none); only tests give a runner (`am_engine::run::approval_tools_with`).
    pub fn approval_tools(mut self, tools: am_engine::approval::ApprovalTools) -> Self {
        self.approval_tools = tools;
        self
    }

    /// Story 4.32: the drop-folder status of the project's Sources.
    pub fn source_status(mut self, source: Arc<dyn SourceStatus>) -> Self {
        self.source_status = Some(source);
        self
    }

    /// Story 12.1: the Sources' list, test and load.
    pub fn source_desk(mut self, desk: Arc<dyn SourceDesk>) -> Self {
        self.source_desk = Some(desk);
        self
    }

    /// Story 4.2: the source of the project's caps for the budgets route.
    pub fn budget_source(mut self, source: Arc<dyn BudgetSource>) -> Self {
        self.budget_source = Some(source);
        self
    }

    /// Epic org-seats-ui story 7: the workflows and their estimates.
    pub fn workflow_source(mut self, source: Arc<dyn WorkflowSource>) -> Self {
        self.workflow_source = Some(source);
        self
    }

    /// Story 4.1 (AD-4, AD-19): the process's run driver, through which the
    /// run start route starts a run (am-app implements it; am-server may
    /// not depend on am-app). Without one, the route refuses.
    pub fn run_driver(mut self, driver: Arc<dyn am_domain::RunDriver>) -> Self {
        self.run_driver = Some(driver);
        self
    }

    /// Story 12.32 (DR-586): the hold that the project's scheduler, driver
    /// and drop folders ask; the stop route sets it when it cannot save.
    pub fn unsaved_stop(mut self, unsaved: UnsavedStop) -> Self {
        self.unsaved_stop = unsaved;
        self
    }

    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// How many events the log holds for `since=` replay.
    pub fn event_window(mut self, n: usize) -> Self {
        self.event_window = n;
        self
    }

    /// The open project's `state.db`, read only through `am_store::Reader`.
    pub fn project_db(mut self, path: PathBuf) -> Self {
        self.project_db = Some(path);
        self
    }

    /// The open project's writer (story 3.4): the one handle through which
    /// the Inbox's resolve route records a person's decision and applies it
    /// as `System(engine)`. Every other route reads through `project_db`.
    pub fn project_writer(mut self, writer: am_store::Writer) -> Self {
        self.project_writer = Some(writer);
        self
    }

    /// The check the Inbox's resolve runs before an approve or a return
    /// (story 3.4, review R1): the hash of the snapshot the project's files
    /// give now, compared with the run's pin. Without one, approve and
    /// return are refused (fail closed); reject and dismiss need none.
    pub fn pin_check(mut self, check: Arc<dyn PinCheck>) -> Self {
        self.pin_check = Some(check);
        self
    }

    /// Story 4.33b (AD-15, AD-16, AD-28): am-app's Proposal applier, the
    /// one way the Inbox's UI-class apply, Undo and own-edit routes reach
    /// the config writer. Without one, apply and Undo are refused in words.
    pub fn proposal_applier(mut self, applier: Arc<dyn crate::proposal::ProposalApplier>) -> Self {
        self.proposal_applier = Some(applier);
        self
    }

    /// Story 4.18a (AD-15, AD-16): am-app's config reloader, the one way
    /// the UI-class Reload route takes outside changes in and writes the
    /// approved grant set, and the source of `GET /api/v1/config/hold`.
    /// Without one, both refuse in words.
    pub fn config_reloader(mut self, reloader: Arc<dyn crate::reload::ConfigReloader>) -> Self {
        self.config_reloader = Some(reloader);
        self
    }

    /// Story 5.33 (AD-7, AD-15): am-app's config updater, the one way the
    /// UI-class update route accepts config migrations, and the source of
    /// `GET /api/v1/config/updates`. Without one, both refuse in words.
    pub fn config_updater(mut self, updater: Arc<dyn crate::config_update::ConfigUpdater>) -> Self {
        self.config_updater = Some(updater);
        self
    }

    /// Story 4.11b (AD-15, AD-16, AD-38): am-app's import applier, the one
    /// way the UI-class import apply route writes an import Proposal, and
    /// the source of `GET /api/v1/imports`. Without one, both refuse in
    /// words.
    pub fn import_applier(mut self, applier: Arc<dyn crate::import::ImportApplier>) -> Self {
        self.import_applier = Some(applier);
        self
    }

    /// Epic org-seats-ui story 11 (AD-13, AD-15): am-app's import desk, the
    /// one way the UI-class routes read a zip and show an import for
    /// review. Without one, both refuse in words.
    pub fn import_desk(mut self, desk: Arc<dyn crate::import::ImportDesk>) -> Self {
        self.import_desk = Some(desk);
        self
    }

    /// Story 5.3 (AD-15, AD-16): am-app's seat sheet editor, the one way
    /// the UI-class edit, undo, redo and restore routes write a config
    /// file, and the source of the sheet, History and outside-change reads.
    /// Without one, every such route refuses in words.
    pub fn config_editor(mut self, editor: Arc<dyn crate::config_edit::ConfigEditor>) -> Self {
        self.config_editor = Some(editor);
        self
    }

    /// Story 5.5a (AD-15, AD-17): am-app's Accounts desk, the one way the
    /// UI-class Accounts routes read, add and remove this Mac's Accounts.
    /// It needs no open project. Without one, every such route refuses.
    pub fn accounts_desk(mut self, desk: Arc<dyn crate::accounts::AccountsDesk>) -> Self {
        self.accounts_desk = Some(desk);
        self
    }

    /// Story 5.4 (AD-15, AD-31): am-app's model desk, the one way the
    /// UI-class routes of a seat's model read, set and test it. Without one,
    /// every such route refuses.
    pub fn model_desk(mut self, desk: Arc<dyn crate::models::ModelDesk>) -> Self {
        self.model_desk = Some(desk);
        self
    }

    /// Story 5.9 (AD-15, AD-46): am-app's access desk, the one way the
    /// UI-class routes of a seat's tools, hosts and budget read and change
    /// them. Without one, both routes refuse.
    pub fn access_desk(mut self, desk: Arc<dyn crate::seat_access::AccessDesk>) -> Self {
        self.access_desk = Some(desk);
        self
    }

    /// Story 5.10 (R3, AD-15): am-app's org desk, the one way the UI-class
    /// routes of the org chart's changes read and make them. Without one,
    /// every such route refuses.
    pub fn org_desk(mut self, desk: Arc<dyn crate::org_change::OrgDesk>) -> Self {
        self.org_desk = Some(desk);
        self
    }

    /// Allow another origin (the Tauri origin in desktop builds).
    pub fn allow_origin(mut self, origin: &str) -> Self {
        self.extra_origins.push(origin.to_string());
        self
    }

    /// Story 4.14: what opens the default browser for `POST /api/v1/open`
    /// (without one, the route refuses in words).
    pub fn browser_launcher(mut self, launcher: Arc<dyn crate::open::BrowserLauncher>) -> Self {
        self.browser_launcher = Some(launcher);
        self
    }

    pub fn build(self) -> AppState {
        AppState {
            port: self.port,
            extra_origins: self.extra_origins,
            shared: Arc::new(Shared {
                clock: self.clock.unwrap_or_else(|| Arc::new(SystemClock)),
                pre_open: AtomicBool::new(self.pre_open),
                project_opener: Mutex::new(self.project_opener),
                project_db: Mutex::new(self.project_db),
                project_writer: Mutex::new(self.project_writer),
                pin_check: Mutex::new(self.pin_check),
                proposal_applier: Mutex::new(self.proposal_applier),
                config_reloader: Mutex::new(self.config_reloader),
                config_updater: Mutex::new(self.config_updater),
                import_applier: Mutex::new(self.import_applier),
                import_desk: Mutex::new(self.import_desk),
                config_editor: Mutex::new(self.config_editor),
                accounts_desk: Mutex::new(self.accounts_desk),
                model_desk: Mutex::new(self.model_desk),
                access_desk: Mutex::new(self.access_desk),
                org_desk: Mutex::new(self.org_desk),
                run_driver: Mutex::new(self.run_driver),
                unsaved_stop: Mutex::new(self.unsaved_stop),
                budget_source: Mutex::new(self.budget_source),
                workflow_source: Mutex::new(self.workflow_source),
                source_status: Mutex::new(self.source_status),
                source_desk: Mutex::new(self.source_desk),
                org_source: Mutex::new(self.org_source),
                events: EventLog::new(self.event_window),
                cli_token: CliToken::generate(),
                auth: Mutex::new(Auth::default()),
                confirm: Mutex::new(crate::confirm::Registry::default()),
                approval_tools: self.approval_tools,
                approvals_running: Mutex::new(Vec::new()),
                refusal_log: Mutex::new(crate::guard::RefusalLog::default()),
                browser_launcher: self.browser_launcher,
                last_open: Mutex::new(None),
            }),
        }
    }
}

impl AppState {
    /// The system clock, the default event window, no project.
    pub fn new(port: u16) -> Self {
        AppState::builder(port).build()
    }

    pub fn builder(port: u16) -> AppStateBuilder {
        AppStateBuilder {
            port,
            clock: None,
            event_window: EVENT_WINDOW,
            pre_open: false,
            project_opener: None,
            project_db: None,
            project_writer: None,
            pin_check: None,
            proposal_applier: None,
            config_reloader: None,
            config_updater: None,
            import_applier: None,
            import_desk: None,
            config_editor: None,
            accounts_desk: None,
            model_desk: None,
            access_desk: None,
            org_desk: None,
            run_driver: None,
            unsaved_stop: UnsavedStop::default(),
            budget_source: None,
            workflow_source: None,
            source_status: None,
            source_desk: None,
            org_source: None,
            approval_tools: am_engine::approval::ApprovalTools::shipped(),
            extra_origins: Vec::new(),
            browser_launcher: None,
        }
    }

    /// Allow another origin (the Tauri origin in desktop builds).
    pub fn allow_origin(mut self, origin: &str) -> Self {
        self.extra_origins.push(origin.to_string());
        self
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The session cookie's name, per port, so another localhost service
    /// never receives a cookie it could replay here.
    pub fn cookie_name(&self) -> String {
        format!("am_s_{}", self.port)
    }

    /// Issues a single-use launch code valid for 60 s.
    pub fn issue_launch_code(&self) -> String {
        let code = random_hex(32);
        let now = self.now();
        self.auth().launch_codes.push((code.clone(), now));
        code
    }

    /// Opens the app in the owner's browser, signed in (story 5.1, round 2):
    /// a fresh single-use launch code goes to `launcher` in the URL's
    /// fragment, and nowhere else. When the browser could not be opened the
    /// code was never delivered, so it is taken back (AD-13) and the opener's
    /// reason is returned.
    pub fn open_in_browser(
        &self,
        launcher: &dyn crate::open::BrowserLauncher,
    ) -> Result<(), String> {
        let code = self.issue_launch_code();
        let url = format!("http://127.0.0.1:{}/#code={code}", self.port);
        match launcher.launch(&url) {
            Ok(()) => Ok(()),
            Err(why) => {
                let _ = self.take_launch_code(&code);
                Err(why)
            }
        }
    }

    /// The URL the browser opens: the code travels only in the fragment.
    pub fn launch_url(&self) -> String {
        format!(
            "http://127.0.0.1:{}/#code={}",
            self.port,
            self.issue_launch_code()
        )
    }

    /// This launch's CLI token.
    pub fn cli_token(&self) -> CliToken {
        self.shared.cli_token.clone()
    }

    /// This launch's event log.
    pub fn events(&self) -> EventLog {
        self.shared.events.clone()
    }

    /// Issues a new pairing code (8 base32 characters, single use, valid
    /// 60 s), invalidating any unused one; refused while pairing is locked.
    /// Only the `agentic serve` terminal calls this: no route reaches it.
    pub fn issue_pairing_code(&self) -> Result<PairingCode, PairingLocked> {
        let now = self.now();
        self.auth().pairing.issue(now)
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.shared.clock.now()
    }

    pub(crate) fn project_db(&self) -> Option<PathBuf> {
        held(&self.shared.project_db)
    }

    /// Story 5.16: the served folder's project is not open yet.
    pub(crate) fn is_pre_open(&self) -> bool {
        self.shared.pre_open.load(Ordering::SeqCst)
    }

    /// Story 5.16: the opener, if the server was given one.
    pub(crate) fn project_opener(&self) -> Option<Arc<dyn crate::wizard::ProjectOpener>> {
        held(&self.shared.project_opener)
    }

    /// Story 5.16 (AD-32): installs the project `parts` holds in this
    /// running server, sessions kept, then ends the pre-open state and
    /// publishes one `project.updated`. What belongs to the server and not
    /// to a project (the clock, the CLI token, the browser launcher, the
    /// approval tools) stays as it was built.
    pub fn open_project(&self, parts: AppStateBuilder) {
        let s = &self.shared;
        install(&s.project_db, parts.project_db);
        install(&s.project_writer, parts.project_writer);
        install(&s.pin_check, parts.pin_check);
        install(&s.proposal_applier, parts.proposal_applier);
        install(&s.config_reloader, parts.config_reloader);
        install(&s.config_updater, parts.config_updater);
        install(&s.import_applier, parts.import_applier);
        install(&s.import_desk, parts.import_desk);
        install(&s.config_editor, parts.config_editor);
        install(&s.accounts_desk, parts.accounts_desk);
        install(&s.model_desk, parts.model_desk);
        install(&s.access_desk, parts.access_desk);
        install(&s.org_desk, parts.org_desk);
        install(&s.run_driver, parts.run_driver);
        *s.unsaved_stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = parts.unsaved_stop;
        install(&s.budget_source, parts.budget_source);
        install(&s.workflow_source, parts.workflow_source);
        install(&s.source_status, parts.source_status);
        install(&s.source_desk, parts.source_desk);
        install(&s.org_source, parts.org_source);
        s.pre_open.store(false, Ordering::SeqCst);
        s.events
            .publish(am_api::EVENT_PROJECT_UPDATED, serde_json::json!({}));
    }

    pub(crate) fn project_writer(&self) -> Option<am_store::Writer> {
        self.shared
            .project_writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn run_driver(&self) -> Option<Arc<dyn am_domain::RunDriver>> {
        self.shared
            .run_driver
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 12.32: the hold of a stop that could not be saved.
    pub(crate) fn unsaved_stop(&self) -> UnsavedStop {
        self.shared
            .unsaved_stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 4.14: the browser launcher, if the server was given one.
    pub(crate) fn browser_launcher(&self) -> Option<Arc<dyn crate::open::BrowserLauncher>> {
        self.shared.browser_launcher.clone()
    }

    /// Story 4.14: when the last accepted `agentic open` was.
    pub(crate) fn last_open(&self) -> MutexGuard<'_, Option<Timestamp>> {
        self.shared
            .last_open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn budget_source(&self) -> Option<Arc<dyn BudgetSource>> {
        held(&self.shared.budget_source)
    }

    pub(crate) fn workflow_source(&self) -> Option<Arc<dyn WorkflowSource>> {
        held(&self.shared.workflow_source)
    }

    pub(crate) fn source_status(&self) -> Option<Arc<dyn SourceStatus>> {
        held(&self.shared.source_status)
    }

    pub(crate) fn source_desk(&self) -> Option<Arc<dyn SourceDesk>> {
        held(&self.shared.source_desk)
    }

    pub(crate) fn org_source(&self) -> Option<Arc<dyn OrgSource>> {
        held(&self.shared.org_source)
    }

    pub(crate) fn pin_check(&self) -> Option<Arc<dyn PinCheck>> {
        self.shared
            .pin_check
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 4.33b: the Proposal applier, if the server was given one.
    pub(crate) fn proposal_applier(&self) -> Option<Arc<dyn crate::proposal::ProposalApplier>> {
        self.shared
            .proposal_applier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 4.18a: the config reloader, if the server was given one.
    pub(crate) fn config_reloader(&self) -> Option<Arc<dyn crate::reload::ConfigReloader>> {
        self.shared
            .config_reloader
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 5.33: the config updater, if the server was given one.
    pub(crate) fn config_updater(&self) -> Option<Arc<dyn crate::config_update::ConfigUpdater>> {
        self.shared
            .config_updater
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 4.11b: the import applier, if the server was given one.
    pub(crate) fn import_applier(&self) -> Option<Arc<dyn crate::import::ImportApplier>> {
        self.shared
            .import_applier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Epic org-seats-ui story 11: the import desk, if the server was given
    /// one.
    pub(crate) fn import_desk(&self) -> Option<Arc<dyn crate::import::ImportDesk>> {
        self.shared
            .import_desk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 5.3: the seat sheet editor, if the server was given one.
    pub(crate) fn config_editor(&self) -> Option<Arc<dyn crate::config_edit::ConfigEditor>> {
        self.shared
            .config_editor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 5.5a: the Accounts desk, if the server was given one.
    pub(crate) fn accounts_desk(&self) -> Option<Arc<dyn crate::accounts::AccountsDesk>> {
        self.shared
            .accounts_desk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 5.4: the model desk, if the server was given one.
    pub(crate) fn model_desk(&self) -> Option<Arc<dyn crate::models::ModelDesk>> {
        self.shared
            .model_desk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 5.10: the org desk, if the server was given one.
    pub(crate) fn org_desk(&self) -> Option<Arc<dyn crate::org_change::OrgDesk>> {
        self.shared
            .org_desk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Story 5.9: the access desk, if the server was given one.
    pub(crate) fn access_desk(&self) -> Option<Arc<dyn crate::seat_access::AccessDesk>> {
        self.shared
            .access_desk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Drops the server's handles on the open project's writer and its pin
    /// check (story 3.4), so that once `agentic serve` stops, dropping the
    /// open project releases the store's lock even while a clone of this
    /// state lives on (the pairing-code reader's). A resolve after it
    /// answers `no-project`.
    pub fn release_project_writer(&self) {
        self.shared
            .project_writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.shared
            .pin_check
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Story 4.33b: so does the Proposal applier.
        self.shared
            .proposal_applier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Story 4.18a: so does the config reloader.
        self.shared
            .config_reloader
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Story 5.33: so does the config updater.
        self.shared
            .config_updater
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Story 4.11b: so does the import applier.
        self.shared
            .import_applier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Epic org-seats-ui story 11: so does the import desk.
        self.shared
            .import_desk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Story 5.3: so does the seat sheet editor.
        self.shared
            .config_editor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Story 5.5a: so does the Accounts desk (it reads the project).
        self.shared
            .accounts_desk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Story 5.4: so does the model desk.
        self.shared
            .model_desk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        // Stories 5.9 and 5.10: and the access and org desks.
        install(&self.shared.access_desk, None);
        install(&self.shared.org_desk, None);
        // Story 5.16: so do the opener and the drop folders' status.
        install(&self.shared.project_opener, None);
        install(&self.shared.source_status, None);
        install(&self.shared.source_desk, None);
        // Epic org-seats-ui story 7: and the workflows' source.
        install(&self.shared.workflow_source, None);
        // Story 4.1: the run driver holds a handle on the store too.
        self.shared
            .run_driver
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }

    /// Story 4.8: the tools an approved call runs with.
    pub(crate) fn approval_tools(&self) -> am_engine::approval::ApprovalTools {
        self.shared.approval_tools.clone()
    }

    /// Story 4.8: the approved calls running now (Stop everything cancels
    /// them).
    pub(crate) fn approvals_running(&self) -> MutexGuard<'_, Vec<Arc<crate::approval::Running>>> {
        self.shared
            .approvals_running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Story 4.27: the Host or Origin refusal's log-line budget.
    pub(crate) fn refusal_log(&self) -> MutexGuard<'_, crate::guard::RefusalLog> {
        self.shared
            .refusal_log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Story 4.3: the confirm registry.
    pub(crate) fn confirm(&self) -> MutexGuard<'_, crate::confirm::Registry> {
        self.shared
            .confirm
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn auth(&self) -> MutexGuard<'_, Auth> {
        self.shared
            .auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The Host is exactly `127.0.0.1:<port>` or `localhost:<port>` (one
    /// Host header), and an absolute-form request target, when used, names
    /// one of the two as well (over `http`).
    pub(crate) fn host_ok(&self, headers: &HeaderMap, uri: &Uri) -> bool {
        let mut hosts = headers.get_all(header::HOST).iter();
        let (Some(host), None) = (hosts.next(), hosts.next()) else {
            return false;
        };
        let Ok(host) = host.to_str() else {
            return false;
        };
        if !self.is_own_host(host) {
            return false;
        }
        match uri.authority() {
            None => uri.scheme().is_none(),
            Some(authority) => {
                uri.scheme_str() == Some("http") && self.is_own_host(authority.as_str())
            }
        }
    }

    fn is_own_host(&self, host: &str) -> bool {
        host == format!("127.0.0.1:{}", self.port) || host == format!("localhost:{}", self.port)
    }

    pub(crate) fn origin_allowed(&self, origin: &str) -> bool {
        origin == format!("http://127.0.0.1:{}", self.port)
            || origin == format!("http://localhost:{}", self.port)
            || self.extra_origins.iter().any(|o| o == origin)
    }

    pub(crate) fn token_ok(&self, presented: &str) -> bool {
        self.shared.cli_token.matches(presented)
    }

    /// Story 4.3: the session the request's `am_s_<port>` cookie names, as
    /// its id and its CSRF value.
    pub(crate) fn session_of(&self, headers: &HeaderMap) -> Option<(String, String)> {
        let cookie_name = self.cookie_name();
        let sids: Vec<String> = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|kv| kv.trim().split_once('='))
            .filter(|(k, _)| *k == cookie_name)
            .map(|(_, v)| v.trim().to_string())
            .collect();
        let auth = self.auth();
        for sid in &sids {
            let mut found = None;
            for (id, csrf) in &auth.sessions {
                if ct_eq(id, sid) {
                    found = Some((id.clone(), csrf.clone()));
                }
            }
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// Consumes a launch code: `true` when it was outstanding and fresh. A
    /// failed exchange invalidates every outstanding code (AD-13).
    pub(crate) fn take_launch_code(&self, code: &str) -> bool {
        let now = self.now();
        let mut auth = self.auth();
        let mut hit = None;
        for (i, (c, _)) in auth.launch_codes.iter().enumerate() {
            if ct_eq(c, code) {
                hit = Some(i);
            }
        }
        let valid = match hit {
            Some(i) => {
                let (_, issued) = auth.launch_codes.remove(i);
                within(now, issued, LAUNCH_CODE_TTL)
            }
            None => false,
        };
        if !valid {
            auth.launch_codes.clear();
        }
        valid
    }

    /// Opens a session: (session id, CSRF value), 256 bits each.
    pub(crate) fn open_session(&self) -> (String, String) {
        let sid = random_hex(32);
        let csrf = random_hex(32);
        self.auth().sessions.push((sid.clone(), csrf.clone()));
        (sid, csrf)
    }
}
