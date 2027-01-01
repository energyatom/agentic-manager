//! `agentic serve`: the server's life around am-server (AD-13, AD-32).
//!
//! Story 5.5a moved it here from `main.rs`. What reaches outside the
//! process (the Keychain, the network, the terminal, stdout) comes in as
//! [`ServeParts`]: `main` gives the real ones, and the browser tests' own
//! program in am-e2e gives its own, so both run this same server.
//!
//! Story 5.16 (AD-32): a folder with no `company.yaml` is served too, in
//! the pre-open state, for the first-run wizard. A project's part of the
//! server is therefore built by [`Host::attach`] and set going by
//! [`Host::start`], at the start or when the wizard's create hands the new
//! project over ([`Host::hand_over`]), and ended once, by [`Running::stop`].

use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use am_domain::{ProjectIdentity, SecretStore, Terminal};
use am_server::{AppState, AppStateBuilder};
use am_store::Store;
use tokio::task::JoinHandle;

use crate::access_desk;
use crate::accounts::card;
use crate::cli::{OwnerSide, RunContext, RunEgress};
use crate::locale::SystemLocale;
use crate::model_desk;
use crate::opener::{Folder, FolderOpener};
use crate::runtime::{
    Held, Look, OpenRequest, Opened, Places, PreOpen, Refusal, TerminalPrompt, open_or_hold,
    pre_open,
};

/// What `serve` takes from the program that runs it.
pub struct ServeParts {
    pub owner: OwnerSide,
    /// Where Account keys are kept.
    pub secrets: Arc<dyn SecretStore>,
    /// Builds each egress client: the runs', local discovery's and the new
    /// key check's.
    pub egress: RunEgress,
    pub output: ServeOutput,
    pub extend: ExtendProject,
    /// This Mac's region settings, for the first-run wizard (story 5.16).
    pub locale: fn() -> SystemLocale,
}

/// What the program adds to an open project's server, given its folder and
/// store. `agentic` adds the one port that only its `main` may name.
pub type ExtendProject = fn(AppStateBuilder, &Places, &Path, &Store) -> AppStateBuilder;

/// Where `serve` prints. `agentic` passes every line and byte through the
/// redaction layer (story 2.5, AD-17).
#[derive(Clone, Copy)]
pub struct ServeOutput {
    /// A line to stdout.
    pub say: fn(&str),
    /// A line to stderr.
    pub warn: fn(&str),
    /// Stdout, for the pairing codes and the drop folders' lines.
    pub stdout: fn() -> Box<dyn Write + Send>,
}

struct Args<'a>(&'a [String]);

impl Args<'_> {
    fn flag(&self, name: &str) -> bool {
        self.0.iter().any(|a| a == name)
    }
    fn value(&self, name: &str) -> Option<String> {
        self.0
            .iter()
            .position(|a| a == name)
            .and_then(|i| self.0.get(i + 1))
            .cloned()
    }
}

/// Story 3.19: the usage says when Enter works and how to run serve in the
/// background without it ever reading the terminal.
const SERVE_USAGE: &str = "usage: agentic serve [--project <path> [--confirm-move] [--take-over]] [--port N] [--no-browser]
  Unless --no-browser, it opens the app in your default browser, already signed in.
  With agentic serve in the foreground of a terminal, press Enter there for a new pairing code.
  To run it in the background, start it as `agentic serve < /dev/null &`: it then never reads the terminal.";

// ------------------------------------------------------------- the project

/// What a project's part of the server is built from: the program's parts,
/// for the life of the process.
pub(crate) struct Host {
    places: Places,
    identity: Arc<dyn ProjectIdentity>,
    /// The run driver takes it; it never asks it anything.
    terminal: Mutex<Option<Box<dyn Terminal>>>,
    secrets: Arc<dyn SecretStore>,
    egress: RunEgress,
    pub(crate) output: ServeOutput,
    extend: ExtendProject,
    pub(crate) locale: fn() -> SystemLocale,
    port: u16,
}

/// What a built project needs besides the server's state.
struct Engines {
    egress: am_net::NetEgress,
    schedules: am_engine::scheduler::ScheduleLoop,
    sources: crate::web_sources::ProjectSources,
}

/// An open project and everything that runs on it. [`Running::stop`] ends
/// it in order.
pub(crate) struct Running {
    /// The project's folder, canonicalised.
    pub(crate) root: PathBuf,
    watcher: JoinHandle<()>,
    drop_stop: tokio_util::sync::CancellationToken,
    drop_watch: JoinHandle<()>,
    schedules: JoinHandle<()>,
    sources: crate::web_sources::ProjectSources,
    egress: am_net::NetEgress,
    pub(crate) opened: Opened,
}

impl Running {
    /// Ends what runs on the project, gives up every handle on its store and
    /// closes it: the marker is removed, then the store's lock released.
    async fn stop(self, state: &AppState) {
        self.watcher.abort();
        // Story 4.32: the drop-folder watch ends (a running load finishes)
        // before the project is dropped.
        self.drop_stop.cancel();
        let _ = self.drop_watch.await;
        // Story 4.1: the loop (and with it its store handle and driver) ends
        // before the project is dropped, and (story 12.26) before the loads:
        // a fire that finds them closed would be recorded as skipped.
        self.schedules.abort();
        let _ = self.schedules.await;
        // Story 12.1: then the loads a person or a schedule started, which
        // hold the store.
        self.sources.close().await;
        drop(self.sources);
        // The client and the server's state hold handles on the store's
        // writer (the Inbox's resolve and the pin check, story 3.4): dropped
        // first.
        state.release_project_writer();
        drop(self.egress);
        crate::runtime::clear_serve_port(&self.opened.layout);
        let unsaved = self.opened.store.unsaved_stop();
        drop(self.opened);
        // Story 12.42 (DR-621): the writer's last try failed too. The log
        // writes an error to the error output as well.
        if let Some(left) = crate::stop_hold::left(&unsaved) {
            tracing::error!("The server has ended. {left}");
        }
    }
}

impl Host {
    /// Story 5.5a (AD-15): this Mac's Accounts, added and removed by a person
    /// through the UI-class routes only, with or without a project.
    fn accounts(&self, project: Option<card::ProjectReads>) -> Arc<dyn am_server::AccountsDesk> {
        let (make, keychain) = (self.egress.clone(), self.secrets.clone());
        card::desk(card::CardParts {
            places: self.places.clone(),
            identity: self.identity.clone(),
            secrets: self.secrets.clone(),
            egress: Arc::new(move |directory, audit| make(directory, keychain.clone(), audit)),
            check_egress: self.egress.clone(),
            project,
        })
    }

    /// The open project `o` at `root`, as the Accounts' desk takes it.
    fn project_reads(&self, o: &Opened, root: &Path) -> card::ProjectReads {
        // Story 5.5b (AD-15 *Migrate while the project is open*): after a
        // move, a fresh hold decides the Inbox notice, as after a Reload;
        // every start reads the config afresh.
        let store = Arc::new(o.store.handle());
        let reloader =
            crate::grant_hold::reloader(&self.places, root, store.clone(), &o.project_id);
        card::ProjectReads {
            root: root.to_path_buf(),
            layout: o.layout.clone(),
            project_id: o.project_id,
            store: o.store.handle(),
            writer: card::project_writer(root, &o.store),
            after_migrate: Arc::new(move || {
                crate::grant_hold::settle_hold_notice(
                    reloader.as_ref(),
                    &store,
                    crate::runtime::owner(),
                );
            }),
        }
    }

    /// Builds the server's part of the project `opened` at `project` into
    /// `builder`, and records the port in its runtime folder. In words why
    /// not; then the port record is gone again.
    fn attach(
        &self,
        builder: AppStateBuilder,
        opened: &Opened,
        project: &Path,
    ) -> Result<(AppStateBuilder, Engines), String> {
        crate::runtime::record_serve_port(&opened.layout, self.port).map_err(|e| e.to_string())?;
        let built = self.build(builder, opened, project);
        if built.is_err() {
            crate::runtime::clear_serve_port(&opened.layout);
        }
        built
    }

    fn build(
        &self,
        builder: AppStateBuilder,
        o: &Opened,
        project: &Path,
    ) -> Result<(AppStateBuilder, Engines), String> {
        let root = canonical(project);
        let places = &self.places;
        // The project's egress client, handed the port too. Its blocks go to
        // the project's audit log.
        let directory = crate::egress::ProjectDirectory::open(project, places)
            .map_err(|e| format!("cannot read the project's network allow-lists: {e}"))?;
        let egress = am_net::NetEgress::new(
            Arc::new(directory),
            self.secrets.clone(),
            Arc::new(crate::egress::StoreAuditSink::new(o.store.writer())),
        );
        egress.set_own_port(self.port);
        let terminal = self
            .terminal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or("this server opened a project already")?;
        let store = Arc::new(o.store.handle());
        // Story 5.3 (AD-15, AD-16): the seat sheet's edit, undo, redo and
        // restore, and story 5.4's (R4, AD-31) model picker, pick and test
        // over the same editor; through the UI-class routes only.
        let editor = crate::config_edit::open_on_this_mac(places, &root, &o.store);
        let (make, keychain) = (self.egress.clone(), self.secrets.clone());
        // Story 12.32 (DR-586): one hold for a stop that could not be saved,
        // whoever took it, asked by all that starts work by itself and (story
        // 12.40) by the Inbox's Approve once and a paid test of a model. It is
        // the store's, whose writer sets it too and drops events while it
        // holds (story 12.39): never one made here.
        let unsaved = o.store.unsaved_stop();
        let builder = builder
            .accounts_desk(self.accounts(Some(self.project_reads(o, &root))))
            .config_editor(editor.clone())
            .model_desk(model_desk::desk(model_desk::ModelDeskParts {
                places: places.clone(),
                root: root.clone(),
                store: store.clone(),
                secrets: self.secrets.clone(),
                egress: Arc::new(move |directory, audit| make(directory, keychain.clone(), audit)),
                editor: editor.clone(),
                unsaved: unsaved.clone(),
            }))
            // Story 5.9 (AD-15, AD-46): what a seat has and can touch.
            .access_desk(access_desk::desk(access_desk::AccessDeskParts {
                places: places.clone(),
                root: root.clone(),
                store: store.clone(),
                editor: editor.clone(),
            }))
            // Story 5.10 (R3, AD-15): the org chart's changes.
            .org_desk(crate::org_desk::desk(crate::org_desk::OrgDeskParts {
                root: root.clone(),
                editor,
            }));
        // Story 4.1 (AD-8, AD-18, AD-19, AD-20): the project's run driver (the
        // run start route and the scheduler loop start runs through it) and
        // its scheduler loop, which takes `agentic stop`'s request for this
        // process.
        let clock = crate::cli::system_clock();
        // The owner's side as every command takes it; the driver never asks
        // its terminal anything.
        let runs = crate::serve_driver::ServeDriver::holding(
            RunContext {
                places: places.clone(),
                identity: self.identity.clone(),
                terminal,
                providers: crate::cli::wired_providers_with_keys(
                    self.egress.clone(),
                    self.secrets.clone(),
                ),
                clock: clock.clone(),
                limits: am_engine::limits::ExecLimits::new(),
                raw_stream: None,
            },
            root.clone(),
            store.clone(),
            unsaved.clone(),
        );
        // Story 12.1 (AD-39): the project's Sources; story 12.26: a fire of
        // a Source's schedule starts its load through the same driver.
        let sources = crate::web_sources::ProjectSources::new(
            places.clone(),
            root.clone(),
            Arc::new(o.store.handle()),
            self.egress.clone(),
        )
        .holding(unsaved.clone());
        let driver: Arc<dyn am_domain::RunDriver> = Arc::new(
            crate::schedule_driver::ScheduleDriver::new(runs, sources.clone()),
        );
        let say = self.output.say;
        // Story 4.4 (R6, AD-20): a restart with Stop everything set stays
        // stopped, and says so.
        if let Ok(Some(flag)) = store.reader().and_then(|r| r.global_stop()) {
            say(&format!(
                "agentic: everything is stopped (Stop everything since {}): this server starts nothing on its own until `agentic stop --release`; a run you start yourself runs, only that run",
                flag.set_at
            ));
        }
        let stop = am_store::lock_holder(&o.layout)
            .filter(|h| h.pid == std::process::id())
            .map(|h| am_engine::scheduler::StopWatch {
                layout: o.layout.clone(),
                pid: h.pid,
                started_at: h.started_at,
                // Story 4.4: a taken stop request (owner-only, fresh,
                // single-use, naming this process) is the owner's.
                owner: am_domain::Actor::Human {
                    person: "owner".into(),
                    hat: "Owner".into(),
                },
            });
        let schedules = am_engine::scheduler::ScheduleLoop::new(am_engine::scheduler::LoopParts {
            clock,
            store,
            driver: driver.clone(),
            config: crate::schedules::config_source(root.clone()),
            stop,
            project: root.clone(),
        })
        .holding(unsaved.clone());
        let builder = builder.unsaved_stop(unsaved);
        // Story 4.18a (AD-15, AD-16): a person takes outside config changes
        // in through the UI-class Reload route; the hold is said here, at
        // startup, beside the stop line.
        let reloader =
            crate::grant_hold::reloader(places, project, Arc::new(o.store.handle()), &o.project_id);
        // Story 4.18c: the Inbox says why too (one open notice).
        crate::grant_hold::announce_hold(reloader.as_ref(), &o.store, &mut |line| say(line));
        // Story 12.49: how many stored model names are shaped as a key.
        crate::stored_keys::announce(&o.store, &mut |line| say(line));
        // Story 12.1 (AD-39): the loads a process that is gone left running
        // end here, before the drop folders' watch, a schedule or a person
        // can start one.
        if let Err(e) = am_engine::sources::end_interrupted_loads(&o.store) {
            say(&format!(
                "agentic: the loads the last process left running could not be ended: {e}"
            ));
        }
        // DR-058 (AD-30): the other projects this Mac has opened.
        let recent = crate::cli::other_recorded_roots(places, project);
        let builder = (self.extend)(builder.run_driver(driver), places, project, &o.store)
            // Story 5.33 (AD-7, AD-15): a person updates the config files
            // from an earlier version, through the UI-class route only.
            .config_updater(crate::config_update::updater(
                project,
                &o.store,
                reloader.clone(),
                recent.clone(),
            ))
            .config_reloader(reloader)
            // Story 3.4: the Inbox's resolve records a person's decision and
            // applies it through the project's one writer, and runs `agentic
            // gate`'s check 5 before an approve or a return (review R1).
            .project_db(o.layout.state_db())
            .project_writer(o.store.writer())
            .pin_check(crate::serving::pin_check(places, project, &o.store))
            // Story 4.11b (AD-15, AD-16, AD-38): a person's apply of an
            // import Proposal, through the UI-class route only.
            .import_applier(crate::import_apply::applier(
                project,
                &o.store,
                o.layout.knowledge_dir(),
                recent.clone(),
            ))
            // Epic org-seats-ui story 11 (AD-13, AD-38): a zip opened in the
            // app, read by the isolated parser alone.
            .import_desk(Arc::new(crate::import_desk::desk(
                project, &o.store, places,
            )))
            // Story 4.2 (AD-9): the caps the budgets route shows, from the
            // project's current config.
            .budget_source(Arc::new(crate::budgets::ProjectBudgets::new(
                project.to_path_buf(),
                crate::cli::system_clock(),
            )))
            // Epic org-seats-ui story 7: the Workflows list's estimates.
            .workflow_source(Arc::new(crate::workflows::ProjectWorkflows::new(
                places.clone(),
                root.clone(),
                Arc::new(o.store.handle()),
                crate::cli::system_clock(),
            )))
            // Story 5.1 (AD-14): the company name and teams the app shell's
            // Org route lists, from the project's current config.
            .org_source(Arc::new(crate::org::ProjectOrg::new(project.to_path_buf())))
            // Story 4.32 (AD-39): each Local Repository Source's drop folder.
            .source_status(Arc::new(crate::sources::ProjectSourceStatus::new(
                places.clone(),
                root,
                o.layout.clone(),
                o.store.handle(),
            )))
            .source_desk(Arc::new(sources.clone()));
        Ok((
            builder,
            Engines {
                egress,
                schedules,
                sources,
            },
        ))
    }

    /// Sets going what runs on the project `opened`, whose part is in
    /// `state`. Called within the async runtime.
    fn start(&self, state: &AppState, opened: Opened, project: &Path, engines: Engines) -> Running {
        let root = canonical(project);
        // Run status changes (also from `agentic run` in another process)
        // become events, once a second.
        let watcher = am_server::watch_runs(state, Duration::from_secs(1));
        // Story 4.32 (AD-39): each Local Repository Source's drop folder is
        // watched, and a waiting file is loaded as the app's load.
        let drop_stop = tokio_util::sync::CancellationToken::new();
        let stdout = self.output.stdout;
        let drop_watch = tokio::spawn(crate::drop_watch::serve_watch(
            self.places.clone(),
            root.clone(),
            opened.layout.clone(),
            opened.store.handle(),
            engines.schedules.unsaved_stop(),
            Arc::new(move |line: &str| {
                let _ = writeln!(stdout(), "{line}");
            }),
            drop_stop.clone(),
        ));
        Running {
            root,
            watcher,
            drop_stop,
            drop_watch,
            schedules: am_server::run_schedules(engines.schedules),
            sources: engines.sources,
            egress: engines.egress,
            opened,
        }
    }

    pub(crate) fn identity(&self) -> &dyn ProjectIdentity {
        self.identity.as_ref()
    }

    /// Story 5.16 (AD-32): opens the project the wizard just created, or a
    /// person's decision just opened (story 5.19), in the running server, as a start on it would: the holder's mark, the
    /// owner-only check, its port record and its parts, then its loops. In
    /// words why not; `opened` is closed then.
    pub(crate) fn hand_over(
        &self,
        state: &AppState,
        opened: Opened,
        project: &Path,
    ) -> Result<Running, String> {
        let _ = am_store::mark_holder(&opened.layout, am_store::HolderRole::Serve);
        self.report(&opened, &project.display().to_string());
        crate::serving::owner_only_at_start(&self.places, Some(&opened.layout))
            .map_err(|e| e.to_string())?;
        let (parts, engines) = self.attach(AppState::builder(self.port), &opened, project)?;
        state.open_project(parts);
        self.self_test();
        Ok(self.start(state, opened, project, engines))
    }

    /// Story 4.16 (AD-13): the sandbox self-test, in a task of its own; when
    /// the parser cannot be isolated, the Doctor lines on stderr. Nothing
    /// here extracts (story 4.7 builds each Extractor through
    /// `crate::extract::isolated_command`, which runs it again).
    fn self_test(&self) {
        let (app_data, warn) = (self.places.app_data.clone(), self.output.warn);
        tokio::spawn(async move {
            let isolation = crate::extract::self_test_current(&app_data).await;
            if isolation != crate::extract::Isolation::Isolated {
                for line in isolation.doctor_lines() {
                    warn(&format!("agentic: {line}"));
                }
            }
        });
    }

    fn report(&self, opened: &Opened, project: &str) {
        for line in &opened.lines {
            (self.output.say)(&format!("agentic: project {project}: {line}"));
        }
    }
}

/// The folder `serve` was given, before the server is up.
enum Served {
    Project(Opened),
    /// Story 5.16: no `company.yaml` in it yet.
    Waiting(PreOpen),
    /// Story 5.19: its project stays closed; the page says why, and a person
    /// decides there when a decision settles it.
    Held(Box<Held>),
}

/// The server's line on a folder whose project stays closed.
pub(crate) fn closed_line(held: &Held) -> String {
    format!(
        "agentic: the project {} stays closed: {}. The app's page shows it",
        held.root().display(),
        held.words()
    )
}

/// Holds the folder of `req` for the wizard when it has no `company.yaml`,
/// and opens its project otherwise, or holds it closed for the page.
fn open_folder(
    places: &Places,
    identity: &dyn ProjectIdentity,
    req: &OpenRequest,
) -> Result<Served, Refusal> {
    let no_company = req.root.is_dir()
        && matches!(
            am_config::read_company(&req.root),
            Err(am_config::CompanyRefusal::Empty | am_config::CompanyRefusal::NoCompanyYaml)
        );
    if no_company {
        return pre_open(places, identity, &req.root).map(Served::Waiting);
    }
    Ok(
        match open_or_hold(places, identity, req, &mut TerminalPrompt)? {
            Look::Open(opened) => Served::Project(*opened),
            Look::Held(held) => Served::Held(held),
        },
    )
}

// ------------------------------------------------------------- the server

/// `agentic serve` with the words after it: with a project, resolves and
/// opens it (AD-32, story 1.13: the runtime folder outside the project, the
/// marker, the store and the config writer), prints the report and holds it
/// for the server's life. Returns the exit code; the open project is dropped
/// (marker removed, then the store's lock released) before it returns.
pub async fn serve(args: &[String], parts: ServeParts) -> i32 {
    let args = &Args(args);
    let ServeParts {
        owner: OwnerSide {
            places,
            identity,
            terminal,
        },
        secrets,
        egress,
        output,
        extend,
        locale,
    } = parts;
    let ServeOutput { say, warn, stdout } = output;
    let project = args.value("--project");
    if args.flag("--project") && project.as_deref().is_none_or(|p| p.starts_with("--")) {
        warn(SERVE_USAGE);
        warn("agentic: --project needs the project folder");
        return 2;
    }
    if project.is_none() && (args.flag("--confirm-move") || args.flag("--take-over")) {
        warn(SERVE_USAGE);
        warn("agentic: --confirm-move and --take-over need --project");
        return 2;
    }
    // Installed before the project opens (see `stop_signal`).
    let stop = stop_signal();
    let mut served = None;
    if let Some(p) = &project {
        let req = OpenRequest {
            root: PathBuf::from(p),
            confirm_move: args.flag("--confirm-move"),
            take_over: args.flag("--take-over"),
        };
        match open_folder(&places, identity.as_ref(), &req) {
            Ok(s) => served = Some((s, PathBuf::from(p))),
            Err(e) => {
                warn(&format!("agentic: cannot open the project {p}: {e}"));
                return 1;
            }
        }
    }
    let layout = match &served {
        Some((Served::Project(o), _)) => Some(&o.layout),
        _ => None,
    };
    if let Some(layout) = layout {
        // Story 3.11 review R3: the lock record names the server at once,
        // so `agentic stop` never signals it (its start and end included).
        let _ = am_store::mark_holder(layout, am_store::HolderRole::Serve);
    }
    // Owner-only at start (story 3.2, AD-13): the app data dir, its
    // `serving` folder and the open project's runtime folder are 0700 and
    // every file in them 0600, or the server does not start. The person's
    // own files in a drop folder or its archive are made owner-only on the
    // way, and a move a crash cut in half is finished (12.33, 12.34).
    let owner_only = crate::serving::owner_only_at_start(&places, layout);
    match &served {
        Some((Served::Project(o), p)) => {
            for line in &o.lines {
                say(&format!("agentic: project {}: {line}", p.display()));
            }
        }
        Some((Served::Waiting(_), p)) => say(&format!(
            "agentic: {} holds no company yet; the app's page sets one up",
            p.display()
        )),
        Some((Served::Held(held), _)) => warn(&closed_line(held)),
        None => {}
    }
    if let Err(e) = owner_only {
        warn(&format!("agentic: {e}"));
        return 1;
    }
    let app_data = places.app_data.clone();
    // What a crashed server left (dead pids' port records and CLI token
    // files) is pruned before this one records its own (review P3).
    let _ = crate::runtime::serving_ports(&app_data);
    let port: u16 = args
        .value("--port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    let (listener, port) = match am_server::bind(port).await {
        Ok(b) => b,
        Err(e) => {
            warn(&format!("agentic: cannot bind 127.0.0.1: {e}"));
            return 1;
        }
    };
    // The bound port, recorded owner-only while we serve (removed at exit):
    // in the user-level folder of running servers, with or without a
    // project, and in the project's runtime folder. Every egress directory,
    // `agentic accounts test`'s included, refuses every recorded port to
    // Accounts and MCP servers (AD-12).
    if let Err(e) = crate::runtime::record_serving(&app_data, port) {
        warn(&format!("agentic: {e}"));
        return 1;
    }
    let host = Arc::new(Host {
        places: places.clone(),
        identity,
        terminal: Mutex::new(Some(terminal)),
        secrets,
        egress,
        output,
        extend,
        locale,
        port,
    });
    // Story 4.14 (AD-13, AD-47): `agentic open` asks this server to open
    // the browser itself, through the OS adapter.
    let mut builder = AppState::builder(port)
        .browser_launcher(
            Arc::new(crate::open_cli::SystemBrowser) as Arc<dyn am_server::BrowserLauncher>
        )
        .accounts_desk(host.accounts(None));
    let mut project = None;
    let mut opener = None;
    let waiting = matches!(served, Some((Served::Waiting(_) | Served::Held(_), _)));
    if let Some((folder, path)) = served {
        let folder = match folder {
            Served::Waiting(held) => {
                builder = builder.pre_open(true);
                Folder::PreOpen(Box::new(held))
            }
            Served::Held(held) => {
                builder = builder.pre_open(true);
                Folder::Held(held)
            }
            Served::Project(opened) => match host.attach(builder, &opened, &path) {
                Ok((with_project, engines)) => {
                    builder = with_project;
                    project = Some((opened, path, engines));
                    Folder::Closed
                }
                Err(e) => {
                    warn(&format!("agentic: {e}"));
                    crate::runtime::clear_serving(&app_data);
                    return 1;
                }
            },
        };
        let this = Arc::new(FolderOpener::new(host.clone(), folder));
        builder = builder.project_opener(this.clone());
        opener = Some(this);
    }
    let state = builder.build();
    // The per-launch CLI token (AD-13, AD-15): owner-only, beside the port
    // record, removed at exit. Its value is never printed, only its place.
    let pid = std::process::id();
    let token_file = match crate::serving::write_cli_token(&places, pid, &state.cli_token()) {
        Ok(path) => path,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            if let Some((o, _, _)) = &project {
                crate::runtime::clear_serve_port(&o.layout);
            }
            crate::runtime::clear_serving(&app_data);
            return 1;
        }
    };
    // The URL without any code: the launch code goes only to the browser,
    // in the fragment, never to stdout (AD-13).
    say(&format!("agentic: serving on http://127.0.0.1:{port}"));
    say(&format!(
        "agentic: the CLI token for this launch is in {} (owner-only; removed at exit)",
        token_file.display()
    ));
    // Beside serving. A folder waiting for its company, or for a decision,
    // starts no child process (AD-32): there it runs at the hand-over.
    if !waiting {
        host.self_test();
    }
    // The pairing code, on this terminal only. Story 4.14, review round 1
    // (M1): never into a file (the LaunchAgent's service.log): a code is
    // never logged; that start says how to sign in instead.
    if crate::serving::stdout_is_a_file() {
        say(
            "agentic: no pairing code is written to a file; sign in with `agentic open`, or run `agentic serve` on a terminal for a pairing code",
        );
    } else {
        let _ = am_server::print_pairing_code(&state, &mut stdout());
    }
    // Enter prints a new one, read only when stdin is a terminal (review
    // P9): with stdin redirected (a service, `< /dev/null`, a test) nothing
    // reads it. The Enter key works with serve in the foreground. Off macOS
    // the foreground check is not supported yet (AD-47): no Enter reader
    // and no Enter line there (story 3.19, review P2).
    let enter_for_codes = cfg!(target_os = "macos")
        && crate::serving::stdin_reads_the_owner()
        && !crate::serving::stdout_is_a_file();
    if enter_for_codes {
        say(
            "agentic: press Enter here for a new pairing code (with agentic serve in the foreground)",
        );
    }
    {
        // Story 4.14: through the same adapter as `agentic open`. Story 5.1,
        // round 2 (owner check): the owner is told what happened, and what to
        // do when no browser opened; the launch code never leaves the
        // adapter's URL fragment.
        let outcome = crate::open_cli::open_app_for_serve(
            &crate::open_cli::SystemBrowser,
            &state,
            args.flag("--no-browser"),
        );
        let failed = matches!(outcome, crate::open_cli::ServeBrowser::Failed(_));
        for line in outcome.lines(port) {
            if failed {
                warn(&line);
            } else {
                say(&line);
            }
        }
    }
    if enter_for_codes {
        // Enter in this terminal prints a fresh pairing code (and
        // invalidates the unused one). Story 3.19: it reads only while serve
        // is the terminal's foreground job, asked before each read; in the
        // background it re-checks without touching stdin (1 s, backing off
        // to 10 s), so job control never stops a backgrounded serve
        // (SIGTTIN) and no code is issued there. The thread ends at the end
        // of input or once stdin is no longer a terminal.
        let state = state.clone();
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            let mut input = crate::serving::ForegroundInput::new(
                stdin.lock(),
                Box::new(crate::serving::serve_is_foreground),
                Box::new(crate::serving::stdin_reads_the_owner),
                Box::new(std::thread::sleep),
            );
            let _ = am_server::pairing_terminal(&state, &mut input, &mut stdout());
        });
    }
    if let (Some(opener), Some((opened, path, engines))) = (&opener, project) {
        let running = host.start(&state, opened, &path, engines);
        opener.replace(Folder::Open(Box::new(running)));
    }
    // The state holds the project's writer, released when the project stops.
    let held = state.clone();
    let code = match am_server::serve(listener, state, stop).await {
        Ok(()) => 0,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            1
        }
    };
    // Off the executor: a create under way is waited for, then closed.
    let folder = match opener {
        Some(o) => tokio::task::spawn_blocking(move || o.replace(Folder::Closed))
            .await
            .unwrap_or(Folder::Closed),
        None => Folder::Closed,
    };
    if let Folder::Open(running) = folder {
        running.stop(&held).await;
    } else {
        // The marker goes, then the pre-open lock.
        held.release_project_writer();
        drop(folder);
    }
    drop(held);
    crate::serving::clear_cli_token(&places, pid);
    crate::runtime::clear_serving(&app_data);
    code
}

fn canonical(project: &Path) -> PathBuf {
    project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf())
}

/// Resolves on Ctrl-C (SIGINT), SIGTERM or SIGHUP: a clean close. On macOS a
/// Ctrl-C after that only says the stop is under way (DR-250).
/// The stop signals, installed when this is called, not when the returned
/// future is first polled: `serve` calls it before the project opens, so a
/// SIGINT, SIGTERM or SIGHUP that arrives after the marker is written but
/// before the server runs still ends in a clean stop that removes the marker
/// (AD-32), instead of the default action killing the process.
fn stop_signal() -> Pin<Box<dyn Future<Output = ()> + Send>> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let (Ok(mut int), Ok(mut term), Ok(mut hup)) = (
            signal(SignalKind::interrupt()),
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        ) {
            return Box::pin(async move {
                tokio::select! {
                    _ = int.recv() => {}
                    _ = term.recv() => {}
                    _ = hup.recv() => {}
                }
                #[cfg(target_os = "macos")]
                tokio::spawn(crate::stop_watch::say_on_repeat(int));
            });
        }
    }
    Box::pin(async {
        let _ = tokio::signal::ctrl_c().await;
    })
}

/// Story 12.41 (test-support only, never in the binary): an open project's
/// scheduler and Sources as `serve` wires them, for a test that asks each
/// part by itself. In a running server the scheduler answers for the others.
#[cfg(feature = "test-support")]
pub mod testing {
    use super::*;

    pub struct Attached {
        /// It starts a due fire through the run driver or the Sources.
        pub schedules: am_engine::scheduler::ScheduleLoop,
        pub sources: crate::web_sources::ProjectSources,
    }

    /// `opened`, at `root`, attached by the server's own code.
    pub fn attach(parts: ServeParts, opened: &Opened, root: &Path) -> Result<Attached, String> {
        const PORT: u16 = 1;
        let host = Host {
            places: parts.owner.places,
            identity: parts.owner.identity,
            terminal: Mutex::new(Some(parts.owner.terminal)),
            secrets: parts.secrets,
            egress: parts.egress,
            output: parts.output,
            extend: parts.extend,
            locale: parts.locale,
            port: PORT,
        };
        let (_, engines) = host.attach(AppState::builder(PORT), opened, root)?;
        Ok(Attached {
            schedules: engines.schedules,
            sources: engines.sources,
        })
    }
}
