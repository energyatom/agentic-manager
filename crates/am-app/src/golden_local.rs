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
//! fallbacks dropped; the workflow's reviewer seats may get another, below),
//! then drives the existing `run` and `gate` entry
//! points in this process. It adds no provider path, host or egress route,
//! never opens the key store and never runs in CI. Story 4.18a: the
//! template must lie under the repository's `templates/` or `fixtures/`
//! (real paths), since the scratch copy is approved as made.
//!
//! Its variables are read here and nowhere else: [`MODEL_VAR`] names the
//! model (default [`DEFAULT_MODEL`]), [`ACCOUNT_VAR`] the reserved local
//! Account (`local-ollama` by default, or `local-lmstudio`; anything else
//! is refused), and the developer-only [`RAW_OPTION`] (`1`) hands the run a
//! [`FileRawStream`] made for the scratch project alone, which saves the raw
//! response of an odd local reply (DR-234).
//!
//! Owner, 2026-12-07: [`REVIEWER_VAR`] names another model, on the same
//! Account, for the seats named in a `review:` of the workflow's hand-offs.
//! It is set on the whole seat in the scratch copy, so the seat's other steps
//! run on it too; every other model seat keeps the workers' model. The
//! preflight checks both.
//!
//! Story 4.21 (DR-275; AD-21's named Import call site, AD-23, AD-36):
//! `--seed-rows <file>` writes the file's test rows into the freshly made
//! scratch copy's table, and nowhere else, through the store's import row
//! command under `Actor::Import { source: "golden-local test rows" }`,
//! tainted at rest ([`seed_test_rows`]). The file names the table and its
//! rows (`{"table": "<id>", "rows": [{"row_id": "<uuid>", "data": {…}}]}`),
//! so no table or row noun lives here; every row is checked before any is
//! written, and a scratch root or runtime store inside the repository or the
//! template is refused. No other command seeds.
//!
//! Story 4.51 (DR-419; AD-32): when it ends, on success, failure and Ctrl-C
//! alike, the scratch project is taken off the projects this Mac knows. Its
//! folder and its runtime folder stay, so the commands it prints read the
//! run's journal; `agentic gate` opens the project, which records it again.
//!
//! Story 4.57 (DR-451): its prompts have no time limit, and the terminal bell
//! rings once per item, before its first prompt. A wait ended by Ctrl-C, a
//! signal or the end of input writes nothing and exits 1, and the last line
//! says the run is waiting and names the `agentic gate` command.
//!
//! Story 4.58 (DR-462): it never asks about a Draft. A run that succeeded
//! with only Drafts open exits 0, with a line for each that names the command
//! that dismisses it; any other open item exits 1. The bell rings only for an
//! item a run waits at.
//!
//! Story 4.13 (AD-33): `--record` leaves the owner-only record of the run
//! that `just release-check` reads ([`crate::golden_record`]): a pass only
//! when the command ends well after the run succeeded, a fail for any other
//! ending of a run that was made. The latest run of a commit counts.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::{Clock, EgressClient, InboxKind, ProjectId, ProjectIdentity, Terminal, shell};
use am_engine::limits::ExecLimits;

use crate::cli::{EXIT_ERRORS, EXIT_OK, EXIT_USAGE};
use crate::golden_record::{Outcome, SourceReader};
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
/// The variable naming the model of the workflow's reviewer seats.
const REVIEWER_VAR: &str = "AGENTIC_GOLDEN_REVIEWER_MODEL";
/// The variable naming the reserved local Account.
const ACCOUNT_VAR: &str = "AGENTIC_GOLDEN_ACCOUNT";
/// The developer-only variable that turns the raw stream on (`1`).
const RAW_OPTION: &str = "AGENTIC_GOLDEN_RAW_STREAM";
/// How many times the owner's gate is asked at most while a step of the
/// run waits for a person.
const MAX_GATES: usize = 8;

const USAGE: &str = "usage: agentic golden-local <template folder> <workflow> [--seed-rows <file>] [--record]  (run it in a terminal)";

/// The option asking for the run's record (story 4.13). `just golden-local`
/// alone passes it. The record names its template and workflow; which one
/// counts for a release is `release-check`'s to say.
const RECORD_OPTION: &str = "--record";

/// The option naming the seed file (story 4.21).
const SEED_OPTION: &str = "--seed-rows";

/// The source every seeded row's after-image names (story 4.21).
const SEED_SOURCE: &str = "golden-local test rows";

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
    /// The commit `--record` names and whether its tracked files are
    /// unchanged; read only with that option.
    pub source: SourceReader,
}

/// `agentic golden-local <template folder> <workflow>`. Exit 0 when the run
/// succeeded after the owner answered its gate and only Drafts wait; 1 when a
/// server or model is missing, the copy could not be made, the run did not
/// succeed, another item still waits or Ctrl-C came first; 2 when
/// it refuses (wrong arguments, an Account other than the reserved local
/// ones, not a terminal, or `CI` set).
pub async fn golden_local(
    args: &[String],
    ctx: GoldenContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut scratch = Scratch {
        base: ctx.places.base.clone(),
        made: None,
    };
    let code = golden_run(args, ctx, out, err, &mut scratch.made).await;
    // Story 4.51: however it ended, and with the project closed again.
    if let Err(why) = scratch.unregister() {
        let _ = writeln!(
            err,
            "agentic golden-local: warning: the scratch project stays among the projects this Mac knows: {why}"
        );
    }
    code
}

/// The scratch project once it is made, taken off the projects this Mac
/// knows at the latest when this is dropped (a panic).
struct Scratch {
    base: am_domain::RuntimeBase,
    made: Option<(PathBuf, ProjectId)>,
}

impl Scratch {
    fn unregister(&mut self) -> Result<(), crate::runtime::Refusal> {
        let Some((root, id)) = self.made.take() else {
            return Ok(());
        };
        crate::runtime::unregister(&self.base, id, |record| {
            if record.root.path == root {
                return Ok(());
            }
            Err(crate::runtime::Refusal(format!(
                "it is recorded at {}",
                record.root.path.display()
            )))
        })
        .map(|_| ())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = self.unregister();
    }
}

/// [`golden_local`] itself; `scratch` is set to the scratch project once it
/// is made.
async fn golden_run(
    args: &[String],
    ctx: GoldenContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
    scratch: &mut Option<(PathBuf, ProjectId)>,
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
        source,
    } = ctx;
    // Story 4.13: `--record`, given last, asks for the run's record.
    let (args, record) = match args {
        [rest @ .., option] if option == RECORD_OPTION => (rest, true),
        all => (all, false),
    };
    let (template, workflow, seed) = match args {
        [template, workflow] => (template, workflow, None),
        [template, workflow, option, file]
            if option == SEED_OPTION
                && !template.starts_with("--")
                && !workflow.starts_with("--") =>
        {
            (template, workflow, Some(PathBuf::from(file)))
        }
        _ => {
            let _ = writeln!(err, "agentic golden-local: {USAGE}");
            return EXIT_USAGE;
        }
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
    let reviewer_model = var(REVIEWER_VAR).filter(|m| !m.is_empty());
    let template = Path::new(template);
    // Story 4.18a, review round 1 of PR 213 (AD-15, AD-16): the scratch
    // copy's files become version 1 of its approved grant set with no
    // confirmation, so only a template the repository ships may be used.
    // Review round 2 (L3): every later step reads the path it resolved.
    let template = match shipped_template(template) {
        Ok(real) => real,
        Err(words) => {
            let _ = writeln!(err, "agentic golden-local: {words}");
            return EXIT_ERRORS;
        }
    };
    let template = template.as_path();
    let reviewing = match check_template(template, workflow) {
        Ok(reviewing) => reviewing,
        Err(words) => {
            let _ = writeln!(err, "agentic golden-local: {words}");
            return EXIT_ERRORS;
        }
    };
    if reviewer_model.is_some() && reviewing.is_empty() {
        let _ = writeln!(
            err,
            "agentic golden-local: {REVIEWER_VAR} is set, but no hand-off of the workflow `{workflow}` has a `review:` by a seat with a model, so no seat would run on it; unset it. Nothing was made or sent."
        );
        return EXIT_ERRORS;
    }
    // Story 4.21: the seed file is read and every row checked before
    // anything is made.
    let seed_table = match seed.as_deref().map(read_seed) {
        Some(Err(words)) => {
            let _ = writeln!(err, "agentic golden-local: {words}");
            return EXIT_ERRORS;
        }
        Some(Ok(file)) => Some(file.table),
        None => None,
    };
    let mut wanted = vec![(MODEL_VAR, &model)];
    if let Some(other) = reviewer_model.as_ref().filter(|m| **m != model) {
        wanted.push((REVIEWER_VAR, other));
    }
    for (variable, name) in wanted {
        let wanted = am_config::ModelRef {
            account: account.clone(),
            model: name.clone(),
        };
        if let Err(words) = crate::smoke::preflight(egress.clone(), &wanted).await {
            // With two models, the words say which one is meant.
            let which = match (&reviewer_model, variable) {
                (None, _) => String::new(),
                (Some(_), REVIEWER_VAR) => format!("the reviewer model ({REVIEWER_VAR}): "),
                (Some(_), _) => format!("the workers' model ({MODEL_VAR}): "),
            };
            let _ = writeln!(err, "agentic golden-local: {which}{words}");
            return EXIT_ERRORS;
        }
    }
    // Story 4.13: the commit is read before anything is made, so a run whose
    // record could not name it never starts.
    let start = match record.then(|| source()) {
        None => None,
        Some(Ok(state)) => {
            if !state.clean {
                let _ = writeln!(
                    err,
                    "agentic golden-local: warning: tracked files are changed, so `just release-check` will refuse this run's record; commit or undo them first if this run is for a release."
                );
            }
            Some(state)
        }
        Some(Err(why)) => {
            let _ = writeln!(
                err,
                "agentic golden-local: the commit for the record cannot be read: {why}. Nothing was made or sent."
            );
            return EXIT_ERRORS;
        }
    };
    let reviewer = reviewer_model.as_deref().map(|m| (reviewing.as_slice(), m));
    // Story 4.51: from here a Ctrl-C never ends the process with the scratch
    // project still known. The run and the gate watch for their own.
    let watcher = crate::stop_watch::Watcher::install();
    let (root, id) = match make_scratch(template, scratch_base, &account, &model, reviewer) {
        Ok(made) => made,
        Err(words) => {
            let _ = writeln!(err, "agentic golden-local: {words}");
            return EXIT_ERRORS;
        }
    };
    *scratch = Some((root.clone(), id));
    let _ = writeln!(
        out,
        "agentic golden-local: scratch project: {}",
        root.display()
    );
    if let Some(reviewer_model) = &reviewer_model {
        let _ = writeln!(out, "{}", reviewer_line(&reviewing, reviewer_model, &model));
    }
    if let Some(seed) = &seed {
        match seed_test_rows(&places, identity.as_ref(), &root, template, seed) {
            Ok(n) => {
                // The table read when the file was checked (no second read).
                let table = seed_table.clone().unwrap_or_default();
                let _ = writeln!(
                    out,
                    "agentic golden-local: seeded {n} test rows into table {table} of the scratch copy"
                );
            }
            Err(words) => {
                let _ = writeln!(err, "agentic golden-local: {words}");
                return EXIT_ERRORS;
            }
        }
    }
    // Story 4.18a (owner question 2): the scratch copy is the app's own
    // create from the template the owner named here, so its files as made
    // are version 1 of its approved grant set (reason `create`).
    if let Err(words) =
        crate::grant_hold::baseline_created(&places, identity.as_ref(), &root, "scratch project")
    {
        let _ = writeln!(err, "agentic golden-local: {words}");
        return EXIT_ERRORS;
    }
    if watcher.token().is_cancelled() {
        let _ = writeln!(
            err,
            "agentic golden-local: interrupted before the run started; no run was made."
        );
        return EXIT_ERRORS;
    }
    drop(watcher);
    let layout = places.base.project(&id);
    let user_places = places.clone();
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
    if let Some(start) = &start
        && let Err(why) = crate::golden_record::forget(&user_places, &start.sha)
    {
        let _ = writeln!(
            err,
            "agentic golden-local: an older record of this commit is in the way: {why}. No run was made."
        );
        return EXIT_ERRORS;
    }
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
    // Story 4.57 (DR-451): it waits with no time limit, and rings.
    let mut waiting = crate::gate::Waiting::default();
    let mut asked = 0;
    while code == EXIT_OK && asked < MAX_GATES {
        match newest_run(&layout, workflow) {
            Some((_, status, true)) if status == "running" => {}
            _ => break,
        }
        asked += 1;
        let args = ["--project".to_string(), project.clone()];
        code = crate::gate::gate_by_ref(&args, &mut gate_ctx, &mut waiting, out, err).await;
    }
    let succeeded =
        newest_run(&layout, workflow).is_some_and(|(_, status, _)| status == "succeeded");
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
    let models = match &reviewer_model {
        Some(reviewer) => format!("workers {model}, reviewer {reviewer}"),
        None => model.clone(),
    };
    checklist(out, &root, &account, &models, seed.is_some());
    let drafts = succeeded.then(|| only_drafts(&layout)).flatten();
    // Story 4.13: the record, a pass only for the one ending that is one.
    if let Some(start) = &start
        && let Some((run_id, ..)) = newest_run(&layout, workflow)
    {
        let one_model = reviewer_model.as_ref().is_none_or(|r| *r == model);
        let mut passed = code == EXIT_OK && drafts.is_some();
        if passed {
            let unfinished = crate::golden_record::unfinished(&layout.state_db(), &run_id);
            let why = match unfinished {
                Ok(steps) if steps.is_empty() => None,
                Ok(steps) => Some(format!("not every step succeeded: {}", steps.join(", "))),
                Err(why) => Some(why),
            };
            if let Some(why) = why {
                passed = false;
                let _ = writeln!(
                    err,
                    "agentic golden-local: the run succeeded, but it is no pass for a release: {why}"
                );
            }
        }
        let written = crate::golden_record::write(
            &user_places,
            &layout.state_db(),
            &Outcome {
                start,
                end: source().ok(),
                model: if one_model { &model } else { &models },
                template,
                workflow,
                run_id: &run_id,
                passed,
            },
        );
        match written {
            Ok(path) => {
                let _ = writeln!(
                    out,
                    "agentic golden-local: record ({}): {}",
                    if passed { "pass" } else { "fail" },
                    path.display()
                );
            }
            Err(why) => {
                let _ = writeln!(
                    err,
                    "agentic golden-local: the run's record was not written, so `just release-check` cannot see this run: {why}"
                );
                if passed {
                    return EXIT_ERRORS;
                }
            }
        }
    }
    if let Some(drafts) = drafts {
        for draft in drafts {
            let _ = writeln!(
                out,
                "agentic golden-local: Draft item {} waits for you; dismiss it with {}.",
                draft.id,
                gate_command(&draft.id, &root)
            );
        }
        if code == EXIT_OK {
            return EXIT_OK;
        }
        // DR-480: the error (a late Ctrl-C, or one while hand-offs were
        // delivered) is printed already; the run itself has not failed.
        let _ = writeln!(
            err,
            "agentic golden-local: the run succeeded, but golden-local ended with the error above; {} shows the run.",
            shell::agentic("status", "--project", &root, "")
        );
        return EXIT_ERRORS;
    }
    // Story 4.26 (AD-42 *Escalation to a person*): a run that waits at the
    // owner's Review item has not failed; it says so, and how to answer it.
    if code == EXIT_OK
        && let Some(item) = waiting_review_item(&layout, workflow)
    {
        let _ = writeln!(
            out,
            "agentic golden-local: the run is waiting for your Review item {item}, which was skipped until the answer loop ended; answer it with {}.",
            shell::agentic("gate", "--project", &root, "")
        );
        return EXIT_OK;
    }
    // Story 4.57 (DR-451): a wait the owner ended is not a failed run.
    if let Some(words) = still_waits(&layout, workflow, waiting.ended_at.as_deref(), &root) {
        let _ = writeln!(err, "agentic golden-local: {words}");
        return EXIT_ERRORS;
    }
    let _ = writeln!(
        err,
        "agentic golden-local: the run did not succeed; {} shows why, and {} decides anything that waits.",
        shell::agentic("status", "--project", &root, ""),
        shell::agentic("gate", "--project", &root, "")
    );
    EXIT_ERRORS
}

/// A seat named in a `review:` of the workflow's hand-offs that has a model.
struct Reviewing {
    seat: String,
    /// The workflow's steps the seat runs itself.
    steps: Vec<String>,
}

/// The line that says which seats run on the reviewer's model: the whole
/// seat does, so a reviewer's own steps are named.
fn reviewer_line(reviewing: &[Reviewing], reviewer_model: &str, model: &str) -> String {
    let seats: Vec<String> = reviewing
        .iter()
        .map(|r| {
            if r.steps.is_empty() {
                r.seat.clone()
            } else {
                format!(
                    "{} (the whole seat: its own steps {} run on it too)",
                    r.seat,
                    r.steps.join(", ")
                )
            }
        })
        .collect();
    format!(
        "agentic golden-local: reviewer model {reviewer_model} on seat {}; every other model seat runs {model}",
        seats.join(", ")
    )
}

/// Story 4.18a, review round 1 of PR 213 (AD-15, AD-16; owner question 2):
/// the template's real path (links and `..` resolved) lies under the
/// `templates/` or `fixtures/` folder of the repository this binary was
/// built from (also resolved), or golden-local refuses before anything is
/// made, approved, run or sent: its scratch copy is approved as made, so
/// it may come only from a template the repository ships. Returns that
/// resolved path, the one every later step reads (review round 2, L3: never
/// the name given, whose links could point elsewhere by then).
fn shipped_template(template: &Path) -> Result<PathBuf, String> {
    let refused = || {
        format!(
            "golden-local runs only a template the repository ships, a folder under its templates/ or fixtures/ (links and `..` resolved), because the scratch copy it makes is approved as made; {} is not one. Nothing was made or sent.",
            template.display()
        )
    };
    let real = template.canonicalize().map_err(|_| refused())?;
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let shipped = ["templates", "fixtures"]
        .iter()
        .filter_map(|dir| repo.join(dir).canonicalize().ok())
        .any(|dir| real != dir && real.starts_with(&dir));
    if shipped { Ok(real) } else { Err(refused()) }
}

/// The template folder loads as a template and holds `workflow`; returns the
/// workflow's reviewer seats that have a model, each once, by id.
fn check_template(template: &Path, workflow: &str) -> Result<Vec<Reviewing>, String> {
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
            "the template {} does not load; {} shows why. Nothing was made or sent.",
            shell::shown_path(template),
            shell::agentic("validate", "--template", template, "")
        )
    })?;
    if let Some(found) = snapshot.workflows().get(workflow) {
        let seats: std::collections::BTreeSet<&String> = found
            .steps
            .iter()
            .filter_map(|s| s.handoff.as_ref()?.review.as_ref())
            .map(|r| &r.seat)
            .filter(|id| snapshot.seats().get(*id).is_some_and(|s| s.model.is_some()))
            .collect();
        return Ok(seats
            .into_iter()
            .map(|seat| Reviewing {
                seat: seat.clone(),
                steps: found
                    .steps
                    .iter()
                    .filter(|s| s.seat.as_ref() == Some(seat) || s.seats.contains(seat))
                    // A gate calls no model.
                    .filter(|s| s.gate.is_none())
                    .map(|s| s.id.clone())
                    .collect(),
            })
            .collect());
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
/// `model` with no fallback, and then each of `reviewer`'s seats to its
/// model.
fn make_scratch(
    template: &Path,
    base: Option<PathBuf>,
    account: &str,
    model: &str,
    reviewer: Option<(&[Reviewing], &str)>,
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
    let cannot = |e: String| {
        format!(
            "cannot set the model in the scratch project {}: {e}",
            root.display()
        )
    };
    am_config::set_every_seat_model(&root, account, model).map_err(cannot)?;
    if let Some((reviewing, reviewer_model)) = reviewer {
        let seats: Vec<String> = reviewing.iter().map(|r| r.seat.clone()).collect();
        let set =
            am_config::set_seat_models(&root, &seats, account, reviewer_model).map_err(cannot)?;
        if set != seats {
            return Err(cannot(format!(
                "the reviewer model reached {set:?}, not every reviewer seat {seats:?}"
            )));
        }
    }
    Ok((root, id))
}

/// The newest run of `workflow` in the scratch project's journal, its
/// status and whether it waits for a person (a step `waiting_human`, or,
/// story 4.26, an open Review item on a held hand-off), read-only.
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
        .any(|s| s.status == "waiting_human")
        || open_review_item(&reader, &run.id).is_some();
    Some((run.id, run.status, waiting))
}

/// The open Review item of run `run_id`, if any.
fn open_review_item(reader: &am_store::Reader, run_id: &str) -> Option<String> {
    reader
        .inbox_items(run_id)
        .ok()?
        .into_iter()
        .find(|i| i.kind == am_domain::InboxKind::Review && i.status == "open")
        .map(|i| i.id)
}

/// Story 4.26: the open Review item an escalated AI review of the newest
/// run of `workflow` waits at, while that run is still running. Review
/// round 1: only an escalated one; any other open item (a plain gate's)
/// keeps the "did not succeed" ending.
fn waiting_review_item(layout: &am_domain::RuntimeLayout, workflow: &str) -> Option<String> {
    let (run, status, _) = newest_run(layout, workflow)?;
    if status != "running" {
        return None;
    }
    let reader = am_store::Reader::open(&layout.state_db()).ok()?;
    let steps = reader.steps(&run).ok()?;
    reader
        .inbox_items(&run)
        .ok()?
        .into_iter()
        .filter(|i| i.kind == am_domain::InboxKind::Review && i.status == "open")
        .find(|i| {
            steps
                .iter()
                .find(|s| Some(s.id.as_str()) == i.step_run_id.as_deref())
                .is_some_and(|s| reader.review_escalated(&run, &s.step_key).unwrap_or(false))
        })
        .map(|i| i.id)
}

/// The scratch project's open Inbox items; `None` when they cannot be read.
fn open_items(layout: &am_domain::RuntimeLayout) -> Option<Vec<am_store::InboxItemRow>> {
    am_store::Reader::open(&layout.state_db())
        .ok()?
        .open_items()
        .ok()
}

/// Story 4.58 (DR-462): the open Drafts, when no other item is open.
fn only_drafts(layout: &am_domain::RuntimeLayout) -> Option<Vec<am_store::InboxItemRow>> {
    let open = open_items(layout)?;
    let only = open.iter().all(|i| i.kind == InboxKind::Draft);
    only.then_some(open)
}

/// The command that decides the item `id` of the scratch project at `root`.
fn gate_command(id: &str, root: &Path) -> String {
    shell::agentic(&format!("gate {id}"), "--project", root, "")
}

/// The last words when an item other than a Draft still waits (stories 4.57
/// and 4.58): the wait at `ended_at` was ended with nothing written while the
/// newest run of `workflow` waits for the person, at that item or at the open
/// one that holds it (a Failure, say, holds no run); or that run succeeded.
/// `None` for any other run.
fn still_waits(
    layout: &am_domain::RuntimeLayout,
    workflow: &str,
    ended_at: Option<&str>,
    root: &Path,
) -> Option<String> {
    let (run, status, _) = newest_run(layout, workflow)?;
    let mut open = open_items(layout)?;
    // The item asked last comes first.
    open.sort_by_key(|i| Some(i.id.as_str()) != ended_at);
    match status.as_str() {
        "running" if ended_at.is_some() => {
            let at = open
                .iter()
                .find(|i| i.run_id == run && crate::gate::holds_run(i.kind))?;
            Some(format!(
                "the run is waiting for you at {} item {}; answer it with {}.",
                at.kind.title(),
                at.id,
                gate_command(&at.id, root)
            ))
        }
        "succeeded" => {
            let at = open.iter().find(|i| i.kind != InboxKind::Draft)?;
            Some(format!(
                "the run succeeded, and {} item {} still waits for you; answer it with {}.",
                at.kind.title(),
                at.id,
                gate_command(&at.id, root)
            ))
        }
        _ => None,
    }
}

/// What the owner checks (docs/3.13-golden-local-checklist.md), with the
/// scratch project's path; `models` names the model, or both.
fn checklist(out: &mut dyn Write, root: &Path, account: &str, models: &str, seeded: bool) {
    let _ = writeln!(
        out,
        "\nagentic golden-local: owner's checklist ({account}, {models})"
    );
    for line in [
        "  [ ] every step schema-valid after at most one repair",
        "  [ ] the journal shows only table_write and write_document offered to the model",
        "  [ ] the report's lineage names every seat with its model and cost",
        "  [ ] the review returned or approved, or escalated to your Review item; the gate was answered by you",
        "  [ ] `git status --short templates/` prints nothing",
    ] {
        let _ = writeln!(out, "{line}");
    }
    if seeded {
        let _ = writeln!(
            out,
            "  [ ] the scratch copy's table holds the seeded test rows (tainted, Import); the sample never does"
        );
    }
    let _ = writeln!(out, "Scratch project: {}", shell::shown_path(root));
    for (command, after) in [
        ("status", ""),
        ("gate", ""),
        ("lineage <report version id>", " --format markdown"),
    ] {
        // A line of its own, so without the backticks.
        let line = match shell::shell_path(root) {
            Some(project) => format!("agentic {command} --project {project}{after}"),
            None => shell::agentic(command, "--project", root, after),
        };
        let _ = writeln!(out, "  {line}");
    }
    let _ = writeln!(
        out,
        "Send back the lines of docs/3.13-golden-local-checklist.md section 5."
    );
}

/// A seed file, checked: its table and its rows (row id, data as JSON
/// object text).
struct SeedFile {
    table: String,
    rows: Vec<(uuid::Uuid, String)>,
}

/// Reads and checks the seed file at `path` (story 4.21): JSON holding a
/// `table` id and a non-empty `rows` array, each row a UUID `row_id` (each
/// once) and `data` a JSON object within the store's row caps. Every row is
/// checked here, before any is written. The words name the file or a row
/// id, never a row's data.
fn read_seed(path: &Path) -> Result<SeedFile, String> {
    let shown = path.display();
    let text = std::fs::read_to_string(path).map_err(|e| {
        format!("cannot read the seed file {shown}: {e}. Nothing was made or sent.")
    })?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        format!(
            "the seed file {shown} is not JSON (line {}, column {}). Nothing was made or sent.",
            e.line(),
            e.column()
        )
    })?;
    let Some(table) = value
        .get("table")
        .and_then(|t| t.as_str())
        .filter(|t| !t.is_empty())
    else {
        return Err(format!(
            "the seed file {shown} names no `table`. Nothing was made or sent."
        ));
    };
    let Some(listed) = value
        .get("rows")
        .and_then(|r| r.as_array())
        .filter(|r| !r.is_empty())
    else {
        return Err(format!(
            "the seed file {shown} holds no `rows` (a non-empty array of {{\"row_id\", \"data\"}}). Nothing was made or sent."
        ));
    };
    let mut rows: Vec<(uuid::Uuid, String)> = Vec::with_capacity(listed.len());
    for (n, row) in listed.iter().enumerate() {
        let Some(id) = row.get("row_id").and_then(|i| i.as_str()) else {
            return Err(format!(
                "row {} of the seed file {shown} has no `row_id`. Nothing was made or sent.",
                n + 1
            ));
        };
        let Ok(row_id) = uuid::Uuid::parse_str(id) else {
            return Err(format!(
                "row id `{id}` in the seed file {shown} is not a UUID. Nothing was made or sent."
            ));
        };
        if rows.iter().any(|(r, _)| *r == row_id) {
            return Err(format!(
                "row id `{id}` appears twice in the seed file {shown}. Nothing was made or sent."
            ));
        }
        let Some(data) = row.get("data").and_then(|d| d.as_object()) else {
            return Err(format!(
                "row `{id}` in the seed file {shown} has `data` that is not a JSON object of columns. Nothing was made or sent."
            ));
        };
        let data_json = serde_json::Value::Object(data.clone()).to_string();
        if data_json.len() > am_store::ROW_MAX_BYTES || data.len() > am_store::ROW_MAX_COLUMNS {
            return Err(format!(
                "row `{id}` in the seed file {shown} is over a row's caps ({} bytes, {} columns). Nothing was made or sent.",
                am_store::ROW_MAX_BYTES,
                am_store::ROW_MAX_COLUMNS
            ));
        }
        rows.push((row_id, data_json));
    }
    Ok(SeedFile {
        table: table.to_string(),
        rows,
    })
}

/// Whether `path` (made or not) lies inside the folder `dir`, both taken
/// as their real paths: the nearest existing ancestor of `path` is
/// resolved and the rest joined back.
fn lies_inside(path: &Path, dir: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(path),
            Err(_) => return true,
        }
    };
    let mut rest = Vec::new();
    let mut at = absolute.as_path();
    loop {
        if let Ok(real) = at.canonicalize() {
            let mut real = real;
            for part in rest.iter().rev() {
                real.push(part);
            }
            return real.starts_with(&dir);
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                at = parent;
            }
            // No ancestor resolves (a `..` part, say): refused, never
            // judged by the raw path (review round 2, fail closed).
            _ => return true,
        }
    }
}

/// Story 4.21 (DR-275; AD-21's named Import call site): writes the seed
/// file's test rows into the table of the scratch project at `root`, and
/// returns how many. Refused in words, with nothing made, opened or
/// written, when `root` or its runtime store (`places`' state db for the
/// project) lies inside the repository or `template`, when the file is
/// missing or bad, or when the project has no such table. Each row is an
/// insert through the store's import row command under
/// `Actor::Import { source: "golden-local test rows" }`, tainted at rest.
pub fn seed_test_rows(
    places: &Places,
    identity: &dyn ProjectIdentity,
    root: &Path,
    template: &Path,
    seed: &Path,
) -> Result<usize, String> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Also the repository the template lies in, as found on disk (the
    // nearest ancestor holding `.git`), whatever checkout built this binary.
    let checkout = template.canonicalize().ok().and_then(|t| {
        t.ancestors()
            .find(|a| a.join(".git").exists())
            .map(Path::to_path_buf)
    });
    let mut forbidden = vec![
        (template, "the template"),
        (repo.as_path(), "the repository"),
    ];
    if let Some(checkout) = &checkout {
        forbidden.push((checkout.as_path(), "the repository"));
    }
    for (inside, what) in forbidden.iter().copied() {
        if lies_inside(root, inside) {
            return Err(format!(
                "the project {} lies inside {what}; test rows are seeded only into a scratch copy outside the repository and the template. Nothing was written.",
                root.display()
            ));
        }
    }
    let file = read_seed(seed)?;
    let id = am_config::read_company(root)
        .map_err(|e| format!("cannot read the project {}: {e}", root.display()))?
        .project_id
        .ok_or_else(|| {
            format!(
                "the project {} has no project_id, so it is no scratch copy golden-local made. Nothing was written.",
                root.display()
            )
        })?;
    let layout = places.base.project(&id);
    let db = layout.state_db();
    for (inside, what) in forbidden.iter().copied() {
        if lies_inside(&db, inside) {
            return Err(format!(
                "the project's runtime store {} would lie inside {what}; test rows are seeded only into a scratch copy's own runtime store. Nothing was written.",
                db.display()
            ));
        }
    }
    let loaded = am_config::load_in(root, am_config::LoadOptions::project(None))
        .map_err(|e| format!("cannot read the project {}: {e}", root.display()))?;
    let snapshot = loaded.snapshot.as_ref().ok_or_else(|| {
        format!(
            "the project {} does not load; {} shows why. Nothing was written.",
            shell::shown_path(root),
            shell::agentic("validate", "--project", root, "")
        )
    })?;
    if !snapshot.tables().contains_key(&file.table) {
        return Err(format!(
            "the seed file {} names the table `{}`, which the scratch project does not declare. Nothing was written.",
            seed.display(),
            file.table
        ));
    }
    let req = crate::runtime::OpenRequest {
        root: root.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened = crate::runtime::open_project(places, identity, &req, &mut crate::run::NoQuestion)
        .map_err(|e| format!("cannot open the scratch project {}: {e}", root.display()))?;
    let writer = opened.store.writer();
    let actor = am_domain::Actor::Import {
        source: SEED_SOURCE.into(),
    };
    let mut written = 0;
    for (row_id, data_json) in file.rows {
        writer
            .apply_row_import(
                actor.clone(),
                am_store::RowImport {
                    table_id: file.table.clone(),
                    row_id,
                    data_json,
                },
            )
            .map_err(|e| {
                format!(
                    "cannot seed row `{row_id}` into the scratch copy's table `{}` ({written} written): {e}",
                    file.table
                )
            })?;
        written += 1;
    }
    drop(opened);
    Ok(written)
}

#[cfg(test)]
mod tests {
    /// Story 12.43 (DR-622): the command for a template that does not load
    /// takes its folder as one plain argument, or is not given.
    #[test]
    fn the_templates_validate_command_pastes_as_it_is() {
        for (name, quoted) in [
            ("with space", Some("with space")),
            ("it's; $(x) `y`", Some("it'\\''s; $(x) `y`")),
            ("line\nbreak", None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let template = dir.path().join(name);
            std::fs::create_dir(&template).unwrap();
            std::fs::write(template.join("company.yaml"), "schema_version: 1\n").unwrap();
            let Err(words) = super::check_template(&template, "x") else {
                panic!("it must not load");
            };
            assert!(words.contains("does not load"), "{words}");
            let Some(quoted) = quoted else {
                assert!(words.contains("line\\nbreak"), "{words}");
                assert!(!words.contains('\n') && !words.contains('`'), "{words}");
                continue;
            };
            let parent = dir.path().display();
            let command = format!("`agentic validate --template '{parent}/{quoted}'`");
            assert!(words.contains(&command), "{words}");
        }
    }

    /// Story 4.21 (review round 2): a path none of whose ancestors resolves
    /// (a `..` past a missing folder) is taken as inside, never judged by
    /// its raw text, so seeding fails closed; an existing folder outside is
    /// outside, and one inside is inside.
    #[test]
    fn a_path_that_does_not_resolve_is_taken_as_inside() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();

        assert!(super::lies_inside(&dir.path().join("missing/.."), &repo));
        assert!(!super::lies_inside(&elsewhere.join("new"), &repo));
        assert!(super::lies_inside(&repo.join("a/b"), &repo));
    }
}
