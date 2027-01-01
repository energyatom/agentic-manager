//! `agentic smoke-local` (story 3.26): the weekly smoke test of the built
//! binary against a real local model server, in a real terminal.
//!
//! The command makes (first run) or reuses one smoke project outside the
//! repository, checks that Ollama or LM Studio answers on loopback with a
//! tool-capable model, then drives the existing `run` and `gate` entry
//! points in this process: the same terminal check, Places and wired
//! providers as `agentic run` (the gate is answered by the person at the
//! terminal). It adds no provider path, host or egress route, never opens
//! the key store and never runs in CI.
//!
//! The developer-only raw-stream option is read here and nowhere else (the
//! variable named by [`RAW_OPTION`]): when it is `1` the command hands the
//! run a [`FileRawStream`] sink, which saves the raw response of an odd
//! local reply (DR-234) for the smoke project's reserved local Accounts
//! only.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::shell;
use am_domain::{
    AuditEvent, AuditSink, Clock, EgressClient, LocalHealth, LocalModelKind, ProjectIdentity,
    Terminal,
};
use am_engine::limits::ExecLimits;
use am_providers::local;

use crate::cli::{EXIT_ERRORS, EXIT_OK, EXIT_USAGE};
use crate::providers::{NoKeyInRuns, ProvidersFactory, RunEgress};
use crate::raw_stream::FileRawStream;
use crate::run::RunContext;
use crate::runtime::Places;

/// The smoke project's one id (a UUIDv7 text), written into the copy's
/// `company.yaml`; the runtime folder is named by it.
pub const SMOKE_PROJECT_ID: &str = "0193a4b2-7c3e-7a10-8f5d-6b2e9c41d0a7";

/// The developer-only environment variable that turns the raw stream on
/// (`1`). Read only here.
const RAW_OPTION: &str = "AGENTIC_SMOKE_RAW_STREAM";

/// The folder the smoke project is made from (the repository's fixture; the
/// command is run from a build of the repository).
const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/projects/smoke-local"
);

/// The process environment, by name.
pub type EnvVar = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// What `agentic smoke-local` runs with. `main` builds it with the owner's
/// real terminal, [`discovery_egress`] and the process environment; tests
/// pass am-testkit's fakes.
pub struct SmokeContext {
    pub places: Places,
    pub identity: Arc<dyn ProjectIdentity>,
    pub terminal: Box<dyn Terminal>,
    pub providers: ProvidersFactory,
    pub clock: Arc<dyn Clock>,
    pub limits: Arc<ExecLimits>,
    /// The client of the preflight's local discovery.
    pub egress: Arc<dyn EgressClient>,
    /// The process environment, by name.
    pub var: EnvVar,
}

/// An audit sink that keeps nothing: discovery's blocked requests are
/// refused before any hop, and the command has no project to audit in.
struct DropAudit;

impl AuditSink for DropAudit {
    fn record(&self, _event: AuditEvent) {}
}

/// The preflight's client: `make` over a directory that answers the two
/// reserved local Accounts only, a key store that refuses every call and
/// no audit.
pub fn discovery_egress(places: &Places, make: RunEgress) -> Arc<dyn EgressClient> {
    let directory = crate::egress::LocalAccountsOnly::for_this_mac(places);
    make(
        Arc::new(directory),
        Arc::new(NoKeyInRuns),
        Arc::new(DropAudit),
    )
}

/// What the fixture says it needs: its one workflow and its default model.
struct Fixture {
    workflow: String,
    model: am_config::ModelRef,
}

/// Reads the fixture's own `company.yaml` default model and its one
/// workflow, so no id is spelled here.
fn read_fixture() -> Result<Fixture, String> {
    let fixture = Path::new(FIXTURE);
    if !fixture.is_dir() {
        return Err(format!(
            "the smoke fixture {} is not here; run `just smoke-local` from the repository",
            fixture.display()
        ));
    }
    let loaded = am_config::load_in(fixture, am_config::LoadOptions::template(fixture))
        .map_err(|e| format!("cannot read the smoke fixture: {e}"))?;
    let snapshot = loaded
        .snapshot
        .as_ref()
        .ok_or("the smoke fixture does not load")?;
    let model = snapshot
        .company()
        .default_model
        .clone()
        .ok_or("the smoke fixture names no default model")?;
    let mut workflows = snapshot.workflows().keys();
    match (workflows.next(), workflows.next()) {
        (Some(only), None) => Ok(Fixture {
            workflow: only.clone(),
            model,
        }),
        _ => Err("the smoke fixture must hold exactly one workflow".into()),
    }
}

/// The newest run of the smoke project's journal and whether one of its
/// steps waits for a person, read-only; `None` when there is no journal or
/// run.
fn newest_run(layout: &am_domain::RuntimeLayout) -> Option<(String, String, bool)> {
    let reader = am_store::Reader::open(&layout.state_db()).ok()?;
    let run = reader.runs().ok()?.into_iter().next()?;
    let waiting = reader
        .steps(&run.id)
        .ok()?
        .iter()
        .any(|s| s.status == "waiting_human");
    Some((run.id, run.status, waiting))
}

/// `agentic smoke-local`. Exit 0 when the run reached its gate, the owner
/// answered it and the run succeeded; 1 when a server or model is missing or
/// the run or gate did not finish; 2 when it refuses (not a terminal, or
/// `CI` set). The run's output streams as it happens; whether the run
/// reached its gate, and whether it then succeeded, is read from the journal.
pub async fn smoke_local(ctx: SmokeContext, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let SmokeContext {
        places,
        identity,
        terminal,
        providers,
        clock,
        limits,
        egress,
        var,
    } = ctx;
    if var("CI").is_some_and(|ci| !ci.is_empty()) {
        let _ = writeln!(
            err,
            "agentic smoke-local: never run in CI: it needs a real local model server and the owner at a terminal. Nothing was made or sent."
        );
        return EXIT_USAGE;
    }
    if !terminal.interactive() {
        let _ = writeln!(
            err,
            "agentic smoke-local: runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because the run's gate is your decision. Nothing was made or sent; run the command yourself in a terminal."
        );
        return EXIT_USAGE;
    }
    let fixture = match read_fixture() {
        Ok(f) => f,
        Err(words) => {
            let _ = writeln!(err, "agentic smoke-local: {words}");
            return EXIT_ERRORS;
        }
    };
    if let Err(words) = preflight(egress, &fixture.model).await {
        let _ = writeln!(err, "agentic smoke-local: {words}");
        return EXIT_ERRORS;
    }
    let (root, made) = match prepare_project(&places) {
        Ok(prepared) => prepared,
        Err(words) => {
            let _ = writeln!(err, "agentic smoke-local: {words}");
            return EXIT_ERRORS;
        }
    };
    // Story 4.18a (owner question 2): a project this command just made is
    // the app's own create from its fixture, run by the owner here, so its
    // files as made are version 1 of its approved grant set (reason
    // `create`). A project reused from an earlier run keeps its own set.
    if made
        && let Err(words) =
            crate::grant_hold::baseline_created(&places, identity.as_ref(), &root, "smoke project")
    {
        let _ = writeln!(err, "agentic smoke-local: {words}");
        return EXIT_ERRORS;
    }
    let layout = places.base.project(&smoke_id());
    let raw = (var(RAW_OPTION).as_deref() == Some("1"))
        .then(|| Arc::new(FileRawStream::new(layout.clone())));
    let sink = || {
        raw.clone()
            .map(|sink| sink as Arc<dyn am_domain::RawStreamSink>)
    };
    let project = root.to_string_lossy().into_owned();
    let run_ctx = RunContext {
        places: places.clone(),
        identity: identity.clone(),
        terminal,
        providers: providers.clone(),
        clock: clock.clone(),
        limits: limits.clone(),
        raw_stream: sink(),
    };
    let args = [fixture.workflow, "--project".into(), project.clone()];
    let mut code = crate::run::run_by_ref(&args, &run_ctx, out, err).await;
    // The terminal goes on to the gate; nothing else of the run context does.
    let RunContext { terminal, .. } = run_ctx;
    let mut finished = false;
    if code == EXIT_OK {
        match newest_run(&layout) {
            Some((run_id, status, true)) if status == "running" => {
                let gate_ctx = crate::gate::GateContext {
                    places,
                    identity,
                    terminal,
                    providers,
                    clock,
                    limits,
                    raw_stream: sink(),
                };
                let args = ["--project".to_string(), project];
                code = crate::gate::gate(&args, gate_ctx, out, err).await;
                finished = code == EXIT_OK
                    && newest_run(&layout)
                        .is_some_and(|(id, status, _)| id == run_id && status == "succeeded");
                if code == EXIT_OK && !finished {
                    let _ = writeln!(
                        err,
                        "agentic smoke-local: the gate was answered, but the run did not succeed."
                    );
                }
            }
            held => {
                let status = held.map_or("none".to_string(), |(_, status, _)| status);
                let _ = writeln!(
                    err,
                    "agentic smoke-local: the run did not reach its gate (its status is {status}); decide any run that waits with {}, then run the command again.",
                    shell::agentic("gate", "--project", &root, "")
                );
            }
        }
    }
    if let Some(raw) = &raw {
        for path in raw.written() {
            let _ = writeln!(
                out,
                "agentic smoke-local: raw stream saved (untrusted, owner-only): {}",
                path.display()
            );
        }
        for why in raw.warnings() {
            let _ = writeln!(
                err,
                "agentic smoke-local: warning: the raw stream was not saved: {why}"
            );
        }
    }
    if finished {
        checklist(out, &root);
        return EXIT_OK;
    }
    let _ = writeln!(
        err,
        "agentic smoke-local: not finished; {} shows why.",
        shell::agentic("status", "--project", &root, "")
    );
    EXIT_ERRORS
}

fn smoke_id() -> am_domain::ProjectId {
    am_domain::ProjectId::parse(SMOKE_PROJECT_ID).expect("SMOKE_PROJECT_ID is a UUIDv7 project id")
}

/// The fixture's own default Account answers on loopback and reports its
/// default model with tools, or why not, in words naming what to start and
/// the models seen. Only the fixed discovery GETs to 127.0.0.1 are sent.
pub(crate) async fn preflight(
    egress: Arc<dyn EgressClient>,
    wanted: &am_config::ModelRef,
) -> Result<(), String> {
    let health = local::discover(egress, &wanted.account, local::Limits::default()).await;
    let LocalHealth::Healthy { models, .. } = health else {
        return Err(format!(
            "nothing answers for the Account `{}` (Ollama is 127.0.0.1:11434, LM Studio 127.0.0.1:1234). Start Ollama or LM Studio on this Mac with the tool-capable model {} loaded, then run it again. Nothing was sent beyond 127.0.0.1 and no project was made.",
            wanted.account, wanted.model
        ));
    };
    if models
        .iter()
        .any(|m| m.kind == LocalModelKind::Chat && m.id == wanted.model && m.tools == Some(true))
    {
        return Ok(());
    }
    let seen: Vec<String> = models
        .iter()
        .filter(|m| m.kind == LocalModelKind::Chat)
        .map(|m| {
            if m.tools == Some(true) {
                format!("{} (tools)", m.id)
            } else {
                format!("{} (no tools)", m.id)
            }
        })
        .collect();
    let seen = if seen.is_empty() {
        "no chat model".to_string()
    } else {
        seen.join(", ")
    };
    Err(format!(
        "the server of `{}` answers, but does not report the model {} with tools; it has: {seen}. Pull or load {} (a tool-capable model), then run it again. No project was made.",
        wanted.account, wanted.model, wanted.model
    ))
}

/// The smoke project's folder: made from the fixture on the first run
/// (built beside it and renamed into place by am-config) and reused after,
/// never overwritten and never deleted. A folder that does not carry the
/// fixed id is refused. `true` when this call made it.
fn prepare_project(places: &Places) -> Result<(PathBuf, bool), String> {
    let smoke = places
        .base
        .dir()
        .parent()
        .ok_or("this Mac's app data folder has no parent")?
        .join("agentic-manager-smoke");
    let root = smoke.join("project");
    if root.exists() {
        let carries = am_config::read_company(&root)
            .ok()
            .and_then(|head| head.project_id)
            .is_some_and(|id| id.to_string() == SMOKE_PROJECT_ID);
        if carries {
            return Ok((root, false));
        }
        return Err(format!(
            "the smoke project at {} does not carry the id {SMOKE_PROJECT_ID} in its company.yaml, so it is not one this command made; delete the folder {} yourself, then run the command again to make a new one",
            root.display(),
            root.display()
        ));
    }
    am_config::create_project_from_template(Path::new(FIXTURE), &root, SMOKE_PROJECT_ID)
        .map_err(|e| format!("cannot make the smoke project: {e}"))?;
    Ok((root, true))
}

/// What the owner checks, and the Keychain entry that may exist.
fn checklist(out: &mut dyn Write, root: &Path) {
    let _ = writeln!(out, "\nagentic smoke-local: owner's checklist");
    for line in [
        "  [ ] the run succeeded (status above)",
        "  [ ] its output was schema-valid after at most one repair",
        "  [ ] one table_write row with its history (agentic status)",
        "  [ ] the Keychain gained no entry from this command",
        "  [ ] the audit shows egress only to 127.0.0.1 (the preflight's discovery GETs to 127.0.0.1 are not in the audit)",
    ] {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(
        out,
        "Keychain (from story 9.10): the first writer open of this project creates `backup-key:{SMOKE_PROJECT_ID}` (service `agentic-manager`). To remove it:\n  security delete-generic-password -s agentic-manager -a backup-key:{SMOKE_PROJECT_ID}\nThe next run then makes a new one."
    );
    let _ = writeln!(out, "Smoke project: {}", root.display());
    let _ = writeln!(
        out,
        "Append one dated line (date, server, model, result, notes) to docs/smoke-log.md."
    );
}
