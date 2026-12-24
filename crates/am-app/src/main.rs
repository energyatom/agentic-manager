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
//! - `agentic accounts add <id> --provider anthropic|openai|openai-compatible [--base-url <url>] [--name <text>]`, `remove <id>`,
//!   `list`, `test <id> [--model M]` (story 2.1, AD-15's interim CLI Account
//!   edit; add and remove only in a terminal; since story 2.12 no project),
//!   and `migrate --project <folder> [--as <old>=<new>]... [--dry-run |
//!   --rollback]` (story 2.13: a project's old `models/accounts.yaml` to this
//!   Mac's Accounts; only in a terminal, `--dry-run` anywhere)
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
            let code = serve(&args).await;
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
            // open project: no `process::exit` in between.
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
                "usage: agentic serve [--project <path>] | agentic validate [<project>] | agentic audit export|verify | agentic accounts add|remove|list|test|migrate | agentic run <workflow> | agentic resume | agentic status | agentic lineage <id> | agentic gate [<item id>] | agentic smoke-local | agentic golden-local <template> <workflow> | agentic stop [--release] | agentic schedules list|pause <id>|resume <id> | agentic sources load <id> | agentic export <team> --out <path> | agentic import <folder|file.zip> | agentic doctor --sandbox | agentic service install|uninstall|status | agentic open [--item <id>] | agentic projects forget [--project <id|path>] | agentic spike c3|c7",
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

/// `agentic accounts add|remove|list|test|migrate` (stories 2.1, 2.13; AD-15): the command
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

/// `agentic sources load <id>` (story 4.7): the owner's load. The extract
/// helper's sandbox self-test runs first (AD-13); when it fails, the load
/// still runs and refuses each file that needs parsing in the Doctor's
/// words.
async fn sources(args: &[String]) -> i32 {
    let am_app::cli::OwnerSide {
        places,
        identity,
        terminal,
    } = match owner_side() {
        Ok(owner) => owner,
        Err(code) => return code,
    };
    // The self-test starts a process: only for a load the terminal allows.
    let extract = if args.first().map(String::as_str) == Some("load") && terminal.interactive() {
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
    let ctx = am_app::sources::SourcesContext {
        places,
        identity,
        terminal,
        extract,
    };
    am_app::sources::sources(args, ctx, &mut std::io::stdout(), &mut std::io::stderr()).await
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

/// Story 3.19: the usage says when Enter works and how to run serve in the
/// background without it ever reading the terminal.
const SERVE_USAGE: &str = "usage: agentic serve [--project <path> [--confirm-move] [--take-over]] [--port N] [--no-browser]
  Unless --no-browser, it opens the app in your default browser, already signed in.
  With agentic serve in the foreground of a terminal, press Enter there for a new pairing code.
  To run it in the background, start it as `agentic serve < /dev/null &`: it then never reads the terminal.";

/// `agentic serve`: with a project, resolves and opens it (AD-32, story
/// 1.13: the runtime folder outside the project, the marker, the store and
/// the config writer), prints the report and holds it for the server's
/// life. Returns the exit code; the open project is dropped (marker removed,
/// then the store's lock released) before it returns.
async fn serve(args: &Args) -> i32 {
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
    let opened = match &project {
        None => None,
        Some(p) => match open(p, args) {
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
    let places = match am_app::runtime::Places::from_env() {
        Ok(places) => places,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            return 1;
        }
    };
    if let Err(e) =
        am_app::serving::owner_only_at_start(&places, opened.as_ref().map(|o| &o.layout))
    {
        warn(&format!("agentic: {e}"));
        return 1;
    }
    let app_data = places.app_data.clone();
    // What a crashed server left (dead pids' port records and CLI token
    // files) is pruned before this one records its own (review P3).
    let _ = am_app::runtime::serving_ports(&app_data);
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
    if let Err(e) = am_app::runtime::record_serving(&app_data, port) {
        warn(&format!("agentic: {e}"));
        return 1;
    }
    if let Some(o) = &opened
        && let Err(e) = am_app::runtime::record_serve_port(&o.layout, port)
    {
        warn(&format!("agentic: {e}"));
        am_app::runtime::clear_serving(&app_data);
        return 1;
    }
    // The project's egress client, handed the port too. Its blocks go to the
    // project's audit log.
    let egress = match (&opened, &project) {
        (Some(o), Some(p)) => match egress_for(p, o) {
            Ok(egress) => {
                egress.set_own_port(port);
                Some(egress)
            }
            Err(e) => {
                warn(&format!(
                    "agentic: cannot read the project's network allow-lists: {e}"
                ));
                am_app::runtime::clear_serve_port(&o.layout);
                am_app::runtime::clear_serving(&app_data);
                return 1;
            }
        },
        _ => None,
    };
    // Story 4.14 (AD-13, AD-47): `agentic open` asks this server to open
    // the browser itself, through the OS adapter.
    let mut builder = am_server::AppState::builder(port)
        .browser_launcher(
            Arc::new(am_app::open_cli::SystemBrowser) as Arc<dyn am_server::BrowserLauncher>
        );
    // Story 4.1 (AD-8, AD-18, AD-19, AD-20): the project's run driver (the
    // run start route and the scheduler loop start runs through it) and its
    // scheduler loop, which takes `agentic stop`'s request for this process.
    let mut schedules = None;
    if let (Some(o), Some(p)) = (&opened, &project) {
        let root = PathBuf::from(p)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(p));
        let store = Arc::new(o.store.handle());
        let clock = am_app::cli::system_clock();
        // The owner's side as every command takes it ([`owner_side`]); the
        // driver never asks its terminal anything.
        let am_app::cli::OwnerSide {
            places: owner_places,
            identity,
            terminal,
        } = match owner_side() {
            Ok(side) => side,
            Err(code) => {
                am_app::runtime::clear_serve_port(&o.layout);
                am_app::runtime::clear_serving(&app_data);
                return code;
            }
        };
        let driver: Arc<dyn am_domain::RunDriver> = am_app::serve_driver::ServeDriver::new(
            am_app::cli::RunContext {
                places: owner_places,
                identity,
                terminal,
                providers: am_app::cli::wired_providers_with_keys(run_egress(), am_app::keychain()),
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
                config: am_app::schedules::config_source(root.clone()),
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
        let reloader = am_app::grant_hold::reloader(
            &places,
            &PathBuf::from(p),
            Arc::new(o.store.handle()),
            &o.project_id,
        );
        // Story 4.18c: the Inbox says why too (one open notice).
        am_app::grant_hold::announce_hold(reloader.as_ref(), &o.store, &mut say);
        builder = builder.config_reloader(reloader);
        // Story 3.4: the Inbox's resolve records a person's decision and
        // applies it through the project's one writer, and runs `agentic
        // gate`'s check 5 before an approve or a return (review R1).
        builder = builder
            .project_db(o.layout.state_db())
            .project_writer(o.store.writer())
            .pin_check(am_app::serving::pin_check(
                &places,
                &PathBuf::from(p),
                &o.store,
            ))
            // Story 4.33b (AD-15, AD-16, AD-28): a person's apply, Undo
            // and own edit of a Proposal, through the UI-class routes only.
            .proposal_applier(am_app::proposal_apply::applier(
                &places,
                &PathBuf::from(p),
                &o.store,
            ))
            // Story 4.11b (AD-15, AD-16, AD-38): a person's apply of an
            // import Proposal, through the UI-class route only.
            .import_applier(am_app::import_apply::applier(
                &PathBuf::from(p),
                &o.store,
                o.layout.knowledge_dir(),
            ))
            // Story 5.3 (AD-15, AD-16): the seat sheet's edit, undo, redo
            // and restore, through the UI-class routes only.
            .config_editor(am_app::config_edit::editor(&PathBuf::from(p), &o.store))
            // Story 4.2 (AD-9): the caps the budgets route shows, from the
            // project's current config.
            .budget_source(Arc::new(am_app::budgets::ProjectBudgets::new(
                PathBuf::from(p),
                am_app::cli::system_clock(),
            )))
            // Story 5.1 (AD-14): the company name and teams the app shell's
            // Org route lists, from the project's current config.
            .org_source(Arc::new(am_app::org::ProjectOrg::new(PathBuf::from(p))))
            // Story 4.32 (AD-39): each Local Repository Source's drop folder.
            .source_status(Arc::new(am_app::sources::ProjectSourceStatus::new(
                places.clone(),
                PathBuf::from(p)
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from(p)),
                o.layout.clone(),
                o.store.handle(),
            )));
    }
    let state = builder.build();
    // The per-launch CLI token (AD-13, AD-15): owner-only, beside the port
    // record, removed at exit. Its value is never printed, only its place.
    let pid = std::process::id();
    let token_file = match am_app::serving::write_cli_token(&places, pid, &state.cli_token()) {
        Ok(path) => path,
        Err(e) => {
            warn(&format!("agentic: {e}"));
            if let Some(o) = &opened {
                am_app::runtime::clear_serve_port(&o.layout);
            }
            am_app::runtime::clear_serving(&app_data);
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
    // `am_app::extract::isolated_command`, which runs it again).
    {
        let app_data = places.app_data.clone();
        tokio::spawn(async move {
            let isolation = am_app::extract::self_test_current(&app_data).await;
            if isolation != am_app::extract::Isolation::Isolated {
                for line in isolation.doctor_lines() {
                    warn(&format!("agentic: {line}"));
                }
            }
        });
    }
    // The pairing code, on this terminal only. Story 4.14, review round 1
    // (M1): never into a file (the LaunchAgent's service.log): a code is
    // never logged; that start says how to sign in instead.
    if am_app::serving::stdout_is_a_file() {
        say(
            "agentic: no pairing code is written to a file; sign in with `agentic open`, or run `agentic serve` on a terminal for a pairing code",
        );
    } else {
        let _ = am_server::print_pairing_code(
            &state,
            &mut am_app::logging::Redacting::new(std::io::stdout()),
        );
    }
    // Enter prints a new one, read only when stdin is a terminal (review
    // P9): with stdin redirected (a service, `< /dev/null`, a test) nothing
    // reads it. The Enter key works with serve in the foreground. Off macOS
    // the foreground check is not supported yet (AD-47): no Enter reader
    // and no Enter line there (story 3.19, review P2).
    let enter_for_codes = cfg!(target_os = "macos")
        && am_app::serving::stdin_reads_the_owner()
        && !am_app::serving::stdout_is_a_file();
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
        let outcome = am_app::open_cli::open_app_for_serve(
            &am_app::open_cli::SystemBrowser,
            &state,
            args.flag("--no-browser"),
        );
        let failed = matches!(outcome, am_app::open_cli::ServeBrowser::Failed(_));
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
            let mut input = am_app::serving::ForegroundInput::new(
                stdin.lock(),
                Box::new(am_app::serving::serve_is_foreground),
                Box::new(am_app::serving::stdin_reads_the_owner),
                Box::new(std::thread::sleep),
            );
            let mut out = am_app::logging::Redacting::new(std::io::stdout());
            let _ = am_server::pairing_terminal(&state, &mut input, &mut out);
        });
    }
    // Run status changes (also from `agentic run` in another process)
    // become events, once a second.
    let watcher = am_server::watch_runs(&state, Duration::from_secs(1));
    // Story 4.32 (AD-39): each Local Repository Source's drop folder is
    // watched, and a waiting file is loaded as the app's load.
    let drop_stop = tokio_util::sync::CancellationToken::new();
    let drop_watch = match (&opened, &project) {
        (Some(o), Some(p)) => Some(tokio::spawn(am_app::drop_watch::serve_watch(
            places.clone(),
            PathBuf::from(p)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(p)),
            o.layout.clone(),
            o.store.handle(),
            Arc::new(|line: &str| {
                use std::io::Write;
                let mut out = am_app::logging::Redacting::new(std::io::stdout());
                let _ = writeln!(out, "{line}");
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
    am_app::serving::clear_cli_token(&places, pid);
    if let Some(o) = &opened {
        am_app::runtime::clear_serve_port(&o.layout);
    }
    am_app::runtime::clear_serving(&app_data);
    drop(opened);
    code
}

/// The open project's egress client (story 2.2): its egress directory, the
/// Keychain, and a sink writing to its audit log.
fn egress_for(
    project: &str,
    opened: &am_app::runtime::Opened,
) -> Result<am_net::NetEgress, String> {
    let places = am_app::runtime::Places::from_env().map_err(|e| e.to_string())?;
    let directory = am_app::egress::ProjectDirectory::open(&PathBuf::from(project), &places)?;
    Ok(am_net::NetEgress::new(
        Arc::new(directory),
        am_app::keychain(),
        Arc::new(am_app::egress::StoreAuditSink::new(opened.store.writer())),
    ))
}

/// Resolves and opens the project at `p` (am-app's runtime resolver over
/// the OS identity adapter, with the terminal for `--confirm-move` and
/// `--take-over`).
fn open(p: &str, args: &Args) -> Result<am_app::runtime::Opened, am_app::runtime::Refusal> {
    use am_app::runtime::{OpenRequest, Places, TerminalPrompt, open_project};
    let places = Places::from_env()?;
    let identity = am_app::identity::system();
    let req = OpenRequest {
        root: PathBuf::from(p),
        confirm_move: args.flag("--confirm-move"),
        take_over: args.flag("--take-over"),
    };
    open_project(&places, identity.as_ref(), &req, &mut TerminalPrompt)
}

/// Resolves on Ctrl-C (SIGINT), SIGTERM or SIGHUP: a clean close. On macOS a
/// Ctrl-C after that only says the stop is under way (DR-250).
/// The stop signals, installed when this is called, not when the returned
/// future is first polled: `serve` calls it before the project opens, so a
/// SIGINT, SIGTERM or SIGHUP that arrives after the marker is written but
/// before the server runs still ends in a clean stop that removes the marker
/// (AD-32), instead of the default action killing the process.
fn stop_signal() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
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
                tokio::spawn(am_app::stop_watch::say_on_repeat(int));
            });
        }
    }
    Box::pin(async {
        let _ = tokio::signal::ctrl_c().await;
    })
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
    match am_secrets::self_test() {
        Ok(()) => say(&format!(
            "C7: PASS (stored, read, refused an overwrite of and deleted a fresh canary under service {})",
            am_secrets::SERVICE
        )),
        Err(e) => fail(&format!("C7: FAIL: {e}")),
    }
}
