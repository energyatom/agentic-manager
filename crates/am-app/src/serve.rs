//! `agentic serve`: the server's life around am-server (AD-13, AD-32).
//!
//! Story 5.5a moved it here from `main.rs`. What reaches outside the
//! process (the Keychain, the network, the terminal, stdout) comes in as
//! [`ServeParts`]: `main` gives the real ones, and the browser tests' own
//! program in am-e2e gives its own, so both run this same server.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use am_domain::SecretStore;
use am_server::AppStateBuilder;
use am_store::Store;

use crate::accounts::card;
use crate::cli::{OwnerSide, RunContext, RunEgress};
use crate::model_desk;
use crate::runtime::{OpenRequest, Opened, Places, Refusal, TerminalPrompt, open_project};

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
        egress: make_egress,
        output: ServeOutput { say, warn, stdout },
        extend,
    } = parts;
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
    let open = |p: &str| -> Result<Opened, Refusal> {
        let req = OpenRequest {
            root: PathBuf::from(p),
            confirm_move: args.flag("--confirm-move"),
            take_over: args.flag("--take-over"),
        };
        open_project(&places, identity.as_ref(), &req, &mut TerminalPrompt)
    };
    let opened = match &project {
        None => None,
        Some(p) => match open(p) {
            Ok(o) => Some(o),
            Err(e) => {
                warn(&format!("agentic: cannot open the project {p}: {e}"));
                return 1;
            }
        },
    };
    if let Some(o) = &opened {
        // Story 3.11 review R3: the lock record names the server at once,
        // so `agentic stop` never signals it (its start and end included).
        let _ = am_store::mark_holder(&o.layout, am_store::HolderRole::Serve);
    }
    if let (Some(o), Some(p)) = (&opened, &project) {
        for line in &o.lines {
            say(&format!("agentic: project {p}: {line}"));
        }
    }
    // Owner-only at start (story 3.2, AD-13): the app data dir, its
    // `serving` folder and the open project's runtime folder are 0700 and
    // every file in them 0600, or the server does not start.
    if let Err(e) = crate::serving::owner_only_at_start(&places, opened.as_ref().map(|o| &o.layout))
    {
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
    if let Some(o) = &opened
        && let Err(e) = crate::runtime::record_serve_port(&o.layout, port)
    {
        warn(&format!("agentic: {e}"));
        crate::runtime::clear_serving(&app_data);
        return 1;
    }
    // The project's egress client, handed the port too. Its blocks go to the
    // project's audit log.
    let egress = match (&opened, &project) {
        (Some(o), Some(p)) => {
            match crate::egress::ProjectDirectory::open(&PathBuf::from(p), &places) {
                Ok(directory) => {
                    let egress = am_net::NetEgress::new(
                        Arc::new(directory),
                        secrets.clone(),
                        Arc::new(crate::egress::StoreAuditSink::new(o.store.writer())),
                    );
                    egress.set_own_port(port);
                    Some(egress)
                }
                Err(e) => {
                    warn(&format!(
                        "agentic: cannot read the project's network allow-lists: {e}"
                    ));
                    crate::runtime::clear_serve_port(&o.layout);
                    crate::runtime::clear_serving(&app_data);
                    return 1;
                }
            }
        }
        _ => None,
    };
    // Story 5.5a (AD-15): this Mac's Accounts, added and removed by a person
    // through the UI-class routes only, with or without a project.
    let desk = {
        let (make, keychain) = (make_egress.clone(), secrets.clone());
        card::desk(card::CardParts {
            places: places.clone(),
            identity: identity.clone(),
            secrets: secrets.clone(),
            egress: Arc::new(move |directory, audit| make(directory, keychain.clone(), audit)),
            check_egress: make_egress.clone(),
            project: opened.as_ref().zip(project.as_ref()).map(|(o, p)| {
                // Story 5.5b (AD-15 *Migrate while the project is open*):
                // after a move, a fresh hold decides the Inbox notice, as
                // after a Reload; every start reads the config afresh.
                let store = Arc::new(o.store.handle());
                let reloader = crate::grant_hold::reloader(
                    &places,
                    &canonical(p),
                    store.clone(),
                    &o.project_id,
                );
                card::ProjectReads {
                    root: canonical(p),
                    layout: o.layout.clone(),
                    project_id: o.project_id,
                    store: o.store.handle(),
                    writer: card::project_writer(&canonical(p), &o.store),
                    after_migrate: Arc::new(move || {
                        crate::grant_hold::settle_hold_notice(
                            reloader.as_ref(),
                            &store,
                            crate::runtime::owner(),
                        );
                    }),
                }
            }),
        })
    };
    // Story 4.14 (AD-13, AD-47): `agentic open` asks this server to open
    // the browser itself, through the OS adapter.
    let mut builder = am_server::AppState::builder(port)
        .browser_launcher(
            Arc::new(crate::open_cli::SystemBrowser) as Arc<dyn am_server::BrowserLauncher>
        )
        .accounts_desk(desk);
    // Story 4.1 (AD-8, AD-18, AD-19, AD-20): the project's run driver (the
    // run start route and the scheduler loop start runs through it) and its
    // scheduler loop, which takes `agentic stop`'s request for this process.
    let mut schedules = None;
    if let (Some(o), Some(p)) = (&opened, &project) {
        let root = canonical(p);
        let store = Arc::new(o.store.handle());
        // Story 5.3 (AD-15, AD-16): the seat sheet's edit, undo, redo and
        // restore, and story 5.4's (R4, AD-31) model picker, pick and test
        // over the same editor; through the UI-class routes only.
        let editor = crate::config_edit::open_on_this_mac(&places, &root, &o.store);
        let (make, keychain) = (make_egress.clone(), secrets.clone());
        builder = builder
            .config_editor(editor.clone())
            .model_desk(model_desk::desk(model_desk::ModelDeskParts {
                places: places.clone(),
                root: root.clone(),
                store: store.clone(),
                secrets: secrets.clone(),
                egress: Arc::new(move |directory, audit| make(directory, keychain.clone(), audit)),
                editor,
            }));
        let clock = crate::cli::system_clock();
        // The owner's side as every command takes it; the driver never asks
        // its terminal anything.
        let driver: Arc<dyn am_domain::RunDriver> = crate::serve_driver::ServeDriver::new(
            RunContext {
                places: places.clone(),
                identity,
                terminal,
                providers: crate::cli::wired_providers_with_keys(make_egress, secrets),
                clock: clock.clone(),
                limits: am_engine::limits::ExecLimits::new(),
                raw_stream: None,
            },
            root.clone(),
            store.clone(),
        );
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
        schedules = Some(am_engine::scheduler::ScheduleLoop::new(
            am_engine::scheduler::LoopParts {
                clock,
                store,
                driver: driver.clone(),
                config: crate::schedules::config_source(root.clone()),
                stop,
                project: root.clone(),
            },
        ));
        builder = builder.run_driver(driver);
    }
    if let (Some(o), Some(p)) = (&opened, &project) {
        // Story 4.18a (AD-15, AD-16): a person takes outside config changes
        // in through the UI-class Reload route; the hold is said here, at
        // startup, beside the stop line.
        let reloader = crate::grant_hold::reloader(
            &places,
            &PathBuf::from(p),
            Arc::new(o.store.handle()),
            &o.project_id,
        );
        // Story 4.18c: the Inbox says why too (one open notice).
        crate::grant_hold::announce_hold(reloader.as_ref(), &o.store, &mut |line| say(line));
        builder = extend(builder, &places, Path::new(p), &o.store).config_reloader(reloader);
        // Story 3.4: the Inbox's resolve records a person's decision and
        // applies it through the project's one writer, and runs `agentic
        // gate`'s check 5 before an approve or a return (review R1).
        builder = builder
            .project_db(o.layout.state_db())
            .project_writer(o.store.writer())
            .pin_check(crate::serving::pin_check(
                &places,
                &PathBuf::from(p),
                &o.store,
            ))
            // Story 4.11b (AD-15, AD-16, AD-38): a person's apply of an
            // import Proposal, through the UI-class route only.
            .import_applier(crate::import_apply::applier(
                &PathBuf::from(p),
                &o.store,
                o.layout.knowledge_dir(),
            ))
            // Story 4.2 (AD-9): the caps the budgets route shows, from the
            // project's current config.
            .budget_source(Arc::new(crate::budgets::ProjectBudgets::new(
                PathBuf::from(p),
                crate::cli::system_clock(),
            )))
            // Story 5.1 (AD-14): the company name and teams the app shell's
            // Org route lists, from the project's current config.
            .org_source(Arc::new(crate::org::ProjectOrg::new(PathBuf::from(p))))
            // Story 4.32 (AD-39): each Local Repository Source's drop folder.
            .source_status(Arc::new(crate::sources::ProjectSourceStatus::new(
                places.clone(),
                canonical(p),
                o.layout.clone(),
                o.store.handle(),
            )));
    }
    let state = builder.build();
    // The per-launch CLI token (AD-13, AD-15): owner-only, beside the port
    // record, removed at exit. Its value is never printed, only its place.
    let pid = std::process::id();
    let token_file = match crate::serving::write_cli_token(&places, pid, &state.cli_token()) {
        Ok(path) => path,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            if let Some(o) = &opened {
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
    // Story 4.16 (AD-13): the sandbox self-test at start, beside serving;
    // when the parser cannot be isolated, the Doctor lines on stderr.
    // Nothing here extracts (story 4.7 builds each Extractor through
    // `crate::extract::isolated_command`, which runs it again).
    {
        let app_data = places.app_data.clone();
        tokio::spawn(async move {
            let isolation = crate::extract::self_test_current(&app_data).await;
            if isolation != crate::extract::Isolation::Isolated {
                for line in isolation.doctor_lines() {
                    warn(&format!("agentic: {line}"));
                }
            }
        });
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
    // Run status changes (also from `agentic run` in another process)
    // become events, once a second.
    let watcher = am_server::watch_runs(&state, Duration::from_secs(1));
    // Story 4.32 (AD-39): each Local Repository Source's drop folder is
    // watched, and a waiting file is loaded as the app's load.
    let drop_stop = tokio_util::sync::CancellationToken::new();
    let drop_watch = match (&opened, &project) {
        (Some(o), Some(p)) => Some(tokio::spawn(crate::drop_watch::serve_watch(
            places.clone(),
            canonical(p),
            o.layout.clone(),
            o.store.handle(),
            Arc::new(move |line: &str| {
                let _ = writeln!(stdout(), "{line}");
            }),
            drop_stop.clone(),
        ))),
        _ => None,
    };
    let schedules = schedules.map(am_server::run_schedules);
    // Story 3.4: the state holds the project's writer (and the pin check,
    // which holds one too) for the Inbox's resolve; both are released
    // below, before the project is dropped.
    let held = state.clone();
    let code = match am_server::serve(listener, state, stop).await {
        Ok(()) => 0,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            1
        }
    };
    watcher.abort();
    // Story 4.32: the drop-folder watch ends (a running load finishes)
    // before the project is dropped.
    drop_stop.cancel();
    if let Some(task) = drop_watch {
        let _ = task.await;
    }
    // Story 4.1: the loop (and with it its store handle and driver) ends
    // before the project is dropped.
    if let Some(schedules) = schedules {
        schedules.abort();
        let _ = schedules.await;
    }
    // The client and the server's state hold handles on the store's
    // writer: dropped first.
    held.release_project_writer();
    drop(held);
    drop(egress);
    crate::serving::clear_cli_token(&places, pid);
    if let Some(o) = &opened {
        crate::runtime::clear_serve_port(&o.layout);
    }
    crate::runtime::clear_serving(&app_data);
    drop(opened);
    code
}

fn canonical(project: &str) -> PathBuf {
    let path = Path::new(project);
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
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
