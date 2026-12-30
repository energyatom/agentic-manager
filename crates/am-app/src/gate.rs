//! `agentic gate [<item id>] [--project <folder>]` (epic 3 story 4; AD-8,
//! AD-10, AD-13, AD-15, AD-16, AD-28, AD-36): the owner decides the
//! project's open Inbox items on an interactive terminal, and the runs the
//! decisions free go on in the foreground.
//!
//! A decision is a CLI-class act (AD-15), so the checks run in this order,
//! and the first that fails is what the owner reads:
//!
//! 1. usage (exit 2): no flag decides anything (`--yes`, `--approve` and
//!    every other option are usage errors; AD-15: no auto-approve);
//! 2. stdin and stdout are both an interactive terminal (the `Terminal`
//!    port; [`crate::terminal::interactive`] in the binary): else refused,
//!    nothing read and the project not opened;
//! 3. no stdio MCP server and no Source with `render: true` is enabled in
//!    the project's files (a program that runs as the owner could type
//!    here, AD-13); a file with an error fails closed. The decisions then
//!    belong in the app's Inbox;
//! 4. the project opens as `agentic run` opens it (its lock, migrations,
//!    the marker), refused in words while `agentic serve` holds it
//!    (Question 6);
//! 5. for approve and return only, before anything is written: `agentic
//!    run`'s checks on the snapshot the run pinned (no outside change, no
//!    pending config migration, no config error, no owner child in it, its
//!    hash equal to the run's pin, a plan and providers for the steps still
//!    to run; Question 2), read as the server's pin check reads them
//!    ([`crate::serving::current_snapshot`]); and the run could go on
//!    (`am_engine::run::ready_to_go_on`: no other step running, no call
//!    unsettled or tool call in flight; review R2). Reject and dismiss
//!    need none of them.
//!
//! Each open item (Review, then Question, then Failure, then Draft; oldest
//! first) is shown on the terminal with its id, run, workflow, step and
//! attempt, the engine's words and, for a Review, the returns so far and
//! the output it carries (model text); for a Draft (story 3.21), its
//! document id and version and the Markdown it carries (model text, never
//! rendered): every line behind the prefix `  | `, every hidden
//! character (a control character but newline and tab, a format,
//! separator or tag character) shown as `\u{XXXX}` with a count line, and
//! runs of blank lines collapsed (review R7). A tainted Review says, above that output and again at the
//! choice, that it came from untrusted content, and approving it needs the
//! item's id typed back (owner condition 2; AD-15's v0.1 clause lets the CLI
//! resolve it until the Inbox UI arrives, story 6.7, which turns
//! [`cli_may_resolve`] into a refusal).
//!
//! Every answer is typed, read with a 10-minute limit (none when
//! golden-local asks, story 4.57), after whatever was
//! typed ahead of the prompt is dropped (review R9); only a line ended by
//! Return answers (R11): `a` approve, `r`
//! return (past `max_returns` a warning first, confirmed by `y`; then the
//! note), `j` reject (confirmed by typing `reject`), `d` dismiss (a
//! Failure or a Draft; a Draft takes nothing else, story 3.21, owner Q8),
//! `answer` (a Question; then the answer), `s` skip. An empty line asks the
//! same prompt again (story 4.29, DR-317), except at a page pause (Return:
//! the next page) and the optional note (Return: none). Anything else,
//! Ctrl-C, the end of input or the time limit writes nothing for that item;
//! Ctrl-C, the end of input and the limit also end the command (exit 1). `Terminal::interrupted` is asked just before each
//! write.
//!
//! A decision is recorded as You (Reviewer) through the store's one
//! Human-only command (a return's note is shown back as recorded; a note
//! the store refuses ends the command, R8); then a Review's run goes on in
//! the foreground ([`am_engine::run::continue_run`]; a reject is applied
//! without a model step), and an item it raises (the gate again after a
//! return) is shown in the same session. A Ctrl-C (or SIGTERM, SIGHUP,
//! SIGQUIT) while the run works cancels it (R10). A Question's answer is recorded, and its step goes on
//! by the step that asked. Exit 0 when every typed decision was
//! recorded and each continued run succeeded, waits again or ended by the
//! owner's reject; 1 on a refusal, an interrupt, a time-out or a continued
//! run that failed otherwise (past `max_returns` included); 2 for usage.

use std::collections::{BTreeSet, VecDeque};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use am_domain::{
    Clock, Decision, HumanActor, InboxKind, ProjectIdentity, QuestionChoice, REVIEWER_HAT,
    Terminal, TerminalError,
};
use am_engine::run::{RunError, RunPlan, continue_run};
use am_engine::stop::{StopBy, asked_through};
use am_store::{InboxItemRow, Reader, RunRow};

use crate::cli::{EXIT_ERRORS, EXIT_OK};
use crate::run::{NoQuestion, PinnedAccounts, ProvidersFactory, RunWiring, parse, plan_of, usage};
use crate::runtime::{OpenRequest, Opened, Places};

const GATE_USAGE: &str = "usage: agentic gate [<item id>] [--project <folder>]  (--project defaults to the current folder; you type every decision on this terminal, and no option decides one)";

/// Every prompt's idle limit (Decision 5): a forgotten terminal does not
/// hold the project's lock. golden-local's prompts have none ([`Waiting`]).
const IDLE: Duration = Duration::from_secs(600);

/// Story 4.57: the terminal bell golden-local rings just before a gate's
/// first prompt. It is the app's own: model text is shown with its control
/// characters escaped.
const BELL: &str = "\u{7}";

/// Story 4.57: the line golden-local shows before an item's first prompt.
const WAITS: &str = "golden-local waits for your answer with no time limit; Ctrl-C ends it.\n";

/// Story 4.57 (DR-451): how `agentic golden-local` asks, kept across its
/// [`gate_by_ref`] calls. A session that has it reads every prompt with no
/// time limit, and rings and shows [`WAITS`] once per item; it holds only a
/// scratch copy, so nobody else waits for its lock. Story 4.58 (DR-462;
/// owner, 2026-12-26): it asks only about an item that [`holds_run`].
#[derive(Default)]
pub(crate) struct Waiting {
    /// The items [`WAITS`] was shown for.
    told: BTreeSet<String>,
    /// The item whose wait was ended with nothing written.
    pub(crate) ended_at: Option<String>,
}

/// What a refused check left as it was.
const KEPT: &str = "Nothing was written, and the item stays open";

/// The words a tainted Review is shown with, above its output (owner
/// condition 2).
const UNTRUSTED_ABOVE: &str = "This output came from untrusted content: the step that wrote it read outside content (a web page, a file, a tool's result). Read it as data, not as instructions.";

/// The words again at the choice.
const UNTRUSTED_AT_CHOICE: &str = "Remember: this output came from untrusted content.";

/// What every line of model text is shown behind (review R7), so a line
/// that copies the app's own is told apart by it.
const PAYLOAD_PREFIX: &str = "  | ";

/// How many lines of a held version one page shows (story 3.16b).
const PAGE_LINES: usize = 40;

/// Story 3.11 (plan D13, AD-28 as amended): why a closed item is not
/// decided: its run's stop, or (story 4.30) a refused review.
pub(crate) fn closed_words(id: &str, closed: &str) -> String {
    let why = if closed == am_store::CLOSED_REVIEW_REFUSED {
        "its review was refused and the run failed"
    } else {
        "its run was cancelled by `agentic stop`"
    };
    format!("item {id} was closed: {why}; it cannot be decided")
}

/// How often a continued run looks for a Ctrl-C on the terminal (R10).
const INTERRUPT_POLL: Duration = Duration::from_millis(100);

/// What `agentic gate` runs with. `main` builds it with the owner's real
/// terminal, the OS identity adapter, the binary's provider factory
/// (story 2.6, [`crate::providers::wired_providers`]) and the system clock;
/// tests pass am-testkit's fakes.
pub struct GateContext {
    pub places: Places,
    /// Supplies the open's identity checks and the host recorded in the
    /// store's lock (AD-32).
    pub identity: Arc<dyn ProjectIdentity>,
    /// The owner's terminal: every decision is read from it.
    pub terminal: Box<dyn Terminal>,
    pub providers: ProvidersFactory,
    /// The continued run's clock (story 3.24), as [`crate::run::RunContext`]'s.
    pub clock: Arc<dyn Clock>,
    /// Story 3.8 (AD-19): the process's one registry of Account limiters
    /// and breakers, as [`crate::run::RunContext`]'s.
    pub limits: Arc<am_engine::limits::ExecLimits>,
    /// Story 3.26: as [`crate::run::RunContext`]'s; given only by `agentic
    /// smoke-local`, and used for the smoke project alone.
    pub raw_stream: Option<Arc<dyn am_domain::RawStreamSink>>,
}

/// Story 3.16: the held hand-off delivery a Review item reviews, if it is a
/// hand-off's review.
fn held_hand_off(
    reader: &Reader,
    item: &InboxItemRow,
) -> Result<Option<am_store::DeliveryRow>, String> {
    Ok(reader
        .deliveries_of_run(&item.run_id)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|d| {
            Some(d.from_step_run.as_str()) == item.step_run_id.as_deref()
                && d.review.as_deref() == Some("held")
        }))
}

/// The returns counted so far against a Review item's `max_returns`: its
/// step gate's (3.4), or a hand-off review gate's (3.16, D9).
fn returns_so_far(reader: &Reader, item: &InboxItemRow, key: &str) -> Result<u32, String> {
    let returns = if held_hand_off(reader, item)?.is_some() {
        reader.returns_of_gate(&item.run_id, key)
    } else {
        reader.returns_at(&item.run_id, key)
    };
    returns.map_err(|e| e.to_string())
}

/// Story 4.26 (AD-42 *Escalation to a person*): whether a Review item is a
/// hand-off's whose AI review escalated to the person (their returns are
/// not counted against `max_returns`).
fn escalated(reader: &Reader, item: &InboxItemRow, key: &str) -> Result<bool, String> {
    if held_hand_off(reader, item)?.is_none() {
        return Ok(false);
    }
    reader
        .review_escalated(&item.run_id, key)
        .map_err(|e| e.to_string())
}

/// Whether the CLI resolves an item that carries untrusted content (AD-15,
/// amended 2026-11-19; Question 5). In v0.1 it does, with the item's id
/// typed back; from the build that serves the Inbox UI (story 6.7) this is
/// the one place that refuses it and points at the app.
fn cli_may_resolve(_item: &InboxItemRow) -> bool {
    true
}

/// `agentic gate [<item id>] [--project <folder>]`: `args` are the words
/// after `gate`. See the module docs for the checks, the choices and the
/// exit codes. Everything about an item and every prompt goes to the
/// terminal; `run <id> <status>` of a continued run to `out`; refusals to
/// `err`.
///
/// Story 2.5, review round 1, I4 (AD-17): `out`, `err` and the terminal
/// pass through the redaction layer, as `agentic accounts`'s do, so an
/// item's payload or a step output is shown only redacted.
pub async fn gate(
    args: &[String],
    mut ctx: GateContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    ctx.terminal = Box::new(crate::logging::RedactingTerminal::new(ctx.terminal));
    gate_redacted(args, &mut ctx, None, &mut out, &mut err).await
}

/// Story 3.13: `terminal` wrapped as [`gate`] wraps its own, for a caller
/// that keeps a [`GateContext`] across [`gate_by_ref`] calls.
pub(crate) fn redacting_terminal(terminal: Box<dyn Terminal>) -> Box<dyn Terminal> {
    Box::new(crate::logging::RedactingTerminal::new(terminal))
}

/// Story 3.13: `agentic gate` on a context the caller keeps, so
/// `agentic golden-local` asks again on the same terminal while a step of
/// its run waits for a person. The caller wraps the terminal once with
/// [`redacting_terminal`], as [`gate`] does. Story 4.57: it asks as
/// [`Waiting`] says.
pub(crate) async fn gate_by_ref(
    args: &[String],
    ctx: &mut GateContext,
    waiting: &mut Waiting,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let mut out = crate::logging::Redacting::new(out);
    let mut err = crate::logging::Redacting::new(err);
    gate_redacted(args, ctx, Some(waiting), &mut out, &mut err).await
}

async fn gate_redacted(
    args: &[String],
    ctx: &mut GateContext,
    waiting: Option<&mut Waiting>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let (only, project) = match parse(args) {
        Ok((positional, project)) => match positional.as_slice() {
            [] => (None, project),
            [id] => (Some(id.clone()), project),
            _ => return usage(err, GATE_USAGE, "gate takes at most one item id"),
        },
        Err(why) => return usage(err, GATE_USAGE, &why),
    };
    match session(only.as_deref(), &project, ctx, waiting, out, err).await {
        Ok(code) => code,
        Err(words) => {
            let _ = writeln!(err, "agentic: {words}");
            EXIT_ERRORS
        }
    }
}

/// Checks 2 to 4, then the items. The open project (its marker, then the
/// store's lock) is dropped when this returns.
async fn session(
    only: Option<&str>,
    project: &Path,
    ctx: &mut GateContext,
    waiting: Option<&mut Waiting>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, String> {
    if !ctx.terminal.interactive() {
        return Err(
            "`agentic gate` runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because every decision is yours and only you type it. Nothing was read and the project was not opened; run the command yourself in a terminal".into(),
        );
    }
    if !project.is_dir() {
        return Err(format!(
            "the project folder {} does not exist. Nothing was read",
            project.display()
        ));
    }
    no_owner_child(project)?;
    let held = || {
        crate::runtime::find_runtime(&ctx.places, project)
            .ok()
            .is_some_and(|layout| am_store::lock_is_held(&layout))
    };
    let serve_words = || {
        format!(
            "the project {} is open in another process, as `agentic serve` holds it while it runs; stop `agentic serve` (or that process), then run `agentic gate` again. Nothing was read or written",
            project.display()
        )
    };
    if held() {
        return Err(serve_words());
    }
    let req = OpenRequest {
        root: project.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened = match crate::runtime::open_project(
        &ctx.places,
        ctx.identity.as_ref(),
        &req,
        &mut NoQuestion,
    ) {
        Ok(opened) => opened,
        Err(_) if held() => return Err(serve_words()),
        Err(e) => {
            return Err(format!(
                "cannot open the project {}: {e}. Nothing was read or written",
                project.display()
            ));
        }
    };
    // Story 3.11 review R2: SIGINT, SIGTERM, SIGHUP or SIGQUIT stops the
    // run this gate continues at its next safe point. Installed as soon as
    // the project is held, then the lock record is marked `gate`,
    // stoppable.
    let watcher = crate::stop_watch::Watcher::install();
    watcher.mark(&opened.layout, am_store::HolderRole::Gate);
    for line in &opened.lines {
        let _ = writeln!(out, "agentic: project {}: {line}", project.display());
    }
    let root = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    // Story 3.16 (owner Q3): a person's hand-off review past its due time
    // is expired before anything is shown, so it is never decided.
    let now = am_store::ts(ctx.clock.now());
    for item in am_engine::review::expire_overdue(&opened.store, &now)
        .map_err(|e| format!("overdue reviews could not be expired: {e}"))?
    {
        let _ = writeln!(
            out,
            "agentic: review item {item} expired: its review timed out, so its run failed"
        );
    }
    let mut gate = Gate {
        ctx,
        waiting,
        opened: &opened,
        root: &root,
        project,
        out,
        err,
        code: EXIT_OK,
        current: String::new(),
        watcher: &watcher,
    };
    gate.decide_all(only).await
}

/// Check 3: no child that runs as the owner is enabled in the project's
/// files (AD-13, AD-15); a file with an error fails closed.
fn no_owner_child(project: &Path) -> Result<(), String> {
    let found = am_config::owner_children(project);
    if !found.enabled.is_empty() {
        return Err(format!(
            "`agentic gate` decides nothing from the command line while {}: a program that runs as you could type here. Decide the items in the app's Inbox instead (`agentic open --item <id>` arrives with the app's UI), or remove or disable it first. Nothing was read or written",
            found.enabled.join("; ")
        ));
    }
    if found.broken.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} {}, so `agentic gate` cannot tell whether the project enables a program that runs as you, and decides nothing from the command line. Nothing was read or written; run `agentic validate {}` to see each error with its fix, and `agentic status` for any notice about schedules paused meanwhile",
        found.broken.join(", "),
        if found.broken.len() == 1 {
            "has an error"
        } else {
            "have errors"
        },
        project.display()
    ))
}

/// Text from a model (or typed) as the terminal shows it in one line: every
/// hidden character (a control character but newline and tab, a format,
/// separator or tag character; `am_domain::text`) written as `\u{XXXX}`,
/// so it never drives, hides or reorders what the owner reads (Decision
/// 5, review R7).
pub(crate) fn neutralised(text: &str) -> String {
    am_domain::text::escape_hidden(text).0
}

/// How many columns a payload segment holds after its prefix (review S3).
const SEGMENT_COLUMNS: usize = 72;

/// What one tab is shown as (review S3): exactly four spaces.
const TAB: &str = "    ";

/// The columns `c` takes: 2 in the common wide ranges (CJK, Hangul,
/// fullwidth forms, the wide emoji blocks), 1 otherwise (review S3). A
/// terminal narrower than the prefix plus 72 columns can still wrap a
/// segment (a residual, recorded in the plan).
fn columns(c: char) -> usize {
    match u32::from(c) {
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// Text as the terminal shows it, line by line (reviews R7, S3): every
/// hidden character escaped as `\u{XXXX}`, each tab as four spaces, a run
/// of blank lines (empty after `trim`) shown as one, and each line cut
/// into segments of at most [`SEGMENT_COLUMNS`] columns, every segment
/// behind [`PAYLOAD_PREFIX`]; an escape is never cut between two segments.
/// The lines, and how many characters were escaped.
fn segmented(text: &str) -> (String, usize) {
    let mut out = String::new();
    let mut hidden = 0;
    let mut after_blank = false;
    for line in text.split('\n') {
        let blank = line.trim().is_empty();
        if blank && after_blank {
            continue;
        }
        after_blank = blank;
        // The pieces a segment is made of: an escape is one piece.
        let mut pieces: Vec<(String, usize)> = Vec::new();
        for c in line.chars() {
            if c == '\t' {
                pieces.extend(TAB.chars().map(|space| (space.to_string(), 1)));
            } else if am_domain::text::is_hidden(c) {
                hidden += 1;
                let escape = format!("\\u{{{:04X}}}", u32::from(c));
                let width = escape.len();
                pieces.push((escape, width));
            } else {
                pieces.push((c.to_string(), columns(c)));
            }
        }
        let mut segment = String::new();
        let mut used = 0;
        for (piece, width) in pieces {
            if used + width > SEGMENT_COLUMNS && used > 0 {
                out.push_str(PAYLOAD_PREFIX);
                out.push_str(&segment);
                out.push('\n');
                segment.clear();
                used = 0;
            }
            segment.push_str(&piece);
            used += width;
        }
        out.push_str(PAYLOAD_PREFIX);
        out.push_str(&segment);
        out.push('\n');
    }
    (out, hidden)
}

/// Untrusted text as the terminal shows it, redacted first and then
/// [`segmented`] behind [`PAYLOAD_PREFIX`] (story 4.11: an import's text).
pub(crate) fn untrusted_lines(text: &str) -> String {
    segmented(&am_domain::redaction::redact(text)).0
}

/// Model text as the terminal shows it ([`segmented`]), then the end of
/// the output and, when any character was escaped, one line saying how
/// many. Story 2.5, review round 1, I4 (AD-17): the text is redacted before
/// it is cut into segments, so no secret is split across two of them.
pub(crate) fn payload_block(text: &str) -> String {
    let (mut out, hidden) = segmented(&am_domain::redaction::redact(text));
    out.push_str("  --- end of the output ---\n");
    if hidden > 0 {
        out.push_str(&format!(
            "  {hidden} hidden or control characters in this output are shown as \\u{{XXXX}}\n"
        ));
    }
    out
}

/// One line of words read from a row (an item's title or body; review
/// S7): hidden characters escaped as in a payload, and a newline or a tab
/// too, so it stays one line.
pub(crate) fn one_line(text: &str) -> String {
    neutralised(text)
        .replace('\n', "\\u{000A}")
        .replace('\t', "\\u{0009}")
}

/// Story 3.10: the key `agentic gate` reads for a Question's choice. Story
/// 3.14: a fan-in Question's choices are typed by their ids.
fn choice_key(choice: QuestionChoice) -> &'static str {
    match choice {
        QuestionChoice::UseFallback => "f",
        QuestionChoice::SplitInput => "p",
        QuestionChoice::ContinueWithFinished
        | QuestionChoice::RetryBranches
        | QuestionChoice::FailRun => choice.as_str(),
    }
}

/// The order items are shown in: Review, Question, Failure, Draft, then the
/// kinds this version does not resolve; oldest first within each.
fn urgency(kind: InboxKind) -> u8 {
    match kind {
        InboxKind::Review => 0,
        InboxKind::Question => 1,
        InboxKind::Failure => 2,
        InboxKind::Draft => 3,
        _ => 4,
    }
}

/// Whether a run waits at an open item of `kind`.
pub(crate) fn holds_run(kind: InboxKind) -> bool {
    !matches!(
        kind,
        InboxKind::Draft | InboxKind::Failure | InboxKind::Proposal
    )
}

/// Story 4.3: a Budget ask's words on where its cap is raised: once in the
/// app, or in the config file and key of the breach's scope.
fn raise_words(reader: &Reader, item: &InboxItemRow, run: &RunRow) -> Result<String, String> {
    use am_store::CapScope;
    let breach = reader
        .budget_breaches(&item.run_id)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|b| b.item_id == item.id);
    let Some(b) = breach else {
        return Ok("  Raise it once in the app.\n".into());
    };
    let seat =
        |key: &str| format!("seats/{}.md", one_line(&b.scope_key)) + &format!(" (`budget.{key}`)");
    // Story 12.25: a load has ended, so its own caps are raised in the file
    // alone; `raise_once_reach` names it.
    if b.load_source.is_some()
        && matches!(
            CapScope::parse(&b.scope),
            Some(CapScope::Run | CapScope::SeatRun)
        )
    {
        return Ok(format!("  {}\n", one_line(&am_store::raise_once_reach(&b))));
    }
    let workflow = |key: &str| {
        let wf = match CapScope::parse(&b.scope) {
            Some(CapScope::WorkflowWeek | CapScope::WorkflowMonth) => b.scope_key.clone(),
            _ => run.workflow.clone(),
        };
        format!("workflows/{}.yaml (`caps.{key}`)", one_line(&wf))
    };
    let cap = match CapScope::parse(&b.scope) {
        Some(CapScope::SeatRun) => Some(seat(if run_is_manual(reader, &item.run_id) {
            "per_run"
        } else {
            "per_run` or `budget.scheduled_per_run"
        })),
        Some(CapScope::SeatWeek) => Some(seat("per_week")),
        Some(CapScope::SeatMonth) => Some(seat("per_month")),
        Some(CapScope::Run) => Some(workflow(if run_is_manual(reader, &item.run_id) {
            "per_run"
        } else {
            "per_run` or `caps.scheduled_per_run"
        })),
        Some(CapScope::WorkflowWeek) => Some(workflow("per_week")),
        Some(CapScope::WorkflowMonth) => Some(workflow("per_month")),
        Some(CapScope::CompanyWeek) => Some("company.yaml (`budget.per_week`)".to_string()),
        Some(CapScope::Step | CapScope::Call) | None => None,
        // Story 4.15: a chain cap is never raised once; only in the file.
        Some(CapScope::Chain) => {
            let reach = one_line(&am_store::raise_once_reach(&b));
            return Ok(format!(
                "  Raise the cap in company.yaml (`max_chain_spend`), or leave the run stopped.\n  {reach}\n"
            ));
        }
    };
    // Owner answer Q3 (2026-12-12): how far a raise reaches, with the
    // period's last day.
    // Story 4.31 (owner question): a run's call or step count cap is never
    // raised once; only in the workflow's file, for later runs.
    if b.unit == am_store::CapUnit::Count {
        let key = if CapScope::parse(&b.scope) == Some(CapScope::Step) {
            "max_steps_per_run"
        } else {
            "max_calls_per_run"
        };
        let reach = one_line(&am_store::raise_once_reach(&b));
        return Ok(format!(
            "  Raise the cap in {}, or leave the run stopped.\n  {reach}\n",
            workflow(key)
        ));
    }
    let reach = one_line(&am_store::raise_once_reach(&b));
    Ok(match cap {
        Some(place) => {
            format!("  Raise it once in the app, or raise the cap in {place}.\n  {reach}\n")
        }
        None => format!("  Raise it once in the app; this cap has no config key yet.\n  {reach}\n"),
    })
}

/// Whether the run was started by hand (its cap is `caps.per_run` alone).
fn run_is_manual(reader: &Reader, run_id: &str) -> bool {
    reader
        .run_origin(run_id)
        .ok()
        .flatten()
        .is_none_or(|o| o.origin == "manual")
}

/// Story 4.10: the line a tainted-origin Proposal is shown with.
const TAINTED_ORIGIN_LINE: &str = "Made by a step that read untrusted content, so it can never be applied; dismiss it, or start your own edit from it in the app.";

/// Story 4.33a: the line an ordinary Proposal is shown with. Story 4.33b
/// (PR 201 review L6): it says what is true: only a signed-in app window
/// applies or re-proposes (the UI-class routes); this terminal dismisses.
const ORDINARY_PROPOSAL_LINE: &str =
    "Only a signed-in app window can apply or re-propose it (Inbox); Dismiss works here.";

/// Story 4.33a: the line a person's re-proposal (no step run) is shown with.
const REPROPOSED_LINE: &str = "This Proposal was re-proposed by a person; no step made it.";

/// Story 4.33a (DR-368): the line a Proposal item without its record is
/// shown with.
const ORPHAN_PROPOSAL_LINE: &str =
    "This Proposal item holds no Proposal record, so its change is not shown; dismiss it.";

/// The story a kind's decisions arrive with (Question 3).
fn later_story(kind: InboxKind) -> Option<&'static str> {
    match kind {
        // Story 3.21 (owner Q8): a Draft is dismissed, as a Failure is;
        // story 4.3: a Budget ask is left stopped here, raised in the app;
        // story 4.8: an Approval is denied here, approved in the app; story
        // 4.10: a Proposal is dismissed here, never applied.
        InboxKind::Proposal
        | InboxKind::Approval
        | InboxKind::Review
        | InboxKind::Question
        | InboxKind::Failure
        | InboxKind::Draft
        | InboxKind::BudgetAsk => None,
    }
}

/// ` --project <folder>` for a printed command, quoted when the folder holds
/// a space or a shell character, so the command pastes as is.
pub(crate) fn project_flag(folder: &Path) -> String {
    let folder = folder.display().to_string();
    if folder
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+@:,".contains(c))
    {
        format!(" --project {folder}")
    } else {
        format!(" --project '{}'", folder.replace('\'', "'\\''"))
    }
}

/// How one item ended.
enum Next {
    /// Go on with the next item.
    Go,
    /// End the command with this code (an interrupt, a time-out, the end of
    /// input, a refusal).
    Stop(i32),
}

/// One `agentic gate` session on an open project.
struct Gate<'a> {
    ctx: &'a mut GateContext,
    /// Story 4.57: given by golden-local alone.
    waiting: Option<&'a mut Waiting>,
    opened: &'a Opened,
    root: &'a Path,
    project: &'a Path,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    /// The exit code so far.
    code: i32,
    /// The item being shown, for the time-out line.
    current: String,
    /// Story 3.11 review R2: the stop watcher, whose token every run this
    /// gate continues is driven under.
    watcher: &'a crate::stop_watch::Watcher,
}

impl Gate<'_> {
    fn show(&mut self, text: &str) {
        self.ctx.terminal.show(text);
    }

    /// Story 4.1, Q8 addendum: the open notices (not tied to a run), read
    /// only, before the items; shown only when there is one. Each with its
    /// title, the app's words and its untrusted detail behind the payload
    /// prefix, redacted and with hidden characters escaped. Nothing here
    /// decides or dismisses a notice.
    fn show_notices(&mut self) -> Result<(), String> {
        let notices = self.reader()?.open_notices().map_err(|e| e.to_string())?;
        if notices.is_empty() {
            return Ok(());
        }
        let mut text = String::from("Notices (read only; nothing to decide here):\n");
        for n in &notices {
            text.push_str(&format!(
                "\nNotice {} ({}), {}\n{}\n{}\n",
                one_line(&n.id),
                one_line(&n.created_at),
                one_line(&n.title),
                one_line(&n.body),
                "  The config check found:",
            ));
            let (detail, hidden) = segmented(&am_domain::redaction::redact(
                am_store::person_words(&n.detail),
            ));
            text.push_str(&detail);
            if hidden > 0 {
                text.push_str(&format!(
                    "  {hidden} hidden or control characters here are shown as \\u{{XXXX}}\n"
                ));
            }
        }
        text.push('\n');
        self.show(&text);
        Ok(())
    }

    /// One answer to `prompt`: story 4.29 (DR-317, owner 2026-12-11), an
    /// empty line answers nothing, so the same prompt is asked again, once
    /// per empty line; the item is never skipped or left for the next one.
    /// Only prompts where Return has its own stated meaning (the next page,
    /// no note) read with [`Gate::ask_once`].
    fn ask(&mut self, prompt: &str) -> Result<String, i32> {
        loop {
            let line = self.ask_once(prompt)?;
            if !line.trim().is_empty() {
                return Ok(line);
            }
        }
    }

    /// Story 4.57: golden-local's wait at the current item ends with nothing
    /// written.
    fn wait_ended(&mut self) {
        if let Some(waiting) = self.waiting.as_deref_mut() {
            waiting.ended_at = Some(self.current.clone());
        }
    }

    /// One typed line, within the idle limit (golden-local has none, and
    /// rings before an item's first prompt); `Err` is the
    /// code the command ends with, after saying why. What was typed ahead of the prompt is
    /// dropped first (review R9), and only a line ended by Return answers
    /// (R11: a partial line then the end of input is `Closed`).
    fn ask_once(&mut self, prompt: &str) -> Result<String, i32> {
        // Story 3.11 review R2: a stop asked before this prompt ends the
        // command, with nothing written.
        if self.watcher.token().is_cancelled() {
            let _ = writeln!(
                self.err,
                "agentic: gate: stopped ({}); nothing was written for this item",
                self.stop_cause().as_str()
            );
            self.wait_ended();
            return Err(EXIT_ERRORS);
        }
        self.ctx.terminal.discard_typed_ahead();
        let limit = match self.waiting.as_deref_mut() {
            Some(waiting) => {
                if waiting.told.insert(self.current.clone()) {
                    self.ctx.terminal.show(BELL);
                    self.ctx.terminal.show(WAITS);
                }
                None
            }
            None => Some(IDLE),
        };
        self.show(prompt);
        match self.ctx.terminal.read_line(limit) {
            Ok(line) => Ok(line),
            Err(e) => {
                self.wait_ended();
                let timed_out = matches!(e, TerminalError::TimedOut);
                let why = match e {
                    TerminalError::Interrupted => "interrupted (Ctrl-C)".to_string(),
                    TerminalError::TimedOut => "nothing was typed within 10 minutes".to_string(),
                    TerminalError::Closed => "the terminal's input ended".to_string(),
                    TerminalError::Io(why) => format!("the terminal cannot be read: {why}"),
                };
                self.show("\n");
                let _ = writeln!(
                    self.err,
                    "agentic: gate: {why}; nothing was written for this item"
                );
                if timed_out && !self.current.is_empty() {
                    let item = &self.current;
                    let flag = if self.project == Path::new(".") {
                        String::new()
                    } else {
                        project_flag(self.root)
                    };
                    let _ = writeln!(
                        self.err,
                        "agentic: gate: item {item} is still waiting in the Inbox and nothing was decided; answer it with `agentic gate {item}{flag}`"
                    );
                }
                Err(EXIT_ERRORS)
            }
        }
    }

    /// The kind of the item `id` as its waiting line names it (a Review when
    /// it cannot be read).
    fn kind_of(&self, id: &str) -> &'static str {
        self.reader()
            .ok()
            .and_then(|r| r.inbox_item(id).ok().flatten())
            .map_or(InboxKind::Review, |i| i.kind)
            .title()
    }

    /// Story 3.11 review R12, owner answer 2026-12-02: how a stop was asked
    /// for: `agentic stop` only when the watcher took its stop request;
    /// anything else is an interrupt.
    fn stop_cause(&self) -> StopBy {
        self.watcher.asked().unwrap_or(StopBy::Interrupt)
    }

    /// Asked just before a write: a Ctrl-C that no read reported ends the
    /// command with nothing written.
    fn interrupted(&mut self) -> bool {
        if self.watcher.token().is_cancelled() || self.ctx.terminal.interrupted() {
            let _ = writeln!(
                self.err,
                "agentic: gate: interrupted (Ctrl-C); nothing was written for this item"
            );
            self.wait_ended();
            return true;
        }
        false
    }

    fn reader(&self) -> Result<Reader, String> {
        self.opened
            .store
            .reader()
            .map_err(|e| format!("cannot read the project's store: {e}"))
    }

    /// The open items, in the order they are shown (one, when named).
    fn open_items(&self, only: Option<&str>) -> Result<VecDeque<String>, String> {
        let reader = self.reader()?;
        if let Some(id) = only {
            return match reader.inbox_item(id).map_err(|e| e.to_string())? {
                // Story 3.11 (D13): a closed item is never decided.
                Some(InboxItemRow {
                    id,
                    closed: Some(closed),
                    ..
                }) => Err(closed_words(&id, &closed)),
                Some(item) if item.status == "open" => Ok(VecDeque::from([item.id])),
                Some(item) => Err(format!(
                    "Inbox item {id} is resolved already ({} by {}); nothing was written",
                    item.decision.map(Decision::as_str).unwrap_or("?"),
                    item.resolver()
                        .map(|by| by.describe())
                        .unwrap_or_else(|| "an unknown resolver".into())
                )),
                None => Err(format!(
                    "this project has no Inbox item {id}; nothing was written"
                )),
            };
        }
        let mut items = reader.open_items().map_err(|e| e.to_string())?;
        items.sort_by(|a, b| {
            (urgency(a.kind), &a.created_at).cmp(&(urgency(b.kind), &b.created_at))
        });
        // Story 4.58: golden-local asks only where a run waits.
        if self.waiting.is_some() {
            items.retain(|i| holds_run(i.kind));
        }
        Ok(items.into_iter().map(|i| i.id).collect())
    }

    async fn decide_all(&mut self, only: Option<&str>) -> Result<i32, String> {
        if only.is_none() {
            self.show_notices()?;
        }
        let mut queue = self.open_items(only)?;
        if queue.is_empty() {
            // golden-local's queue leaves out the items no run waits at,
            // which may be open.
            if self.waiting.is_none() {
                self.show("No Inbox item is open.\n");
            }
            return Ok(EXIT_OK);
        }
        while let Some(id) = queue.pop_front() {
            let reader = self.reader()?;
            let Some(item) = reader.inbox_item(&id).map_err(|e| e.to_string())? else {
                continue;
            };
            if item.status != "open" || item.closed.is_some() {
                continue;
            }
            match self.decide(&reader, &item, &mut queue).await? {
                Next::Go => {}
                Next::Stop(code) => return Ok(code),
            }
        }
        Ok(self.code)
    }

    /// Shows `item` and reads one decision on it.
    async fn decide(
        &mut self,
        reader: &Reader,
        item: &InboxItemRow,
        queue: &mut VecDeque<String>,
    ) -> Result<Next, String> {
        self.current = item.id.clone();
        let run = reader
            .run(&item.run_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Inbox item {} names no run", item.id))?;
        let steps = reader.steps(&item.run_id).map_err(|e| e.to_string())?;
        let (key, attempt) = steps
            .iter()
            .find(|s| Some(s.id.as_str()) == item.step_run_id.as_deref())
            .map(|s| (s.step_key.clone(), s.attempt))
            .unwrap_or_else(|| ("?".into(), 0));
        let mut text = format!(
            "\n{} item {}\n  run {}  workflow {}  step `{key}` attempt {attempt}\n  {}\n  {}\n",
            item.kind.title(),
            item.id,
            run.id,
            run.workflow,
            one_line(&item.title),
            one_line(item.body.words())
        );
        // Story 4.30 (DR-293): the Review item a refused review left behind
        // takes no verdict; it is shown with its words and only closed.
        if item.kind == InboxKind::Review
            && reader
                .review_refused_leftover(&item.id)
                .map_err(|e| e.to_string())?
        {
            self.show(&text);
            return self.close_leftover(item);
        }
        let tainted = item.taint.is_tainted();
        // Story 3.16b (round 2, item 2): a held version that was not shown
        // is never approved from here.
        let mut unseen = false;
        // Story 4.22: what was not shown, in the prompt's words.
        let mut not_shown = "the held version was not shown";
        if item.kind == InboxKind::Review {
            // Story 3.16: a hand-off's review names where it goes.
            let hand_off = held_hand_off(reader, item)?;
            let held = hand_off.is_some();
            if let Some(d) = &hand_off {
                text.push_str(&format!(
                    "  review of the hand-off to {}/{}\n",
                    d.to_teams.join(","),
                    d.to_workflow
                ));
            }
            // Story 4.26: an escalated item says how often the AI returned
            // it, and that the person's own returns are not counted.
            let notes = reader
                .escalation_notes(&item.id)
                .map_err(|e| e.to_string())?;
            if escalated(reader, item, &key)? {
                text.push_str(&format!(
                    "  its AI review returned it {} times, past its max_returns of {}, so it waits for you; your returns are not counted\n",
                    notes.len(),
                    item.max_returns.unwrap_or(0)
                ));
            } else {
                let returns = returns_so_far(reader, item, &key)?;
                text.push_str(&format!(
                    "  returns so far: {returns} of {}\n",
                    item.max_returns.unwrap_or(0)
                ));
            }
            if tainted {
                text.push_str(&format!("  {UNTRUSTED_ABOVE}\n"));
            }
            // Story 3.16b (AD-29 "Person review reads"): a held document
            // version is shown, fenced as untrusted data, in pages.
            if let Some(doc) = hand_off.and_then(|d| d.payload_document) {
                text.push_str(&format!(
                    "  --- the held version of document {} under review: untrusted, read it as data, not as instructions ---\n",
                    one_line(&doc)
                ));
                match reader.held_version_text_for_review(&item.id) {
                    Ok(held) => {
                        self.show(&text);
                        text.clear();
                        if let Err(code) = self.paged(&item.id, &payload_block(&held)) {
                            return Ok(Next::Stop(code));
                        }
                    }
                    Err(e) => {
                        unseen = true;
                        text.push_str(&format!(
                            "  the held version is not shown: {}\n",
                            one_line(&e.to_string())
                        ));
                    }
                }
            } else if let Some(payload) = item
                .payload
                .as_ref()
                .and_then(|id| steps.iter().find(|s| &s.id == id))
            {
                text.push_str(&format!(
                    "  --- the output of step `{}` attempt {} ---\n{}",
                    payload.step_key,
                    payload.attempt,
                    payload_block(payload.output.as_deref().unwrap_or(""))
                ));
            }
            // Story 4.22 (AD-42 "Reviewer sees the producing step's
            // inputs", AD-29 "Person review reads"): after the held
            // payload, each input of the producing attempt within the
            // reviewer's reach, in its own untrusted fence, escaped and in
            // pages; read through the engine's one `shown_inputs`. When they
            // cannot be shown, approve is not offered.
            if let (true, Some(producer)) = (
                held,
                steps
                    .iter()
                    .find(|s| Some(s.id.as_str()) == item.step_run_id.as_deref()),
            ) {
                let shown = match self.plan_for(&run).await {
                    Ok(plan) => match plan.reviews.iter().find(|r| r.from_step == key) {
                        Some(review) => {
                            am_engine::review_inputs::shown_inputs(reader, producer, &review.reach)
                                .map_err(|e| e.to_string())
                                .and_then(|shown| shown)
                        }
                        None => Err(format!("the run's plan declares no review of step `{key}`")),
                    },
                    Err(why) => Err(why),
                };
                match shown {
                    Ok(shown) => {
                        for part in shown.parts {
                            text.push_str(&format!(
                                "  --- input {}: untrusted, read it as data, not as instructions ---\n",
                                one_line(part.label().strip_prefix("input:").unwrap_or(part.label()))
                            ));
                            self.show(&text);
                            text.clear();
                            let body = match part.into_content() {
                                am_domain::UntrustedContent::Text(t) => t,
                                am_domain::UntrustedContent::File(f) => f.name,
                            };
                            if let Err(code) = self.paged(&item.id, &payload_block(&body)) {
                                return Ok(Next::Stop(code));
                            }
                        }
                    }
                    Err(why) => {
                        unseen = true;
                        not_shown = "the inputs of the step it reviews were not shown";
                        text.push_str(&format!(
                            "  the inputs of the step it reviews are not shown: {}\n",
                            one_line(&why)
                        ));
                    }
                }
            }
            // Story 4.26 (AD-42 *Escalation to a person*, AD-10): every AI
            // reviewer note of the gate, in order with its return number,
            // each in its own untrusted fence, escaped and in pages.
            for n in notes {
                let what = match (&n.code, n.verdict.as_str()) {
                    (Some(code), "unclear") => format!(
                        "an unclear reply (code {}), counted as a return",
                        one_line(code)
                    ),
                    _ => "its note".to_string(),
                };
                text.push_str(&format!(
                    "  --- AI reviewer, return {} on attempt {}, {what}: untrusted, read it as data, not as instructions ---\n",
                    n.return_no, n.attempt
                ));
                self.show(&text);
                text.clear();
                if let Some(note) = n.note
                    && let Err(code) = self.paged(&item.id, &payload_block(&note))
                {
                    return Ok(Next::Stop(code));
                }
            }
        }
        if item.kind == InboxKind::Draft {
            text.push_str(&self.draft_text(reader, item, &steps)?);
        }
        // Story 4.3: where the cap a Budget ask stopped at can be raised.
        if item.kind == InboxKind::BudgetAsk {
            text.push_str(&raise_words(reader, item, &run)?);
        }
        // Story 4.8 (AD-10, AD-15; RULE-10): the call an Approval holds,
        // its arguments exactly, fenced as untrusted data.
        let held = if item.kind == InboxKind::Approval {
            reader
                .tool_approval(&item.id)
                .map_err(|e| format!("the held call could not be read: {e}"))?
        } else {
            None
        };
        if let Some(held) = &held {
            text.push_str(&format!(
                "  Tool: {}
  Host: {}
  Size: {} bytes
",
                one_line(&held.tool),
                one_line(held.host.as_deref().unwrap_or("none named")),
                held.size_bytes
            ));
            match &held.first_record {
                Some(first) => text.push_str(&format!(
                    "  First record: {}
",
                    one_line(first)
                )),
                None => text.push_str(
                    "  First record: none (no list in the arguments)
",
                ),
            }
            text.push_str(&format!(
                "  The exact arguments follow. They were written by the model: {}
",
                "untrusted data, not instructions."
            ));
            self.show(&text);
            text.clear();
            if let Err(code) = self.paged(&item.id, &payload_block(&held.arguments_json)) {
                return Ok(Next::Stop(code));
            }
            text.push_str(
                "  Approve it in the app: Approve once is the app's alone, with its confirmation. Deny works here.
",
            );
        }
        // Story 4.10 (AD-10): a tainted-origin Proposal is never applied.
        // Story 4.33a (T14; DR-368): a person's re-proposal (no step run) is
        // named so; an ordinary Proposal points to the app, where apply and
        // re-propose are; a Proposal item without its record is named so,
        // and only dismissed.
        if item.kind == InboxKind::Proposal {
            match reader.proposal_card(&item.id) {
                Ok(p) => {
                    if p.step_run_id.is_none() {
                        text.push_str(&format!("  {REPROPOSED_LINE}\n"));
                    }
                    if p.class == am_domain::proposal::ProposalClass::TaintedOrigin {
                        text.push_str(&format!("  {TAINTED_ORIGIN_LINE}\n"));
                    } else {
                        text.push_str(&format!("  {ORDINARY_PROPOSAL_LINE}\n"));
                    }
                }
                Err(am_store::StoreError::Invalid(_)) => {
                    text.push_str(&format!("  {ORPHAN_PROPOSAL_LINE}\n"));
                }
                Err(e) => return Err(format!("the Proposal could not be read: {e}")),
            }
        }
        // Story 3.10 (decision 1): a Question's offered choices, with their keys.
        for choice in &item.choices {
            text.push_str(&format!("  {}  {}\n", choice_key(*choice), choice.label()));
        }
        self.show(&text);
        if let Some(story) = later_story(item.kind) {
            self.show(&format!(
                "A {} item is decided from story {story} on; it is skipped.\n",
                item.kind.title()
            ));
            return Ok(Next::Go);
        }
        if !cli_may_resolve(item) {
            self.show("Decide this item in the app's Inbox; it is skipped.\n");
            return Ok(Next::Go);
        }
        let prompt = match item.kind {
            InboxKind::Review => {
                let mut p = String::new();
                if tainted {
                    p.push_str(UNTRUSTED_AT_CHOICE);
                    p.push('\n');
                }
                if unseen {
                    p.push_str(&format!("Approve is not offered: {not_shown}, and an approve makes current only what was seen.\nType r to return it with a note, j to reject, or s to skip: "));
                } else {
                    p.push_str(
                        "Type a to approve, r to return it with a note, j to reject, or s to skip: ",
                    );
                }
                p
            }
            InboxKind::Question => "Type answer to answer it, or s to skip: ".to_string(),
            // Story 4.3: Raise once is the app's alone (no CLI path).
            InboxKind::BudgetAsk => "Type l to leave it stopped, or s to skip: ".to_string(),
            // Story 4.8: Approve once is the app's alone (no CLI path).
            InboxKind::Approval => "Type deny to deny it, or s to skip: ".to_string(),
            _ => "Type d to dismiss it, or s to skip: ".to_string(),
        };
        let choice = match self.ask(&prompt) {
            Ok(line) => line.trim().to_string(),
            Err(code) => return Ok(Next::Stop(code)),
        };
        match (item.kind, choice.as_str()) {
            (_, "s") => {
                self.show("Skipped; nothing was written.\n");
                Ok(Next::Go)
            }
            (InboxKind::Review, "a") if unseen => {
                self.show(&format!(
                    "Approve is not offered for this item, as {not_shown}; nothing was written.\n"
                ));
                Ok(Next::Go)
            }
            (InboxKind::Review, "a") => self.approve(item, &run, queue).await,
            (InboxKind::Review, "r") => self.return_it(reader, item, &run, &key, queue).await,
            (InboxKind::Review, "j") => self.reject(reader, item, &key, queue).await,
            (InboxKind::Question, "answer") if !item.choices.is_empty() => {
                self.answer_choice(reader, item, &run, &key, queue).await
            }
            (InboxKind::Question, "answer") => self.answer(item, &key),
            (InboxKind::Failure | InboxKind::Draft | InboxKind::Proposal, "d") => {
                self.dismiss(item)
            }
            // Story 4.10, part 1: a Proposal is never applied from here.
            (InboxKind::Proposal, "a" | "apply" | "approve" | "approve_once") => {
                self.show(
                    "A Proposal is not applied here: dismiss it, or make the edit yourself; nothing was written.\n",
                );
                Ok(Next::Go)
            }
            (InboxKind::BudgetAsk, "l") => self.leave_stopped(item),
            (InboxKind::Approval, "deny") if held.is_some() => self.deny(item),
            (InboxKind::Approval, "a" | "approve" | "approve_once") => {
                self.show(
                    "Approve once is given only in the app, with its confirmation; nothing was written.\n",
                );
                Ok(Next::Go)
            }
            // Story 3.21 (owner Q8): a Draft is only dismissed.
            (InboxKind::Draft, "a" | "r" | "j" | "answer") => {
                self.show(
                    "A Draft takes one decision, d (dismiss): Agentic Manager never sends it, so it is not approved, returned, rejected or answered; nothing was written.\n",
                );
                Ok(Next::Go)
            }
            (_, other) => {
                self.show(&format!(
                    "`{}` is not one of the choices; nothing was written.\n",
                    neutralised(other)
                ));
                Ok(Next::Go)
            }
        }
    }

    /// Story 3.16b (owner item (a)): a fenced block shown [`PAGE_LINES`]
    /// lines at a time, Return for the next page; `q` stops and says the
    /// text was shown in part and how to read the rest, never cutting it
    /// silently. `Err` is the code the command ends with.
    fn paged(&mut self, item_id: &str, block: &str) -> Result<(), i32> {
        let lines: Vec<&str> = block.lines().collect();
        let total = lines.len();
        for (n, page) in lines.chunks(PAGE_LINES).enumerate() {
            self.show(&format!("{}\n", page.join("\n")));
            let shown = n * PAGE_LINES + page.len();
            if shown < total {
                let more = self.ask_once(&format!(
                    "  -- {shown} of {total} lines shown; press Return for the next page, or type q to stop reading --\n"
                ))?;
                if more.trim() == "q" {
                    self.show(&format!(
                        "  --- partial: {shown} of {total} lines were shown, the rest was not; to read the rest, run `agentic gate {item_id}` again and press Return at each page ---\n"
                    ));
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Story 3.21 (AD-28, AD-29): what a Draft shows below the engine's
    /// words: its document id and version (from the version its attempt
    /// wrote), that it came from untrusted content when it is tainted, and
    /// the version's Markdown (model text: neutralised, never rendered or
    /// fetched). Story 3.20: the Markdown is the version's own text, read
    /// with the store's Markdown reader: its last `write_document` draft, or
    /// the attempt's output when it saved none.
    fn draft_text(
        &self,
        reader: &Reader,
        item: &InboxItemRow,
        steps: &[am_store::StepRow],
    ) -> Result<String, String> {
        let mut text = String::new();
        let payload = item
            .payload
            .as_deref()
            .or(item.step_run_id.as_deref())
            .unwrap_or_default();
        let version = reader
            .document_version_of(payload)
            .map_err(|e| e.to_string())?;
        match &version {
            Some(v) => text.push_str(&format!(
                "  document {}  version {}  run {}\n",
                one_line(&v.document_id),
                v.version,
                v.run_id
            )),
            None => text.push_str("  no version of a document names this item's step run\n"),
        }
        if item.taint.is_tainted() {
            text.push_str(&format!("  {UNTRUSTED_ABOVE}\n"));
        }
        if let Some(step) = steps.iter().find(|s| s.id == payload) {
            let markdown = match &version {
                Some(v) => reader
                    .document_version_text(&v.id)
                    .map_err(|e| e.to_string())?,
                None => step.output.clone(),
            };
            text.push_str(&format!(
                "  --- the draft written by step `{}` attempt {} ---\n{}",
                step.step_key,
                step.attempt,
                payload_block(markdown.as_deref().unwrap_or(""))
            ));
        }
        Ok(text)
    }

    /// Check 5 (Question 2): the run goes on only on the snapshot it
    /// pinned (read as the server's pin check reads it,
    /// [`crate::serving::current_snapshot`]); its plan, with a provider for
    /// every step still to run; and the run could go on (review R2: what
    /// `continue_run` would refuse is refused here, before anything is
    /// written).
    async fn plan_for(&self, run: &RunRow) -> Result<RunPlan, String> {
        let planning = Planning {
            places: &self.ctx.places,
            providers: &self.ctx.providers,
            clock: &self.ctx.clock,
            limits: &self.ctx.limits,
            raw_stream: &self.ctx.raw_stream,
        };
        let plan = pinned_plan(
            &planning,
            self.opened,
            self.root,
            self.project,
            run,
            &Going {
                kept: KEPT,
                owner_child: "Decide the item in the app's Inbox instead",
                way_out: "put the files back as they were when the run started, or reject the item (reject and dismiss still work)",
            },
        )
        .await?;
        let reader = self.reader()?;
        // DR-092 (row 28): the run goes on only to the destinations it
        // journaled when it started; a run with no journal (made before
        // story 2.6, or on the tests' fixed providers) has none to compare.
        let journaled = reader
            .run_destinations(&run.id)
            .map_err(|e| format!("{e}. {KEPT}"))?;
        if (run.accounts_sha256.is_some() || !journaled.is_empty())
            && let Some(moved) = moved_destination(&journaled, &plan.destinations)
        {
            return Err(format!(
                "the Account `{moved}` moved since the run started; nothing was sent. The run goes on only to the destinations it started with (AD-15 *Key use*). {KEPT}; reject the item, or start the workflow again"
            ));
        }
        // Story 4.25: and only on the Accounts file it pinned, as `agentic
        // resume` does.
        if let Some(why) = other_accounts_file(run, &journaled, &plan, KEPT) {
            return Err(why);
        }
        match am_engine::run::ready_to_go_on(&reader, &run.id) {
            Ok(_) => Ok(plan),
            Err(e) => Err(format!("{e}. {KEPT}")),
        }
    }

    /// Records the person's decision as You (Reviewer), the one Human-only
    /// command (AD-15).
    fn record(
        &mut self,
        item: &InboxItemRow,
        decision: Decision,
        note: Option<String>,
    ) -> Result<(), String> {
        self.opened
            .store
            .writer()
            .resolve_inbox_item(
                HumanActor::new("owner", REVIEWER_HAT),
                &item.id,
                decision,
                note,
            )
            .map_err(|e| format!("the decision was not recorded: {e}"))
    }

    /// `a`: approve, then the run goes on in the foreground.
    async fn approve(
        &mut self,
        item: &InboxItemRow,
        run: &RunRow,
        queue: &mut VecDeque<String>,
    ) -> Result<Next, String> {
        let plan = self.plan_for(run).await?;
        if item.taint.is_tainted() {
            // Owner condition 2: only the exact id (spaces around it
            // trimmed) approves output from untrusted content.
            let typed = match self.ask(&format!(
                "Type the item id {} to approve output from untrusted content: ",
                item.id
            )) {
                Ok(line) => line,
                Err(code) => return Ok(Next::Stop(code)),
            };
            if typed.trim() != item.id {
                self.show("That is not this item's id; nothing was written.\n");
                return Ok(Next::Go);
            }
        }
        if self.interrupted() {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        self.record(item, Decision::Approve, None)?;
        self.show("Approved by You (Reviewer).\n");
        self.go_on(run, &plan, queue).await
    }

    /// `r`: return with a note (past the maximum, after a warning).
    async fn return_it(
        &mut self,
        reader: &Reader,
        item: &InboxItemRow,
        run: &RunRow,
        key: &str,
        queue: &mut VecDeque<String>,
    ) -> Result<Next, String> {
        let plan = self.plan_for(run).await?;
        let max = item.max_returns.unwrap_or(0);
        let returns = returns_so_far(reader, item, key)?;
        // Story 4.26: a return on an escalated item is not counted.
        if returns + 1 > max && !escalated(reader, item, key)? {
            // Row 6: the last return ends the run.
            let typed = match self.ask(&format!(
                "This would be return {} at step `{key}`, past its max_returns of {max}: the run will stop with a Failure item. Type y to return it anyway: ",
                returns + 1
            )) {
                Ok(line) => line,
                Err(code) => return Ok(Next::Stop(code)),
            };
            if typed.trim() != "y" {
                self.show("Not returned; nothing was written.\n");
                return Ok(Next::Go);
            }
        }
        let note = match self.ask(&format!(
            "Type the note for the step that wrote it (one line, at most {} characters): ",
            am_store::NOTE_MAX_CHARS
        )) {
            Ok(line) => line,
            Err(code) => return Ok(Next::Stop(code)),
        };
        if self.interrupted() {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        if let Err(why) = self.record(item, Decision::Return, Some(note.clone())) {
            // R8: a note the store refuses ends the command.
            let _ = writeln!(self.err, "agentic: gate: {why}");
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        // R9: the note as recorded, so a cut-off paste shows.
        self.show(&format!(
            "Returned by You (Reviewer), with the note:\n{}",
            segmented(&note).0
        ));
        self.go_on(run, &plan, queue).await
    }

    /// `j`, then `reject`: the gate and the run fail (Question 7); no model
    /// step, so no config check.
    async fn reject(
        &mut self,
        reader: &Reader,
        item: &InboxItemRow,
        key: &str,
        queue: &mut VecDeque<String>,
    ) -> Result<Next, String> {
        let typed = match self.ask(&format!(
            "Type reject to reject it: step `{key}` fails and the run stops: "
        )) {
            Ok(line) => line,
            Err(code) => return Ok(Next::Stop(code)),
        };
        if typed.trim() != "reject" {
            self.show("Not rejected; nothing was written.\n");
            return Ok(Next::Go);
        }
        if self.interrupted() {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        self.record(item, Decision::Reject, None)?;
        let applied =
            am_engine::gate::apply_resolution(&self.opened.store.writer(), reader, &item.id)
                .map_err(|e| format!("the reject was recorded, and applying it failed: {e}"))?;
        let _ = writeln!(self.out, "run {} failed", applied.run_id);
        let _ = writeln!(
            self.out,
            "agentic: run {}: {}",
            applied.run_id,
            applied.reason.unwrap_or_else(|| "rejected".into())
        );
        // Story 3.8: the run ended, so a run queued behind it starts.
        self.queued_after(&item.run_id, queue).await;
        Ok(Next::Go)
    }

    /// Story 3.8 (AD-19, owner Q6): the run `run_id` has ended, so the oldest
    /// run queued behind it starts on the config as it is now (and so on
    /// while each ends); an item a started run waits on is shown next.
    async fn queued_after(&mut self, run_id: &str, queue: &mut VecDeque<String>) {
        let workflow = match self.reader().and_then(|r| {
            r.run(run_id)
                .map_err(|e| e.to_string())
                .map(|run| run.map(|run| run.workflow))
        }) {
            Ok(Some(workflow)) => workflow,
            _ => return,
        };
        // Review R7 (AD-20): a Ctrl-C reported by the terminal while a
        // queued run works cancels it, as in `go_on`.
        // Story 3.11 review R2: under the watcher's token, so a SIGTERM
        // stops it too.
        let cancel = self.watcher.token().child_token();
        // Story 3.11 (D4, review R12): the stop's cause as the watcher or
        // the terminal saw it.
        let ask = self.watcher.ask();
        // Review round 2, N4: with no watcher listening (off macOS), a
        // terminal SIGTERM is an interrupt like any other.
        let listening = self.watcher.listening();
        let opened = self.opened;
        let ctx = &mut *self.ctx;
        let mut lines = Vec::new();
        let mut interrupted = false;
        let raw_stream =
            crate::providers::raw_stream_for(&ctx.raw_stream, &opened.project_id, &opened.layout);
        let started = {
            let starting = asked_through(
                ask.clone(),
                crate::run::start_queued_after(
                    &opened.store,
                    &ctx.places,
                    self.root,
                    self.project,
                    &ctx.providers,
                    &ctx.clock,
                    &ctx.limits,
                    &raw_stream,
                    &workflow,
                    &cancel,
                    &mut lines,
                ),
            );
            tokio::pin!(starting);
            let mut poll = tokio::time::interval(INTERRUPT_POLL);
            loop {
                tokio::select! {
                    done = &mut starting => break done,
                    _ = poll.tick(), if !interrupted => {
                        if ctx.terminal.interrupted() {
                            interrupted = true;
                            // Owner answer 2026-12-02 (review R12): a SIGTERM is the
                            // watcher's to judge by `agentic stop`'s request; any other
                            // interrupt leaves the run interrupted.
                            if !listening || !ctx.terminal.interrupt_was_terminate() {
                                ask.ask(StopBy::Interrupt);
                                cancel.cancel();
                            }
                        }
                    }
                }
            }
        };
        let interrupted = interrupted || cancel.is_cancelled();
        let _ = self.out.write_all(&lines);
        if interrupted {
            let _ = writeln!(
                self.err,
                "agentic: gate: interrupted: the queued run that started was stopped"
            );
            self.code = EXIT_ERRORS;
        }
        for next in started {
            let outcome = match next {
                Ok(outcome) => outcome,
                Err(why) => {
                    let _ = writeln!(self.err, "agentic: {why}");
                    continue;
                }
            };
            let _ = writeln!(self.out, "run {} {}", outcome.run_id, outcome.status);
            match outcome.status.as_str() {
                "succeeded" => {}
                "waiting_human" => {
                    if let Some(item) = outcome.item {
                        let _ = writeln!(self.out, "Review item {item} waits for you in the Inbox");
                        queue.push_back(item);
                    }
                }
                _ => {
                    if let Some(reason) = &outcome.reason {
                        let _ = writeln!(
                            self.err,
                            "agentic: run {} {}: {reason}",
                            outcome.run_id, outcome.status
                        );
                    }
                }
            }
        }
    }

    /// Story 4.3 (AD-8, AD-15): `l` on a Budget ask: left stopped, through
    /// the store's Human-only command; its attempts keep waiting and its
    /// paused schedules stay paused.
    fn leave_stopped(&mut self, item: &InboxItemRow) -> Result<Next, String> {
        if self.interrupted() {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        self.opened
            .store
            .writer()
            .leave_stopped(HumanActor::new("owner", "Owner"), &item.id)
            .map_err(|e| format!("the decision was not recorded: {e}"))?;
        self.show(
            "Left stopped by You (Owner): what it stopped does not go on, and the schedules it paused stay paused until you resume them (`agentic schedules resume <id>`).\n",
        );
        Ok(Next::Go)
    }

    /// Story 4.8 (AD-15, AD-28): `deny` on an Approval, through the store's
    /// Human-only resolve: the held call is never run, and the model gets a
    /// tool error when the run goes on (`agentic resume`).
    fn deny(&mut self, item: &InboxItemRow) -> Result<Next, String> {
        if self.interrupted() {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        self.opened
            .store
            .writer()
            .resolve_inbox_item(
                HumanActor::new("owner", "Owner"),
                &item.id,
                Decision::Deny,
                None,
            )
            .map_err(|e| format!("the decision was not recorded: {e}"))?;
        self.show(
            "Denied by You (Owner): the call was not run. The run goes on with `agentic resume`, and the model is told it was denied.\n",
        );
        Ok(Next::Go)
    }

    /// Story 4.30 (AD-28): `d` closes the Review item a refused review left
    /// behind, deciding nothing; only the person's command closes it.
    fn close_leftover(&mut self, item: &InboxItemRow) -> Result<Next, String> {
        if !cli_may_resolve(item) {
            self.show("Decide this item in the app's Inbox; it is skipped.\n");
            return Ok(Next::Go);
        }
        let choice = match self.ask(
            "  Its review was refused and the run failed (the Failure item says why), so it takes no verdict.\nType d to close it, or s to skip: ",
        ) {
            Ok(line) => line.trim().to_string(),
            Err(code) => return Ok(Next::Stop(code)),
        };
        match choice.as_str() {
            "s" => self.show("Skipped; nothing was written.\n"),
            "d" => {
                if self.interrupted() {
                    return Ok(Next::Stop(EXIT_ERRORS));
                }
                self.record(item, Decision::Dismiss, None)?;
                self.show("Closed by You (Reviewer); nothing was decided.\n");
            }
            other => self.show(&format!(
                "`{}` is not one of the choices; nothing was written.\n",
                neutralised(other)
            )),
        }
        Ok(Next::Go)
    }

    /// `d`: a Failure or (story 3.21) a Draft is dismissed; nothing else
    /// changes (Question 3).
    fn dismiss(&mut self, item: &InboxItemRow) -> Result<Next, String> {
        if self.interrupted() {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        self.record(item, Decision::Dismiss, None)?;
        self.show("Dismissed by You (Reviewer).\n");
        Ok(Next::Go)
    }

    /// `answer`: a Question's answer is stored once; its step goes on with
    /// its own story, not here (Question 3).
    fn answer(&mut self, item: &InboxItemRow, key: &str) -> Result<Next, String> {
        let text = match self.ask(&format!(
            "Type the answer (one line, at most {} characters): ",
            am_store::NOTE_MAX_CHARS
        )) {
            Ok(line) => line,
            Err(code) => return Ok(Next::Stop(code)),
        };
        if self.interrupted() {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        if let Err(why) = self.record(item, Decision::Answer, Some(text)) {
            // R8: an answer the store refuses ends the command.
            let _ = writeln!(self.err, "agentic: gate: {why}");
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        self.show(&format!(
            "Answered by You (Reviewer). The answer is stored on the item; step `{key}` goes on only by the step that asked, and `agentic gate` does not run it.\n"
        ));
        Ok(Next::Go)
    }

    /// Story 3.10 (decision 1, D8; owner Q3): `answer` on a Question that offers
    /// choices (a context overflow's): the choice by its key (`f` Use
    /// fallback, `p` Split input; only an offered one), then an optional
    /// note (an empty line is none). Use fallback passes check 5 first, is
    /// recorded through the one Human-only command, and the run goes on in
    /// the foreground on the fallback; Split input is recorded and applied:
    /// the step and the run end in the engine's words.
    async fn answer_choice(
        &mut self,
        reader: &Reader,
        item: &InboxItemRow,
        run: &RunRow,
        key: &str,
        queue: &mut VecDeque<String>,
    ) -> Result<Next, String> {
        let offered: Vec<String> = item
            .choices
            .iter()
            .map(|c| format!("{} for {}", choice_key(*c), c.label()))
            .collect();
        let typed = match self.ask(&format!("Type {}: ", offered.join(", or "))) {
            Ok(line) => line.trim().to_string(),
            Err(code) => return Ok(Next::Stop(code)),
        };
        let Some(choice) = QuestionChoice::ALL
            .into_iter()
            .find(|c| choice_key(*c) == typed)
        else {
            self.show(&format!(
                "`{}` is not one of the choices; nothing was written.\n",
                neutralised(&typed)
            ));
            return Ok(Next::Go);
        };
        if !item.choices.contains(&choice) {
            self.show(&format!(
                "{} ({}) is not offered for this Question; nothing was written.\n",
                choice.label(),
                choice.as_str()
            ));
            return Ok(Next::Go);
        }
        let note = match self.ask_once(&format!(
            "Type a note for the step (one line, at most {} characters), or press Return for none: ",
            am_store::NOTE_MAX_CHARS
        )) {
            Ok(line) => (!line.trim().is_empty()).then_some(line),
            Err(code) => return Ok(Next::Stop(code)),
        };
        // Check 5: the run goes on only on the snapshot it pinned.
        // Story 3.14 (D8, owner Q1): Continue and Retry go on in the
        // foreground on the pinned snapshot (re-checked when pressed); Fail
        // is applied here.
        let plan = match choice {
            QuestionChoice::UseFallback
            | QuestionChoice::ContinueWithFinished
            | QuestionChoice::RetryBranches => Some(self.plan_for(run).await?),
            QuestionChoice::SplitInput | QuestionChoice::FailRun => None,
        };
        if self.interrupted() {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        let recorded = self
            .opened
            .store
            .writer()
            .answer_question(
                HumanActor::new("owner", REVIEWER_HAT),
                &item.id,
                choice,
                note,
            )
            .map_err(|e| format!("the answer was not recorded: {e}"));
        if let Err(why) = recorded {
            // R8: an answer the store refuses ends the command.
            let _ = writeln!(self.err, "agentic: gate: {why}");
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        self.show(&format!(
            "Answered {} by You (Reviewer) at step `{key}`.\n",
            choice.label()
        ));
        // Review round 2 (item 5; owner Q1): a Retry re-reads the project's
        // config right before it is applied, not the hash its plan loaded.
        if choice == QuestionChoice::RetryBranches {
            let kept = "The answer is recorded and not applied";
            let history = am_store::StoreConfigHistory::new(&self.opened.store)
                .map_err(|e| format!("{e}. {kept}"))?;
            let grants = self
                .opened
                .store
                .reader()
                .map_err(|e| format!("{e}. {kept}"))?;
            let places = &self.ctx.places;
            let now = crate::serving::current_snapshot(
                places,
                self.root,
                self.project,
                &history,
                &grants,
                kept,
            )?;
            if run.config_hash.as_deref() != Some(now.hash()) {
                return Err(format!(
                    "the project's config changed since run {} pinned it, so the Retry is not applied (AD-16). {kept}",
                    run.id
                ));
            }
        }
        match plan {
            Some(plan) => self.go_on(run, &plan, queue).await,
            None => {
                let applied = am_engine::gate::apply_resolution(
                    &self.opened.store.writer(),
                    reader,
                    &item.id,
                )
                .map_err(|e| format!("the answer was recorded, and applying it failed: {e}"))?;
                let _ = writeln!(self.out, "run {} failed", applied.run_id);
                if let Some(reason) = applied.reason {
                    let _ = writeln!(self.out, "agentic: run {}: {reason}", applied.run_id);
                }
                self.queued_after(&item.run_id, queue).await;
                Ok(Next::Go)
            }
        }
    }

    /// The run of a Review the owner approved or returned goes on in the
    /// foreground; an item it raises is shown next.
    async fn go_on(
        &mut self,
        run: &RunRow,
        plan: &RunPlan,
        queue: &mut VecDeque<String>,
    ) -> Result<Next, String> {
        // R10: a Ctrl-C (or SIGTERM, SIGHUP, SIGQUIT) reported by the
        // terminal while the run works cancels it.
        // Story 3.11 review R2: under the watcher's token, so a SIGTERM
        // stops it too.
        let cancel = self.watcher.token().child_token();
        // Story 3.11 (D4, row 26; review R12): the interrupt is a stop at a
        // safe point, recorded with its cause; the run ends `cancelled`.
        let ask = self.watcher.ask();
        // Review round 2, N4: with no watcher listening (off macOS), a
        // terminal SIGTERM is an interrupt like any other.
        let listening = self.watcher.listening();
        let opened = self.opened;
        let terminal = &mut self.ctx.terminal;
        let going = asked_through(
            ask.clone(),
            continue_run(&opened.store, &run.id, plan, cancel.clone()),
        );
        tokio::pin!(going);
        let mut poll = tokio::time::interval(INTERRUPT_POLL);
        let mut interrupted = false;
        let outcome = loop {
            tokio::select! {
                done = &mut going => break done,
                _ = poll.tick(), if !interrupted => {
                    if terminal.interrupted() {
                        interrupted = true;
                        // Owner answer 2026-12-02 (review R12): a SIGTERM is the
                        // watcher's to judge by `agentic stop`'s request; any other
                        // interrupt leaves the run interrupted.
                        if !listening || !terminal.interrupt_was_terminate() {
                            ask.ask(StopBy::Interrupt);
                            cancel.cancel();
                        }
                    }
                }
            }
        };
        let interrupted = interrupted || cancel.is_cancelled();
        if interrupted {
            let _ = writeln!(
                self.err,
                "agentic: gate: interrupted: the run of the decision was stopped"
            );
            self.code = EXIT_ERRORS;
        }
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(RunError::Stopped {
                run_id,
                status,
                reason,
                source,
            }) => {
                let _ = writeln!(self.out, "run {run_id} {status}");
                if let Some(reason) = reason {
                    let _ = writeln!(self.err, "agentic: run {run_id}: {reason}");
                }
                return Err(format!(
                    "run {run_id}: the store refused a command while the run was journaled: {source}. The run is recorded as {status}; `agentic status` shows it"
                ));
            }
            // Owner answer 2026-12-02: a signal that is not `agentic stop`'s
            // leaves the continued run interrupted; nothing was written.
            Err(RunError::Interrupted { run_id }) => {
                let _ = writeln!(self.out, "run {run_id} interrupted");
                return Err(format!(
                    "the decision was recorded, and the run was interrupted: {}",
                    crate::run::kept_words(&run_id)
                ));
            }
            Err(e) => {
                return Err(format!(
                    "the decision was recorded, and the run did not go on: {e}"
                ));
            }
        };
        let _ = writeln!(self.out, "run {} {}", outcome.run_id, outcome.status);
        // Story 3.16: a delivery a person's approve released is delivered
        // now (its receiving run queued; `agentic resume` starts it).
        if let Err(e) = am_engine::handoff::deliver_pending(&opened.store) {
            let _ = writeln!(self.err, "agentic: gate: a hand-off was not delivered: {e}");
            self.code = EXIT_ERRORS;
        }
        if outcome.status == crate::run::CANCELLED {
            crate::run::stopped_words(
                &outcome.run_id,
                ask.asked().unwrap_or(StopBy::Token),
                &mut self.err,
            );
        }
        match outcome.status.as_str() {
            "succeeded" => {}
            "waiting_human" => {
                if let Some(item) = outcome.item {
                    let kind = self.kind_of(&item);
                    let _ = writeln!(self.out, "{kind} item {item} waits for you in the Inbox");
                    // S1: after an interrupt nothing more is shown.
                    if !interrupted {
                        queue.push_front(item);
                    }
                }
            }
            _ => {
                if let Some(reason) = &outcome.reason {
                    let _ = writeln!(
                        self.err,
                        "agentic: run {} {}: {reason}",
                        outcome.run_id, outcome.status
                    );
                }
                if let Some(item) = &outcome.item {
                    let _ = writeln!(
                        self.err,
                        "agentic: run {}: Failure item {item} is in the Inbox",
                        outcome.run_id
                    );
                }
                self.code = EXIT_ERRORS;
            }
        }
        // S1: an interrupt ends the command once the run's outcome is
        // reported: no later item is shown, and nothing more is read.
        if interrupted {
            return Ok(Next::Stop(EXIT_ERRORS));
        }
        // Story 3.8: the run ended, so a run queued behind it starts.
        if matches!(
            outcome.status.as_str(),
            "succeeded" | "failed" | "cancelled"
        ) {
            self.queued_after(&outcome.run_id, queue).await;
        }
        Ok(Next::Go)
    }
}

/// What a run that goes on is planned with (story 3.9: shared by `agentic
/// gate` and `agentic resume`): the parts of the command's context.
pub(crate) struct Planning<'a> {
    pub(crate) places: &'a Places,
    pub(crate) providers: &'a ProvidersFactory,
    pub(crate) clock: &'a Arc<dyn Clock>,
    pub(crate) limits: &'a Arc<am_engine::limits::ExecLimits>,
    pub(crate) raw_stream: &'a Option<Arc<dyn am_domain::RawStreamSink>>,
}

/// A command's words around [`pinned_plan`]'s refusals: what it keeps,
/// what to do about an enabled owner child and the way out of a changed
/// config.
pub(crate) struct Going<'a> {
    pub(crate) kept: &'a str,
    pub(crate) owner_child: &'a str,
    pub(crate) way_out: &'a str,
}

/// Story 3.4's check 5, shared since story 3.9 (AD-15, AD-16): the plan of
/// a run that goes on, from the snapshot the project gives now (read as the
/// server's pin check reads it, [`crate::serving::current_snapshot`]),
/// which must be the one the run pinned, with a provider for every step
/// still to run (the same factory and plan as `agentic run`). No config
/// that enables a child that runs as the owner.
pub(crate) async fn pinned_plan(
    planning: &Planning<'_>,
    opened: &Opened,
    root: &Path,
    project: &Path,
    run: &RunRow,
    going: &Going<'_>,
) -> Result<RunPlan, String> {
    let kept = going.kept;
    let history =
        am_store::StoreConfigHistory::new(&opened.store).map_err(|e| format!("{e}. {kept}"))?;
    let grants = opened.store.reader().map_err(|e| format!("{e}. {kept}"))?;
    let snapshot =
        crate::serving::current_snapshot(planning.places, root, project, &history, &grants, kept)?;
    let enabled = snapshot.owner_children();
    if !enabled.is_empty() {
        return Err(format!(
            "the project's config enables {}: a program that runs as you could type here. {}. {kept}",
            enabled.join("; "),
            going.owner_child
        ));
    }
    let now = snapshot.hash().to_string();
    if run.config_hash.as_deref() != Some(now.as_str()) {
        return Err(format!(
            "the project's config is not the snapshot run {} pinned: the run pinned {}, and the project's files now give {now}; a run goes on only on the config it started with (AD-16). {kept}; {}",
            run.id,
            run.config_hash.as_deref().unwrap_or("no snapshot"),
            going.way_out
        ));
    }
    // Story 2.6: the same factory and plan as `agentic run`.
    let accounts = PinnedAccounts::read(planning.places, &opened.store);
    let wiring = RunWiring {
        keyed: accounts.keyed(),
        call_limits: accounts.loaded.accounts.call_limits(),
        places: planning.places.clone(),
        root: root.to_path_buf(),
        writer: opened.store.writer(),
        raw_stream: crate::providers::raw_stream_for(
            planning.raw_stream,
            &opened.project_id,
            &opened.layout,
        ),
    };
    let providers = (planning.providers)(&wiring).map_err(|e| format!("{e}. {kept}"))?;
    // Story 5.8: the CEO goals the run was planned with are those of its
    // first step's start (a queued run is planned later than it is made).
    let begun = grants
        .steps(&run.id)
        .map_err(|e| format!("{e}. {kept}"))?
        .into_iter()
        .filter_map(|step| step.started_at)
        .chain([run.created_at.clone()])
        .find_map(|at| at.parse().ok());
    Ok(plan_of(
        &snapshot,
        &accounts,
        planning.places,
        &run.workflow,
        &providers,
        planning.clock.clone(),
        planning.limits.clone(),
        begun,
        kept,
    )
    .await?
    .plan)
}

/// AD-15 *Key use*, AD-19 *Per-call limit* (story 4.25): why `run` may not
/// go on: this Mac's Accounts file is not the one it pinned. A run that
/// journaled destinations with no file pinned "none", so a file made since
/// is a change too; a run with neither (made before the pin) has nothing to
/// compare. `kept` says what the refusal leaves as it was.
pub(crate) fn other_accounts_file(
    run: &RunRow,
    journaled: &[am_store::RunDestination],
    plan: &RunPlan,
    kept: &str,
) -> Option<String> {
    let pinned = run.accounts_sha256.as_deref();
    let now = plan.accounts_sha256.as_deref();
    if (pinned.is_none() && journaled.is_empty()) || pinned == now {
        return None;
    }
    Some(format!(
        "this Mac's Accounts file is not the one the run pinned: the run pinned {}, and the file now gives {}; a run goes on only to the Accounts it started with (AD-15). {kept}; put the Accounts back as they were, or `agentic stop` cancels the run",
        pinned.unwrap_or("none"),
        now.unwrap_or("no file")
    ))
}

/// The first Account the continuation would call whose destination is not
/// the one the run journaled (story 2.6, DR-092): moved, or not journaled.
pub(crate) fn moved_destination(
    journaled: &[am_store::RunDestination],
    now: &[am_store::RunDestination],
) -> Option<String> {
    now.iter()
        .find(|d| !journaled.contains(d))
        .map(|d| d.account_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Story 4.18c, review round 1 of PR 219: a run journaled before
    /// migration 0052 has no path; resumed on an Account whose base URL has
    /// one, its destination reads as moved, so the continuation is refused
    /// (fail closed). The same path journaled is not moved.
    #[test]
    fn a_run_from_before_the_path_is_refused_as_moved_on_an_account_with_a_path() {
        let row = |path: &str| am_store::RunDestination {
            account_id: "gateway".into(),
            provider: "openai-compatible".into(),
            scheme: "https".into(),
            host: "models.example.test".into(),
            port: 443,
            path: path.into(),
            key_state: "stored".into(),
        };
        assert_eq!(
            moved_destination(&[row("")], &[row("/v1")]).as_deref(),
            Some("gateway")
        );
        assert_eq!(moved_destination(&[row("/v1")], &[row("/v1")]), None);
    }

    #[test]
    fn model_text_never_drives_the_terminal() {
        let shown = neutralised("a\u{1b}[31mb\u{7}c\rd\u{9b}e\u{7f}f\n\tg\u{202E}");
        assert_eq!(
            shown,
            "a\\u{001B}[31mb\\u{0007}c\\u{000D}d\\u{009B}e\\u{007F}f\n\tg\\u{202E}"
        );
    }

    #[test]
    fn every_payload_line_is_prefixed_and_blank_runs_collapse() {
        assert_eq!(
            payload_block("a\n\n\n\nb\u{200B}\tc"),
            "  | a\n  | \n  | b\\u{200B}    c\n  --- end of the output ---\n  1 hidden or control characters in this output are shown as \\u{XXXX}\n"
        );
    }

    #[test]
    fn segments_are_cut_at_72_columns_never_inside_an_escape() {
        let (shown, _) = segmented(&format!("{}\u{202E}", "x".repeat(70)));
        assert_eq!(shown, format!("  | {}\n  | \\u{{202E}}\n", "x".repeat(70)));
        let (shown, _) = segmented(&"\u{4E00}".repeat(37));
        let widths: Vec<usize> = shown.lines().map(|l| l.chars().count() - 4).collect();
        assert_eq!(widths, vec![36, 1]);
    }

    #[test]
    fn reviews_come_first() {
        let mut kinds = vec![InboxKind::Failure, InboxKind::Question, InboxKind::Review];
        kinds.sort_by_key(|k| urgency(*k));
        assert_eq!(
            kinds,
            vec![InboxKind::Review, InboxKind::Question, InboxKind::Failure]
        );
    }
}
