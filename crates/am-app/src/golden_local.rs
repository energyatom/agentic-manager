//! `agentic golden-local <template folder> <workflow>` (story 3.13; owner,
//! 2026-12-03: the reference sample is never edited, golden-local copies
//! it): the golden run of a sample's flow on a real local model, with the
//! owner at the terminal.
//!
//! The command checks that the chosen reserved local Account answers on
//! loopback with its model (smoke's preflight), copies the template folder
//! into a new scratch project under the OS temp dir (never inside the
//! repository or the template), with a fresh UUIDv7 `project_id`, sets the
//! one local model on every model seat of the copy through am-config (its
//! fallbacks dropped), then drives the existing `run` and `gate` entry
//! points in this process. It adds no provider path, host or egress route,
//! never opens the key store and never runs in CI.
//!
//! Its variables are read here and nowhere else: [`MODEL_VAR`] names the
//! model (default [`DEFAULT_MODEL`]), [`ACCOUNT_VAR`] the reserved local
//! Account (`local-ollama` by default, or `local-lmstudio`; anything else
//! is refused), and the developer-only [`RAW_OPTION`] (`1`) hands the run a
//! [`FileRawStream`] made for the scratch project alone, which saves the raw
//! response of an odd local reply (DR-234).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::{Clock, EgressClient, ProjectId, ProjectIdentity, Terminal};
use am_engine::limits::ExecLimits;

use crate::cli::{EXIT_ERRORS, EXIT_OK, EXIT_USAGE};
use crate::providers::ProvidersFactory;
use crate::raw_stream::FileRawStream;
use crate::run::RunContext;
use crate::runtime::Places;
use crate::smoke::EnvVar;

/// The model every model seat of the scratch copy gets, unless
/// [`MODEL_VAR`] names another.
pub const DEFAULT_MODEL: &str = "qwen3.5:4b";
/// The reserved local Account used unless [`ACCOUNT_VAR`] names the other.
const DEFAULT_ACCOUNT: &str = "local-ollama";
/// The two reserved local Accounts golden-local may use.
const ACCOUNTS: [&str; 2] = ["local-ollama", "local-lmstudio"];
/// The variable naming the model.
const MODEL_VAR: &str = "AGENTIC_GOLDEN_MODEL";
/// The variable naming the reserved local Account.
const ACCOUNT_VAR: &str = "AGENTIC_GOLDEN_ACCOUNT";
/// The developer-only variable that turns the raw stream on (`1`).
const RAW_OPTION: &str = "AGENTIC_GOLDEN_RAW_STREAM";
/// How many times the owner's gate is asked at most while a step of the
/// run waits for a person.
const MAX_GATES: usize = 8;

const USAGE: &str =
    "usage: agentic golden-local <template folder> <workflow>  (run it in a terminal)";

/// What `agentic golden-local` runs with. `main` builds it with the owner's
/// real terminal, smoke's discovery client and the process environment;
/// tests pass am-testkit's fakes and a temporary `scratch_base`.
pub struct GoldenContext {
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
    /// Where the scratch project is made; `None` is the OS temp dir.
    pub scratch_base: Option<PathBuf>,
}

/// `agentic golden-local <template folder> <workflow>`. Exit 0 when the run
/// succeeded after the owner answered its gate; 1 when a server or model is
/// missing, the copy could not be made or the run did not succeed; 2 when
/// it refuses (wrong arguments, an Account other than the reserved local
/// ones, not a terminal, or `CI` set).
pub async fn golden_local(
    args: &[String],
    ctx: GoldenContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let GoldenContext {
        places,
        identity,
        terminal,
        providers,
        clock,
        limits,
        egress,
        var,
        scratch_base,
    } = ctx;
    let [template, workflow] = args else {
        let _ = writeln!(err, "agentic golden-local: {USAGE}");
        return EXIT_USAGE;
    };
    if var("CI").is_some_and(|ci| !ci.is_empty()) {
        let _ = writeln!(
            err,
            "agentic golden-local: never run in CI: it needs a real local model server and the owner at a terminal. Nothing was made or sent."
        );
        return EXIT_USAGE;
    }
    if !terminal.interactive() {
        let _ = writeln!(
            err,
            "agentic golden-local: runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because the run's gate is your decision. Nothing was made or sent; run the command yourself in a terminal."
        );
        return EXIT_USAGE;
    }
    let account = var(ACCOUNT_VAR)
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| DEFAULT_ACCOUNT.to_string());
    if !ACCOUNTS.contains(&account.as_str()) {
        let _ = writeln!(
            err,
            "agentic golden-local: {ACCOUNT_VAR} names `{account}`, but golden-local runs only on a reserved local Account: {} or {}. Nothing was made or sent.",
            ACCOUNTS[0], ACCOUNTS[1]
        );
        return EXIT_USAGE;
    }
    let model = var(MODEL_VAR)
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let wanted = am_config::ModelRef {
        account: account.clone(),
        model: model.clone(),
    };
    let template = Path::new(template);
    if let Err(words) = check_template(template, workflow) {
        let _ = writeln!(err, "agentic golden-local: {words}");
        return EXIT_ERRORS;
    }
    if let Err(words) = crate::smoke::preflight(egress, &wanted).await {
        let _ = writeln!(err, "agentic golden-local: {words}");
        return EXIT_ERRORS;
    }
    let (root, id) = match make_scratch(template, scratch_base, &account, &model) {
        Ok(made) => made,
        Err(words) => {
            let _ = writeln!(err, "agentic golden-local: {words}");
            return EXIT_ERRORS;
        }
    };
    let _ = writeln!(
        out,
        "agentic golden-local: scratch project: {}",
        root.display()
    );
    let layout = places.base.project(&id);
    let raw = (var(RAW_OPTION).as_deref() == Some("1"))
        .then(|| Arc::new(FileRawStream::for_project(layout.clone(), id)));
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
    let args = [workflow.clone(), "--project".into(), project.clone()];
    let mut code = crate::run::run_by_ref(&args, &run_ctx, out, err).await;
    // The terminal goes on to the gate; nothing else of the run context does.
    let RunContext { terminal, .. } = run_ctx;
    let mut gate_ctx = crate::gate::GateContext {
        places,
        identity,
        terminal: crate::gate::redacting_terminal(terminal),
        providers,
        clock,
        limits,
        raw_stream: sink(),
    };
    // The owner's gate, asked again while a step of the run waits for a
    // person (each gate continues the run to its next wait or its end).
    let mut asked = 0;
    while code == EXIT_OK && asked < MAX_GATES {
        match newest_run(&layout, workflow) {
            Some((_, status, true)) if status == "running" => {}
            _ => break,
        }
        asked += 1;
        let args = ["--project".to_string(), project.clone()];
        code = crate::gate::gate_by_ref(&args, &mut gate_ctx, out, err).await;
    }
    let finished = code == EXIT_OK
        && newest_run(&layout, workflow).is_some_and(|(_, status, _)| status == "succeeded");
    if let Some(raw) = &raw {
        for path in raw.written() {
            let _ = writeln!(
                out,
                "agentic golden-local: raw stream saved (untrusted, owner-only): {}",
                path.display()
            );
        }
        for why in raw.warnings() {
            let _ = writeln!(
                err,
                "agentic golden-local: warning: the raw stream was not saved: {why}"
            );
        }
    }
    checklist(out, &root, &account, &model);
    if finished {
        return EXIT_OK;
    }
    let _ = writeln!(
        err,
        "agentic golden-local: the run did not succeed; `agentic status --project {}` shows why, and `agentic gate --project {}` decides anything that waits.",
        root.display(),
        root.display()
    );
    EXIT_ERRORS
}

/// The template folder loads as a template and holds `workflow`.
fn check_template(template: &Path, workflow: &str) -> Result<(), String> {
    if !template.join("company.yaml").is_file() {
        return Err(format!(
            "{} is not a template folder (it has no company.yaml). Nothing was made or sent.",
            template.display()
        ));
    }
    let loaded = am_config::load_in(template, am_config::LoadOptions::template(template))
        .map_err(|e| format!("cannot read the template {}: {e}", template.display()))?;
    let snapshot = loaded.snapshot.as_ref().ok_or_else(|| {
        format!(
            "the template {} does not load; `agentic validate --template {}` shows why. Nothing was made or sent.",
            template.display(),
            template.display()
        )
    })?;
    if snapshot.workflows().contains_key(workflow) {
        return Ok(());
    }
    let known: Vec<&str> = snapshot.workflows().keys().map(String::as_str).collect();
    Err(format!(
        "the template {} has no workflow `{workflow}`; its workflows are: {}. Nothing was made or sent.",
        template.display(),
        known.join(", ")
    ))
}

/// A new scratch project: a fresh folder under `base` (the OS temp dir by
/// default; never inside the repository or the template), copied from
/// `template` with a fresh UUIDv7 id, every model seat set to `account`'s
/// `model` with no fallback.
fn make_scratch(
    template: &Path,
    base: Option<PathBuf>,
    account: &str,
    model: &str,
) -> Result<(PathBuf, ProjectId), String> {
    let base = base.unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    let base = base
        .canonicalize()
        .map_err(|e| format!("{}: {e}", base.display()))?;
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for inside in [template.to_path_buf(), repo] {
        if let Ok(inside) = inside.canonicalize()
            && base.starts_with(&inside)
        {
            return Err(format!(
                "the scratch folder {} lies inside {}; a scratch project is made only outside the repository and the template. Nothing was made or sent.",
                base.display(),
                inside.display()
            ));
        }
    }
    let id = ProjectId::mint();
    let root = base.join(format!("agentic-golden-local-{id}"));
    am_config::create_project_from_template(template, &root, &id.to_string())
        .map_err(|e| format!("cannot make the scratch project: {e}"))?;
    am_config::set_every_seat_model(&root, account, model).map_err(|e| {
        format!(
            "cannot set the model in the scratch project {}: {e}",
            root.display()
        )
    })?;
    Ok((root, id))
}

/// The newest run of `workflow` in the scratch project's journal, its
/// status and whether one of its steps waits for a person, read-only.
fn newest_run(layout: &am_domain::RuntimeLayout, workflow: &str) -> Option<(String, String, bool)> {
    let reader = am_store::Reader::open(&layout.state_db()).ok()?;
    let run = reader
        .runs()
        .ok()?
        .into_iter()
        .find(|r| r.workflow == workflow)?;
    let waiting = reader
        .steps(&run.id)
        .ok()?
        .iter()
        .any(|s| s.status == "waiting_human");
    Some((run.id, run.status, waiting))
}

/// What the owner checks (docs/3.13-golden-local-checklist.md), with the
/// scratch project's path.
fn checklist(out: &mut dyn Write, root: &Path, account: &str, model: &str) {
    let project = root.display();
    let _ = writeln!(
        out,
        "\nagentic golden-local: owner's checklist ({account}, {model})"
    );
    for line in [
        "  [ ] every step schema-valid after at most one repair",
        "  [ ] the journal shows only table_write and write_document offered to the model",
        "  [ ] the report's lineage names every seat with its model and cost",
        "  [ ] the review returned or approved; the gate was answered by you",
        "  [ ] `git status --short templates/` prints nothing",
    ] {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "Scratch project: {project}");
    let _ = writeln!(out, "  agentic status --project {project}");
    let _ = writeln!(out, "  agentic gate --project {project}");
    let _ = writeln!(
        out,
        "  agentic lineage <report version id> --project {project} --format markdown"
    );
    let _ = writeln!(
        out,
        "Send back the lines of docs/3.13-golden-local-checklist.md section 6."
    );
}
