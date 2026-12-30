//! The `agentic` binary. Commands:
//!
//! - `agentic serve [--project <path> [--confirm-move] [--take-over]] [--port N] [--no-browser]`
//!   (story 3.2: prints the address without any code, where this launch's
//!   CLI token file is, and a terminal pairing code; while serve runs in the
//!   foreground of a terminal, pressing Enter prints a new pairing code;
//!   story 3.19: the terminal is read only while serve is its foreground
//!   job, so `agentic serve &` keeps answering)
//! - `agentic validate [--template] [<folder>]` (exit 0 no errors, 1 errors, 2 usage or no folder)
//! - `agentic audit export <project> [--out <file>]`, `agentic audit verify <file>`
//!   (exit 0 OK, 1 failure or a broken chain, 2 usage)
//! - `agentic accounts change <id> --new-key`, `list`, `test <id> [--model
//!   M]`, `probe` and `chips` (story 2.1, AD-15; since story 2.12 no project;
//!   since stories 5.5a and 5.5b Accounts are added, removed, changed,
//!   confirmed and migrated on the Account card in Models & Costs only)
//! - `agentic run <workflow> [--project <folder>]` (epic 3 story 1: one run of
//!   a configured workflow, only in a terminal; exit 0 succeeded, 1 failed or
//!   refused, 2 usage) and `agentic status [--project <folder>]` (the runs,
//!   newest first, with their steps; reads only)
//! - `agentic golden-local <template> <workflow>` (story 3.13: the golden
//!   run on a real local model, in a scratch copy of the template).
//! - `agentic smoke-local` (story 3.26: the weekly smoke test of this binary
//!   against a real local model server, in a terminal; exit 0 done, 1 not
//!   finished, 2 refused)
//! - `agentic resume [--project <folder>]` (story 3.9: goes on with every
//!   interrupted run, then starts the queued runs; only in a terminal; exit
//!   0, 1 failed or held, 2 usage)
//! - `agentic stop [--project <folder>]` (story 3.8: cancels the project's
//!   queued runs, and since story 3.9 its interrupted runs; story 4.4:
//!   persists Stop everything; exit 0, 1 refused, 2 usage) and `agentic
//!   stop --release [--project <folder>]` (story 4.4: a person releases it,
//!   on a terminal only)
//! - `agentic doctor --sandbox` (story 4.16, AD-13: the sandbox self-test;
//!   exit 0 the parser is isolated, 1 it is not or not supported here, 2
//!   usage)
//! - `agentic service install|uninstall|status [--project <folder>]` (story
//!   4.14, AD-32: the login LaunchAgent running `agentic serve --project
//!   <folder> --no-browser`; macOS only, on a terminal; exit 0, 1 refused,
//!   2 usage) and `agentic open [--item <id>]` (story 4.14, AD-13: the
//!   running server opens the browser itself, signed in; exit 0, 1
//!   refused, 2 usage)
//! - `agentic spike c3 --db PATH [--cron EXPR] [--tz ZONE]` (sleep/wake demo)
//! - `agentic spike c7` (Keychain store, read, refused overwrite and delete
//!   of a fresh canary, inside am-secrets: `am_secrets::self_test`)
//!
//! `agentic spike local-context`, which printed LM Studio's model list
//! unparsed, was retired in the 2.8 refactor sweep (DR-219): `agentic
//! accounts list` shows the loaded context length parsed since story 2.4.
//!
//! The spike's `c1` and `c4`, which read the Keychain entry
//! `spike-anthropic` and called a provider with no configured Account, left
//! the binary in story 2.2 (owner decision 9, 2026-11-22); their recorded
//! evidence is `docs/spike-report.md`, and the live tests in
//! `crates/am-e2e/tests/spike/` still run them on the owner's Mac.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use am_app::spike;

struct Args(Vec<String>);

impl Args {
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

/// Story 2.5, review round 1, I4 (AD-17): every line `main` prints itself
/// passes through the redaction layer, as the `am_app::cli` commands' lines
/// do: stdout.
fn say(line: &str) {
    println!("{}", am_domain::redaction::redact(line));
}

/// The same, to stderr.
fn warn(line: &str) {
    eprintln!("{}", am_domain::redaction::redact(line));
}

fn fail(msg: &str) -> ! {
    warn(&format!("agentic: {msg}"));
    std::process::exit(1);
}

fn main() {
    // Story 4.3, CI fix (owner ruling 2026-12-12): the launcher mode a stdio
    // MCP server is started through runs first, before the async runtime
    // or anything else opens a descriptor; it closes every descriptor above
    // 2 and becomes the server, or refuses (`am_app::exec_clean`).
    let mut raw = std::env::args_os().skip(1);
    let first = raw.next();
    // Story 4.6 (AD-30, AD-13): the extract child is its own binary,
    // `agentic-extract` (src/bin/agentic-extract.rs; owner 2026-12-13);
    // `agentic` has no `__extract` mode.
    if first.is_some_and(|a| a == am_mcp::EXEC_CLEAN) {
        let not_started = am_app::exec_clean::run(raw.collect());
        warn(&not_started.reason);
        std::process::exit(not_started.code);
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| fail(&format!("cannot start the runtime: {e}")))
        .block_on(app_main());
}

async fn app_main() {
    // Story 2.5 (AD-17, owner Q3(a)): first, the redacting logger on stderr
    // (its file opens once a project is open) and the panic hook, so no
    // log line or panic message holds a registered secret or a key shape.
    am_app::logging::install_stderr();
    am_app::logging::install_panic_hook();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = Args(argv.clone());
    match argv.first().map(String::as_str) {
        Some("serve") => {
            // Every exit after the marker is written goes through here, after
            // `serve` has returned and dropped the open project (the marker
            // first, then the store's lock): no `process::exit` in between.
            let code = serve(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("validate") => {
            let code =
                am_app::cli::validate(&argv[1..], &mut std::io::stdout(), &mut std::io::stderr());
            std::process::exit(code);
        }
        Some("audit") => {
            let code =
                am_app::cli::audit(&argv[1..], &mut std::io::stdout(), &mut std::io::stderr());
            std::process::exit(code);
        }
        Some("accounts") => {
            // The code is returned after the command dropped the store (and
            // its lock): no `process::exit` in between.
            let code = accounts(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("run") => {
            // The code is returned after the command dropped the open
            // project (the marker, then the store's lock): no
            // `process::exit` in between.
            let code = run(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("status") => {
            let code = status(&argv[1..]);
            std::process::exit(code);
        }
        Some("lineage") => {
            let code = lineage(&argv[1..]);
            std::process::exit(code);
        }
        Some("resume") => {
            // Story 3.9: the code is returned after the command dropped the
            // open project: no `process::exit` in between.
            let code = resume(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("gate") => {
            // The code is returned after the command dropped the open
            // project (the marker, then the store's lock): no
            // `process::exit` in between.
            let code = gate(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("smoke-local") => {
            // Story 3.26: the code is returned after the command dropped the
            // open project: no `process::exit` in between.
            let code = smoke_local(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("golden-local") => {
            // Story 3.13: the code is returned after the command dropped the
            // open project: no `process::exit` in between.
            let code = golden_local(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("stop") if argv[1..].iter().any(|a| a == "--release") => {
            // Story 4.4: `agentic stop --release` (owner's name, 2026-12-12).
            let rest: Vec<String> = argv[1..]
                .iter()
                .filter(|a| *a != "--release")
                .cloned()
                .collect();
            let code = release(&rest);
            std::process::exit(code);
        }
        Some("stop") => {
            let code = stop(&argv[1..]);
            std::process::exit(code);
        }
        Some("schedules") => {
            // Story 4.1: `list` reads without the lock; story 4.3: `pause`
            // and `resume` open the project as the owner.
            let code = schedules(&argv[1..]);
            std::process::exit(code);
        }
        Some("sources") => {
            // Story 4.7: the code is returned after the command dropped the
            // open project: no `process::exit` in between, but for a plain
            // `kill` (story 12.31), which ends it at once as it always did.
            let code = sources(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("doctor") => {
            let code = doctor(&argv[1..]).await;
            std::process::exit(code);
        }
        Some("service") => {
            // Story 4.14: the login LaunchAgent (macOS only, AD-47).
            let code = service(&argv[1..]);
            std::process::exit(code);
        }
        Some("projects") => {
            // Story 4.51: the code is returned after the command dropped the
            // user store: no `process::exit` in between.
            let code = projects(&argv[1..]);
            std::process::exit(code);
        }
        Some("open") => {
            // Story 4.14: the running server opens the browser itself.
            let code = open_app(&argv[1..]);
            std::process::exit(code);
        }
        Some("export") => {
            // Story 4.11: with any stdin; it opens no store.
            let code = department(&argv[1..], false).await;
            std::process::exit(code);
        }
        Some("import") => {
            // Story 4.11 part a: the diff only; it writes nothing.
            let code = department(&argv[1..], true).await;
            std::process::exit(code);
        }
        Some("__spike-run") => spike_run(&args).await,
        Some("spike") => match argv.get(1).map(String::as_str) {
            Some("c3") => c3(&args).await,
            Some("c7") => c7(),
            _ => {
                warn("usage: agentic spike c3|c7");
                std::process::exit(2);
            }
        },
        Some("--version") => say(&format!("agentic {}", env!("CARGO_PKG_VERSION"))),
        _ => {
            warn(
                "usage: agentic serve [--project <path>] | agentic validate [<project>] | agentic audit export|verify | agentic accounts list|test|probe|chips | agentic accounts change <id> --new-key | agentic run <workflow> | agentic resume | agentic status | agentic lineage <id> | agentic gate [<item id>] | agentic smoke-local | agentic golden-local <template> <workflow> | agentic stop [--release] | agentic schedules list|pause <id>|resume <id> | agentic sources list|test <id>|load <id>|status <id> | agentic export <team> --out <path> | agentic import <folder|file.zip> | agentic doctor --sandbox | agentic service install|uninstall|status | agentic open [--item <id>] | agentic projects forget [--project <id|path>] | agentic spike c3|c7",
            );
            std::process::exit(2);
        }
    }
}

/// `agentic doctor --sandbox` (story 4.16, AD-13): the sandbox self-test
/// on this Mac's app data dir; it prints the Doctor lines.
async fn doctor(args: &[String]) -> i32 {
    if args != ["--sandbox"] {
        warn("usage: agentic doctor --sandbox");
        return 2;
    }
    let places = match am_app::runtime::Places::from_env() {
        Ok(p) => p,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            return 1;
        }
    };
    let isolation = am_app::extract::self_test_current(&places.app_data).await;
    for line in isolation.doctor_lines() {
        say(&line);
    }
    if isolation == am_app::extract::Isolation::Isolated {
        0
    } else {
        1
    }
}

/// `agentic service install|uninstall|status [--project <folder>]` (story
/// 4.14; AD-32, AD-47): launchd behind its port, the running binary, the
/// real terminal check.
fn service(args: &[String]) -> i32 {
    let places = match am_app::runtime::Places::from_env() {
        Ok(p) => p,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            return 1;
        }
    };
    // `Places::from_env` has checked HOME is an absolute folder.
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let agentic = match std::env::current_exe().and_then(|p| p.canonicalize()) {
        Ok(p) => p,
        Err(e) => {
            warn(&format!("agentic: cannot find this agentic binary: {e}"));
            return 1;
        }
    };
    let ctx = am_app::service::ServiceContext {
        places,
        launch_agents: home.join("Library").join("LaunchAgents"),
        agentic,
        manager: am_app::service::system_manager(&home),
        interactive: am_app::terminal::interactive(),
    };
    am_app::service::service(
        args,
        ctx,
        &mut am_app::logging::Redacting::new(std::io::stdout()),
        &mut am_app::logging::Redacting::new(std::io::stderr()),
    )
}

/// `agentic open [--item <id>]` (story 4.14; AD-13).
fn open_app(args: &[String]) -> i32 {
    let places = match am_app::runtime::Places::from_env() {
        Ok(p) => p,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            return 1;
        }
    };
    am_app::open_cli::open(
        args,
        am_app::open_cli::OpenContext { places },
        &mut am_app::logging::Redacting::new(std::io::stdout()),
        &mut am_app::logging::Redacting::new(std::io::stderr()),
    )
}

/// What the binary gives every CLI-class command (AD-15): this platform's
/// places, the OS identity adapter and the owner's real terminal. This is
/// the one place the binary builds a terminal (the release guard in
/// `xtask/tests/release_deps.rs` counts them): `accounts` and `run` both
/// take theirs from here, and nothing can swap it for another. `Err` is the
/// exit code, after the reason was printed.
fn owner_side() -> Result<am_app::cli::OwnerSide, i32> {
    let places = match am_app::runtime::Places::from_env() {
        Ok(p) => p,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            return Err(1);
        }
    };
    Ok(am_app::cli::OwnerSide {
        places,
        identity: am_app::identity::system(),
        terminal: Box::new(am_app::terminal::OwnerTerminal::new()),
    })
}

/// `agentic projects forget [--project <id|path>]` (story 4.51): the command
/// with the owner's side ([`owner_side`]).
fn projects(args: &[String]) -> i32 {
    use am_app::cli::{OwnerSide, ProjectsContext};
    let OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = ProjectsContext {
        places,
        identity,
        terminal,
    };
    am_app::cli::projects(args, ctx, &mut std::io::stdout(), &mut std::io::stderr())
}

/// `agentic accounts change|list|test|probe|chips` (story 2.1; AD-15): the command
/// with the owner's side ([`owner_side`]), the Keychain and `am-net`'s
/// client over the directory and audit sink the command hands it.
async fn accounts(args: &[String]) -> i32 {
    use am_app::cli::{AccountsContext, OwnerSide};
    let OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let secrets = am_app::keychain();
    let for_egress = secrets.clone();
    let ctx = AccountsContext {
        places,
        identity,
        terminal,
        secrets,
        egress: Arc::new(move |directory, audit| {
            Arc::new(am_net::NetEgress::new(directory, for_egress.clone(), audit))
                as Arc<dyn am_domain::EgressClient>
        }),
    };
    am_app::cli::accounts(args, ctx, &mut std::io::stdout(), &mut std::io::stderr()).await
}

/// `agentic run <workflow>` (epic 3 story 1, AD-15): the command with the
/// owner's side ([`owner_side`]) and the binary's provider factory over
/// am-net's client (story 2.6, [`run_egress`]). Nothing here can swap in a
/// fake provider.
async fn run(args: &[String]) -> i32 {
    use am_app::cli::{OwnerSide, RunContext};
    let OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = RunContext {
        places,
        identity,
        terminal,
        providers: am_app::cli::wired_providers_with_keys(run_egress(), am_app::keychain()),
        clock: am_app::cli::system_clock(),
        // Story 3.8 (AD-19): the process's one registry.
        limits: am_engine::limits::ExecLimits::new(),
        // Story 3.26: only `agentic smoke-local` ever sets one.
        raw_stream: None,
    };
    am_app::cli::run(args, ctx, &mut std::io::stdout(), &mut std::io::stderr()).await
}

/// `agentic resume [--project <folder>]` (epic 3 story 9, owner Q3): the
/// command with the owner's side ([`owner_side`]) and the binary's provider
/// factory, as `run` has them; it resumes only on an interactive terminal.
async fn resume(args: &[String]) -> i32 {
    use am_app::cli::{OwnerSide, RunContext};
    let OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = RunContext {
        places,
        identity,
        terminal,
        providers: am_app::cli::wired_providers_with_keys(run_egress(), am_app::keychain()),
        clock: am_app::cli::system_clock(),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    am_app::cli::resume(args, ctx, &mut std::io::stdout(), &mut std::io::stderr()).await
}

/// `agentic gate [<item id>]` (epic 3 story 4, AD-15): the command with the
/// owner's side ([`owner_side`]), from which it reads every decision, and
/// the binary's provider factory (story 2.6), as `run` has it. Nothing
/// here can swap in a fake terminal or provider, and no option decides.
async fn gate(args: &[String]) -> i32 {
    use am_app::cli::{GateContext, OwnerSide};
    let OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = GateContext {
        places,
        identity,
        terminal,
        providers: am_app::cli::wired_providers_with_keys(run_egress(), am_app::keychain()),
        clock: am_app::cli::system_clock(),
        // Story 3.8 (AD-19): the process's one registry.
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    am_app::cli::gate(args, ctx, &mut std::io::stdout(), &mut std::io::stderr()).await
}

/// `agentic smoke-local` (story 3.26): the weekly smoke test of the built
/// binary against a real local model server. The owner's side
/// ([`owner_side`]), the binary's provider factory and am-net's client for
/// the preflight; it takes no argument.
async fn smoke_local(args: &[String]) -> i32 {
    use am_app::cli::{OwnerSide, SmokeContext};
    if !args.is_empty() {
        warn("usage: agentic smoke-local  (no arguments; run it in a terminal)");
        return 2;
    }
    let OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = SmokeContext {
        egress: am_app::cli::discovery_egress(&places, run_egress()),
        places,
        identity,
        terminal,
        providers: am_app::cli::wired_providers(run_egress()),
        clock: am_app::cli::system_clock(),
        limits: am_engine::limits::ExecLimits::new(),
        var: Arc::new(|name| std::env::var(name).ok()),
    };
    am_app::cli::smoke_local(ctx, &mut std::io::stdout(), &mut std::io::stderr()).await
}

/// `agentic golden-local <template folder> <workflow>` (story 3.13): the
/// golden run of a sample's flow on a real local model, in a scratch copy.
/// The owner's side ([`owner_side`]), the binary's provider factory and
/// am-net's client for the preflight, as `agentic smoke-local`'s.
async fn golden_local(args: &[String]) -> i32 {
    use am_app::cli::{GoldenContext, OwnerSide};
    let OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = GoldenContext {
        egress: am_app::cli::discovery_egress(&places, run_egress()),
        places,
        identity,
        terminal,
        providers: am_app::cli::wired_providers(run_egress()),
        clock: am_app::cli::system_clock(),
        limits: am_engine::limits::ExecLimits::new(),
        var: Arc::new(|name| std::env::var(name).ok()),
        scratch_base: None,
        source: am_app::golden_record::built_from(),
    };
    am_app::cli::golden_local(args, ctx, &mut std::io::stdout(), &mut std::io::stderr()).await
}

/// `agentic stop [--project <folder>]` (story 3.8, owner Q6): cancels the
/// project's queued runs; a run that waits on a person stays as it is.
fn stop(args: &[String]) -> i32 {
    use am_app::cli::{OwnerSide, StopContext};
    let OwnerSide {
        places, identity, ..
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = StopContext { places, identity };
    am_app::cli::stop(args, ctx, &mut std::io::stdout(), &mut std::io::stderr())
}

/// `agentic stop --release [--project <folder>]` (story 4.4; AD-20 as
/// amended 2026-12-12): the person's release of Stop everything, on the
/// owner's real terminal only.
fn release(args: &[String]) -> i32 {
    let am_app::cli::OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = am_app::cli::ReleaseContext {
        places,
        identity,
        terminal,
        clock: am_app::cli::system_clock(),
    };
    am_app::cli::release(args, ctx, &mut std::io::stdout(), &mut std::io::stderr())
}

/// The egress client of a run (story 2.6): am-net's one client over the
/// run's directory, its `NoKeyInRuns` store and the project's audit sink.
fn run_egress() -> am_app::cli::RunEgress {
    std::sync::Arc::new(|directory, secrets, audit| {
        std::sync::Arc::new(am_net::NetEgress::new(directory, secrets, audit))
            as std::sync::Arc<dyn am_domain::EgressClient>
    })
}

/// `agentic lineage <id>` (epic 3 story 17): reads the project's journal
/// without its lock, with any stdin; it writes nothing.
fn lineage(args: &[String]) -> i32 {
    match am_app::runtime::Places::from_env() {
        Ok(places) => am_app::cli::lineage(
            args,
            &places,
            &mut std::io::stdout(),
            &mut std::io::stderr(),
        ),
        Err(e) => {
            warn(&format!("agentic: {e}"));
            1
        }
    }
}

/// `agentic schedules list` (epic 4 story 1) reads the project's
/// schedules without its lock; `pause <id>` and `resume <id>` (story 4.3)
/// change one as the owner, on the owner's terminal only.
fn schedules(args: &[String]) -> i32 {
    let am_app::cli::OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let ctx = am_app::cli::SchedulesContext {
        places,
        identity,
        terminal,
        clock: am_app::cli::system_clock(),
    };
    am_app::cli::schedules_with(args, ctx, &mut std::io::stdout(), &mut std::io::stderr())
}

/// `agentic sources` (stories 4.7 and 12.1). Before the owner's load, or a
/// test of one, the extract helper's sandbox self-test runs (AD-13); when it
/// fails, a drop folder's load still runs and refuses each file that needs
/// parsing in the Doctor's words, and no web page is asked for.
async fn sources(args: &[String]) -> i32 {
    let am_app::cli::OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    // The self-test starts a process: only for a load, or a test of one,
    // the terminal allows.
    let parses = matches!(args.first().map(String::as_str), Some("load" | "test"));
    // Before the self-test, so that Stop everything pressed while it runs
    // ends the load or the test (story 12.2).
    let mark = am_app::sources::stop_mark(args, &places, terminal.as_ref());
    let extract = if parses && terminal.interactive() {
        am_app::web_sources::isolated(&places).await
    } else {
        Err(am_app::extract::PAUSED.to_string())
    };
    let ctx = am_app::sources::SourcesContext {
        places,
        identity,
        terminal,
        extract,
        egress: run_egress(),
    };
    am_app::sources::sources_since(
        args,
        ctx,
        mark,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await
}

/// `agentic export` and `agentic import` (story 4.11): this Mac's places
/// and the owner's terminal; for an import on an interactive terminal, the
/// isolated extract command (its sandbox self-test first, AD-13) that alone
/// reads a zip, under the default caps.
async fn department(args: &[String], import: bool) -> i32 {
    let am_app::cli::OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    // The self-test starts a process: only for an import the terminal allows.
    let extract = if import && terminal.interactive() {
        match std::env::current_exe() {
            Ok(exe) => am_app::extract::isolated_command(&exe, &places.app_data).await,
            Err(e) => Err(format!(
                "{} (cannot find the running agentic binary: {e})",
                am_app::extract::PAUSED
            )),
        }
    } else {
        Err(am_app::extract::PAUSED.to_string())
    };
    let ctx = am_app::cli::DepartmentContext {
        places,
        identity,
        terminal,
        extract,
        caps: am_extract::ExtractCaps::default(),
    };
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    if import {
        am_app::cli::import(args, ctx, &mut out, &mut err).await
    } else {
        am_app::cli::export(args, ctx, &mut out, &mut err)
    }
}

/// `agentic status` (epic 3 story 1): reads the project's runs without its
/// lock, with any stdin.
fn status(args: &[String]) -> i32 {
    match am_app::runtime::Places::from_env() {
        Ok(places) => am_app::cli::status(
            args,
            &places,
            &mut std::io::stdout(),
            &mut std::io::stderr(),
        ),
        Err(e) => {
            warn(&format!("agentic: {e}"));
            1
        }
    }
}

/// `agentic serve` ([`am_app::serve`]) with the owner's side
/// ([`owner_side`]), the Keychain and am-net's client.
async fn serve(args: &[String]) -> i32 {
    let owner = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    let parts = am_app::serve::ServeParts {
        owner,
        secrets: am_app::keychain(),
        egress: run_egress(),
        output: am_app::serve::ServeOutput {
            say,
            warn,
            stdout: || Box::new(am_app::logging::Redacting::new(std::io::stdout())),
        },
        // Story 4.33b (AD-15, AD-16, AD-28): a person's apply, Undo and own
        // edit of a Proposal, through the UI-class routes only.
        extend: |builder, places, root, store| {
            builder.proposal_applier(am_app::proposal_apply::applier(places, root, store))
        },
        // Story 5.16 (AD-47): what the first-run wizard fills in.
        locale: am_app::locale::system,
    };
    am_app::serve::serve(args, parts).await
}

async fn spike_run(args: &Args) {
    let db = PathBuf::from(
        args.value("--db")
            .unwrap_or_else(|| fail("--db is required")),
    );
    let steps = args
        .value("--steps")
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let delay = Duration::from_millis(
        args.value("--delay-ms")
            .and_then(|s| s.parse().ok())
            .unwrap_or(500),
    );
    match spike::spike_run(&db, steps, delay, args.flag("--resume")).await {
        Ok((run, status)) => say(&format!("run {run} {status}")),
        Err(e) => fail(&e),
    }
}

async fn c3(args: &Args) {
    use am_engine::scheduler::{CatchUp, Scheduler};
    struct SystemClock;
    impl am_domain::Clock for SystemClock {
        fn now(&self) -> jiff::Timestamp {
            jiff::Timestamp::now()
        }
    }
    let db = PathBuf::from(
        args.value("--db")
            .unwrap_or_else(|| fail("--db is required")),
    );
    let cron = args.value("--cron").unwrap_or_else(|| "*/5 * * * *".into());
    let tz = args.value("--tz").unwrap_or_else(|| {
        jiff::tz::TimeZone::system()
            .iana_name()
            .unwrap_or("UTC")
            .to_string()
    });
    let store = am_store::Store::open(&db).unwrap_or_else(|e| fail(&e.to_string()));
    let mut s = Scheduler::new(Arc::new(SystemClock), store.writer(), db.clone());
    s.add_trigger("lid-demo", &cron, &tz, CatchUp::Once)
        .unwrap_or_else(|e| fail(&e.to_string()));
    say(&format!(
        "{} scheduler started: cron `{cron}` in {tz}; close the lid across a fire time, then open it.",
        jiff::Timestamp::now()
    ));
    let token = tokio_util::sync::CancellationToken::new();
    let t2 = token.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        t2.cancel();
    });
    let r = s
        .run(token, |fire, jump| {
            say(&format!(
                "{} FIRE trigger={} scheduled_for={} kind={}{}",
                jiff::Timestamp::now(),
                fire.trigger_id,
                fire.scheduled_for,
                fire.kind.as_str(),
                jump.map(|j| format!(" (wall clock jumped {}s: sleep/wake)", j.as_secs()))
                    .unwrap_or_default()
            ));
        })
        .await;
    if let Err(e) = r {
        fail(&e.to_string());
    }
}

/// The spike's criterion 7 through `am_secrets::self_test` (story 2.5,
/// row 25): the round trip runs inside am-secrets, so this binary opens no
/// Keychain value.
fn c7() {
    match am_secrets::self_test(am_secrets::SERVICE) {
        Ok(()) => say(&format!(
            "C7: PASS (stored, read, refused an overwrite of and deleted a fresh canary under service {})",
            am_secrets::SERVICE
        )),
        Err(e) => fail(&format!("C7: FAIL: {e}")),
    }
}
