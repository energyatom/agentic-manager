//! Epic 3 story 16 at the CLI (AD-8, AD-9, AD-10, AD-16, AD-24, AD-28,
//! AD-42; owner answers 2026-12-02: Q1 to Q5 as recommended, Q3 with the
//! owner's addition; plan C1 to C7):
//!
//! - `agentic validate` names file, line and fix for a reviewer whose team
//!   does not accept the sending workflow (C1);
//! - `agentic run` honours a reviewed hand-off: the producer waits on its
//!   AI reviewer, whose verdict releases the one delivery (C2);
//! - `agentic status` shows `waiting_review on `<seat>`` for a producer
//!   waiting on its reviewer (C3);
//! - `agentic gate` lists a person reviewer's hand-off Review item and
//!   resolves it as You (Reviewer) (C4);
//! - a kill after the review call settled, then `agentic resume`, commits
//!   the verdict once and never sends the settled call again (C5);
//! - `agentic status` lists each overdue person review item on one line
//!   built from journal values and config ids only (Q3; C6, C7).
//!
//! On stream copies of `fixtures/projects/cross-teams` (two teams; the
//! left team's senders hand their output to the right team's one
//! workflow), edited in code: a reviewer seat and, for C1, a third team
//! are written into the copy, and a `review:` is put inside the outbound
//! sender's `handoff:`. Every id of a workflow, step, team, seat and model
//! of the fixture is read from its files, never spelled here (AD-23); the
//! ids this file adds are generic. Each model has its own `FakeLlm` behind
//! the `fixed` providers. No network, no real model. Written before the
//! review gate exists (tester, 2026-12-02).
//!
//! What these tests pin (the plan's "Names the red-run tests compile
//! against"): `Reader::verdicts_of_run`, `Reader::overdue_reviews`,
//! `am_store::{VerdictRow, OverdueReview}`, the delivery's `review` column
//! (migration 0022), `StepStatus::WaitingReview` (`waiting_review`), the
//! review step's key `<step>.review`, `agentic status`'s `waiting_review on
//! `<seat>`` and the Q3 line `agentic: review item <item> for step `<step>`
//! of run <run> is overdue since <due> (reviewer `<seat>`)`, and `agentic
//! gate`'s `review of the hand-off to <team>/<workflow>`.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{GateContext, RunContext, gate, status};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{Actor, Decision, InboxKind, LlmProvider, RuntimeLayout};
use am_engine::limits::ExecLimits;
use am_store::{InboxItemRow, OverdueReview, Reader, RunRow, StepRow, VerdictRow};
use am_testkit::crash::CrashChild;
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;

const CLOCK: &str = "2026-12-02T09:00:00Z";
/// A clock far behind any real now: a person review item due ten minutes
/// after it is overdue when `agentic status` reads it (status reads the
/// system clock).
const LONG_AGO: &str = "2026-01-01T09:00:00Z";
const HOME: &str = "AM_APP_REVIEW_CHILD_HOME";
const ROOT: &str = "AM_APP_REVIEW_CHILD_ROOT";
const MARKER: &str = "AM_APP_REVIEW_CHILD_MARKER";
const WITHIN: Duration = Duration::from_secs(60);
const FIXTURE: &str = "cross-teams";

/// The reviewer seat, the third team and the reviewer's model this file
/// writes into a copy (generic ids).
const CHECKER: &str = "checker";
const THIRD: &str = "gamma";
const REVIEW_MODEL: &str = "example-review";

const APPROVE: &str = r#"{"verdict":"approve"}"#;

/// The canonical return verdict with `note` (JSON-escaped).
fn returned(note: &str) -> String {
    let escaped = note
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    format!(r#"{{"verdict":"return","note":"{escaped}"}}"#)
}

// ------------------------------------------------------------ the fixture's ids

/// One step of a workflow file: its id and its lines (the `- id:` line
/// first).
#[derive(Debug, Clone)]
struct StepBlock {
    id: String,
    lines: Vec<String>,
}

impl StepBlock {
    fn has(&self, key: &str) -> bool {
        self.lines
            .iter()
            .any(|l| l.trim_start().starts_with(&format!("{key}:")) && indent(l) == 4)
    }
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The steps of a workflow file, in order.
fn steps_of(text: &str) -> Vec<StepBlock> {
    let mut out: Vec<StepBlock> = Vec::new();
    let mut in_steps = false;
    for line in text.lines() {
        if line.starts_with("steps:") {
            in_steps = true;
            continue;
        }
        if !in_steps {
            continue;
        }
        if let Some(id) = line.strip_prefix("  - id: ") {
            out.push(StepBlock {
                id: id.trim().to_string(),
                lines: vec![line.to_string()],
            });
        } else if indent(line) == 0 && !line.trim().is_empty() {
            in_steps = false;
        } else if let Some(last) = out.last_mut() {
            last.lines.push(line.to_string());
        }
    }
    out
}

/// A top-level `key: value` of a YAML file or a Markdown front matter.
fn top_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix(&format!("{key}: ")))
        .map(|v| v.trim().to_string())
}

/// Every file of `dir` with its stem and text, sorted by stem.
fn files_of(dir: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| {
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            (stem, std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    out.sort();
    out
}

/// The cross-teams fixture's ids, read from its files.
#[derive(Debug, Clone)]
struct Ids {
    /// The sending team (the one every `accepts:` entry names).
    left: String,
    /// The receiving team (the one that lists `accepts:` entries).
    right: String,
    /// The sender whose hand-off step is followed by a plain step.
    outbound: String,
    /// The receiving workflow (the one that declares no hand-off).
    inbound: String,
    /// `outbound`'s hand-off step and the step after it.
    make: String,
    wrap: String,
    /// The left team's person seat (no model).
    person: String,
    /// The models of the left team's and the right team's model seats.
    left_model: String,
    right_model: String,
}

fn ids_of(root: &Path) -> Ids {
    let loaded = am_config::load(root).unwrap();
    let snapshot = loaded
        .snapshot
        .unwrap_or_else(|| panic!("{root:?} loads: {:#?}", loaded.findings));
    let teams: Vec<(String, Vec<String>)> = snapshot
        .company()
        .teams
        .iter()
        .map(|t| (t.id.clone(), t.accepts.clone()))
        .collect();
    let (right, entries) = teams
        .iter()
        .find(|(_, accepts)| !accepts.is_empty())
        .cloned()
        .expect("the receiving team lists accepts entries");
    let left = entries[0].split('/').next().unwrap().to_string();
    let workflows = files_of(&root.join("workflows"));
    let outbound = workflows
        .iter()
        .find(|(_, text)| {
            let steps = steps_of(text);
            steps.iter().any(|s| s.has("handoff"))
                && !steps.iter().any(|s| s.has("gate"))
                && !steps.iter().any(|s| s.has("table"))
        })
        .map(|(stem, _)| stem.clone())
        .expect("the plain sender");
    let inbound = workflows
        .iter()
        .find(|(_, text)| !steps_of(text).iter().any(|s| s.has("handoff")))
        .map(|(stem, _)| stem.clone())
        .expect("the receiving workflow");
    let steps = steps_of(
        &workflows
            .iter()
            .find(|(stem, _)| *stem == outbound)
            .unwrap()
            .1,
    );
    let at = steps.iter().position(|s| s.has("handoff")).unwrap();
    let seats = files_of(&root.join("seats"));
    let model_of_team = |team: &str| {
        seats
            .iter()
            // The reviewer seat this file adds is not the team's own
            // model seat (the child reads the ids from the edited copy).
            .filter(|(stem, text)| {
                stem != CHECKER && top_value(text, "team").as_deref() == Some(team)
            })
            .find_map(|(_, text)| {
                text.lines()
                    .find_map(|l| l.strip_prefix("  model: "))
                    .map(|m| m.trim().to_string())
            })
            .expect("a model seat of the team")
    };
    let person = seats
        .iter()
        .find(|(_, text)| {
            top_value(text, "team").as_deref() == Some(left.as_str())
                && !text.lines().any(|l| l.starts_with("model:"))
        })
        .map(|(stem, _)| stem.clone())
        .expect("the left team's person seat");
    Ids {
        left_model: model_of_team(&left),
        right_model: model_of_team(&right),
        make: steps[at].id.clone(),
        wrap: steps[at + 1].id.clone(),
        person,
        left,
        right,
        outbound,
        inbound,
    }
}

impl Ids {
    /// The review step's key (D3).
    fn review_key(&self) -> String {
        format!("{}.review", self.make)
    }

    /// D3 of 3.15: the label of `outbound`'s first delivery.
    fn label(&self) -> String {
        format!("handoff:{}/{}/{}@1", self.left, self.outbound, self.make)
    }
}

// ------------------------------------------------------------ editing a copy

/// Writes the seat `checker`, a model seat of `team` with the role
/// Reviewer and its own model.
fn add_checker(root: &Path, team: &str) {
    std::fs::write(
        root.join(format!("seats/{CHECKER}.md")),
        format!(
            "---\nschema_version: 2\nname: Checker\nrole: Reviewer\nteam: {team}\ndescription: Reviews the work another team hands over.\nmodel:\n  account: local-lmstudio\n  model: {REVIEW_MODEL}\n---\nReview the work you are given.\n"
        ),
    )
    .unwrap();
}

/// Adds a team with no `accepts:` entry to `company.yaml`.
fn add_team(root: &Path, team: &str) {
    let path = root.join("company.yaml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!(
        "  - id: {team}\n    name: Third team\n    description: A team that accepts nothing.\n"
    ));
    std::fs::write(&path, text).unwrap();
}

/// The 1-based lines of the `review:` key and of its `seat:` key.
#[derive(Debug, Clone, Copy)]
struct ReviewLines {
    #[allow(dead_code)]
    review: usize,
    seat: usize,
}

/// Puts `review: { seat, max_returns: 2, <extra> }` inside the outbound
/// sender's `handoff:` (after its `payload:` line).
fn review_outbound(root: &Path, ids: &Ids, seat: &str, extra: &[&str]) -> ReviewLines {
    let path = root.join(format!("workflows/{}.yaml", ids.outbound));
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let payload_at = lines
        .iter()
        .position(|l| l.trim_start().starts_with("payload:") && indent(l) == 6)
        .expect("the hand-off's payload line");
    let mut block = vec![
        "      review:".to_string(),
        format!("        seat: {seat}"),
        "        max_returns: 2".to_string(),
    ];
    block.extend(extra.iter().map(|e| format!("        {e}")));
    for (k, line) in block.into_iter().enumerate() {
        lines.insert(payload_at + 1 + k, line);
    }
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    ReviewLines {
        review: payload_at + 2,
        seat: payload_at + 3,
    }
}

/// A copy whose outbound hand-off is reviewed by `checker`, a seat of the
/// receiving team (which accepts the sender).
fn ai_reviewed(env: &Env) -> (PathBuf, Ids) {
    let root = env.copy_of(FIXTURE);
    let ids = ids_of(&root);
    add_checker(&root, &ids.right);
    review_outbound(&root, &ids, CHECKER, &[]);
    (root, ids)
}

/// A copy whose outbound hand-off is reviewed by the left team's person
/// seat, with `extra` review keys.
fn person_reviewed(env: &Env, extra: &[&str]) -> (PathBuf, Ids) {
    let root = env.copy_of(FIXTURE);
    let ids = ids_of(&root);
    review_outbound(&root, &ids, &ids.person, extra);
    (root, ids)
}

// ------------------------------------------------------------ the rig

struct Env {
    dir: tempfile::TempDir,
    home: PathBuf,
    places: Places,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = places_of(&home);
    Env { dir, home, places }
}

fn places_of(home: &Path) -> Places {
    Places::under(&home.join("Library/Application Support"), home)
}

#[derive(Debug, Clone)]
struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Ran {
    fn all(&self) -> String {
        format!("{}\n{}", self.out, self.err)
    }

    fn says_run(&self, id: &str, status: &str) -> bool {
        self.out.lines().any(|l| l == format!("run {id} {status}"))
    }
}

fn ran_of(code: i32, out: Vec<u8>, err: Vec<u8>) -> Ran {
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(
        turns.iter().map(|t| ScriptedTurn::text(*t)).collect(),
    ))
}

/// The three models: the left team's, the right team's and the reviewer's.
struct Models {
    left: Arc<FakeLlm>,
    right: Arc<FakeLlm>,
    review: Arc<FakeLlm>,
}

impl Models {
    fn of(left: &[&str], right: &[&str], review: &[&str]) -> Models {
        Models {
            left: texts(left),
            right: texts(right),
            review: texts(review),
        }
    }

    fn calls(&self) -> usize {
        self.left.calls() + self.right.calls() + self.review.calls()
    }

    fn providers(&self, ids: &Ids) -> am_app::cli::Providers {
        by_model(vec![
            (ids.left_model.clone(), self.left.clone()),
            (ids.right_model.clone(), self.right.clone()),
            (REVIEW_MODEL.to_string(), self.review.clone()),
        ])
    }
}

/// Providers that serve each model id with its own `FakeLlm`.
fn by_model(models: Vec<(String, Arc<FakeLlm>)>) -> am_app::cli::Providers {
    Arc::new(move |m: &ModelRef| {
        models
            .iter()
            .find(|(id, _)| *id == m.model)
            .map(|(_, l)| l.clone() as Arc<dyn LlmProvider>)
            .ok_or_else(|| format!("no provider for {} {}", m.account, m.model))
    })
}

fn run_ctx(places: &Places, providers: am_app::cli::Providers, clock: &str) -> RunContext {
    RunContext {
        places: places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        clock: am_testkit::FakeClock::at(clock),
        limits: ExecLimits::new(),
        raw_stream: None,
    }
}

fn project_args(root: &Path) -> Vec<String> {
    vec!["--project".to_string(), root.to_string_lossy().into_owned()]
}

fn validate(root: &Path) -> Ran {
    let args = vec![
        "--template".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::validate(&args, &mut out, &mut err);
    ran_of(code, out, err)
}

fn by_reviewer(json: &str) -> bool {
    json.contains("\"kind\":\"human\"") && json.contains("\"hat\":\"Reviewer\"")
}

impl Env {
    fn copy_of(&self, fixture: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(fixture);
        am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{fixture}")), &root);
        root.canonicalize().unwrap()
    }

    async fn run_at(
        &self,
        root: &Path,
        workflow: &str,
        p: am_app::cli::Providers,
        clock: &str,
    ) -> Ran {
        let mut argv = vec![workflow.to_string()];
        argv.extend(project_args(root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, run_ctx(&self.places, p, clock), &mut out, &mut err).await;
        ran_of(code, out, err)
    }

    async fn run(&self, root: &Path, workflow: &str, p: am_app::cli::Providers) -> Ran {
        self.run_at(root, workflow, p, CLOCK).await
    }

    async fn resume(&self, root: &Path, p: am_app::cli::Providers) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::resume(
            &project_args(root),
            run_ctx(&self.places, p, CLOCK),
            &mut out,
            &mut err,
        )
        .await;
        ran_of(code, out, err)
    }

    /// `agentic gate <args> --project <root>` on the terminal `term`.
    async fn gate(
        &self,
        root: &Path,
        args: &[&str],
        term: &FakeTerminal,
        p: am_app::cli::Providers,
        clock: &str,
    ) -> Ran {
        let mut argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        argv.extend(project_args(root));
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed(p),
            clock: am_testkit::FakeClock::at(clock),
            limits: ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&argv, ctx, &mut out, &mut err).await;
        ran_of(code, out, err)
    }

    fn status(&self, root: &Path) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = status(&project_args(root), &self.places, &mut out, &mut err);
        ran_of(code, out, err)
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        self.places.base.project(&id)
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).state_db()).unwrap()
    }

    /// Every run of the project; none before the project was first opened.
    fn runs(&self, root: &Path) -> Vec<RunRow> {
        let opened = am_config::read_company(root)
            .ok()
            .and_then(|c| c.project_id)
            .map(|id| self.places.base.project(&id).state_db())
            .filter(|db| db.exists());
        match opened {
            Some(db) => Reader::open(&db).unwrap().runs().unwrap(),
            None => Vec::new(),
        }
    }

    fn runs_of(&self, root: &Path, workflow: &str) -> Vec<RunRow> {
        self.runs(root)
            .into_iter()
            .filter(|r| r.workflow == workflow)
            .collect()
    }

    fn one_run_of(&self, root: &Path, workflow: &str) -> RunRow {
        let runs = self.runs_of(root, workflow);
        assert_eq!(runs.len(), 1, "one run of `{workflow}`: {runs:#?}");
        runs[0].clone()
    }

    fn run_row(&self, root: &Path, id: &str) -> RunRow {
        self.reader(root).run(id).unwrap().unwrap()
    }

    fn steps(&self, root: &Path, run: &str) -> Vec<StepRow> {
        self.reader(root).steps(run).unwrap()
    }

    /// The attempts of step `key` of run `run`, in order.
    fn attempts(&self, root: &Path, run: &str, key: &str) -> Vec<StepRow> {
        self.steps(root, run)
            .into_iter()
            .filter(|s| s.step_key == key)
            .collect()
    }

    fn verdicts(&self, root: &Path, run: &str) -> Vec<VerdictRow> {
        self.reader(root).verdicts_of_run(run).unwrap()
    }

    fn items(&self, root: &Path, run: &str) -> Vec<InboxItemRow> {
        self.reader(root).inbox_items(run).unwrap()
    }

    /// The `(status, review)` of each delivery run `from_run` sent
    /// (migrations 0021 and 0022), read raw, oldest first.
    fn deliveries(&self, root: &Path, from_run: &str) -> Vec<(String, Option<String>)> {
        let conn = rusqlite::Connection::open_with_flags(
            self.layout(root).state_db(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let mut st = conn
            .prepare(
                "SELECT status, review FROM handoff_deliveries WHERE from_run = ?1 ORDER BY id",
            )
            .unwrap_or_else(|e| panic!("the deliveries' review column (migration 0022): {e}"));
        st.query_map([from_run], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    /// The lines of `agentic status` from run `id`'s line to the next run's.
    fn block(&self, root: &Path, id: &str) -> Vec<String> {
        let shown = self.status(root);
        assert_eq!(shown.code, 0, "{}", shown.all());
        let ids: Vec<String> = self.runs(root).into_iter().map(|r| r.id).collect();
        let lines: Vec<&str> = shown.out.lines().collect();
        let start = lines
            .iter()
            .position(|l| l.starts_with(id))
            .unwrap_or_else(|| panic!("no line for {id}: {}", shown.out));
        let end = lines[start + 1..]
            .iter()
            .position(|l| {
                ids.iter()
                    .any(|other| other != id && l.starts_with(other.as_str()))
            })
            .map(|i| start + 1 + i)
            .unwrap_or(lines.len());
        lines[start..end].iter().map(|l| l.to_string()).collect()
    }

    /// `agentic run <outbound>` in a child of this test binary, SIGKILLed
    /// while the reviewer's repair call streams: its first call settled
    /// (an unclear reply), no verdict committed.
    fn kill_during_the_repair(&self, root: &Path) {
        let marker = self.dir.path().join("hung");
        let mut child = CrashChild::spawn(
            "child_entry",
            &[
                (HOME, self.home.to_string_lossy().into_owned()),
                (ROOT, root.to_string_lossy().into_owned()),
                (MARKER, marker.to_string_lossy().into_owned()),
            ],
        );
        child.kill_when(&marker, WITHIN);
    }
}

/// An unclear first reply (extra text around a verdict, C4 G2): it is
/// settled, then repaired once.
const UNCLEAR: &str = "Sure! {\"verdict\":\"approve\"}";

/// Runs only inside the re-executed child; a no-op in a normal test run:
/// `agentic run <outbound>` whose producer answers, whose reviewer's first
/// reply is unclear and whose repair call streams one delta, writes the
/// marker and hangs.
#[test]
fn child_entry() {
    let Ok(home) = std::env::var(HOME) else {
        return;
    };
    let root = PathBuf::from(std::env::var(ROOT).unwrap());
    let marker = PathBuf::from(std::env::var(MARKER).unwrap());
    let ids = ids_of(&root);
    let models = Models {
        left: texts(&["The piece of work, made.", "never"]),
        right: texts(&["never"]),
        review: Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text(UNCLEAR),
            ScriptedTurn::text(APPROVE).hang_after(1, &marker),
        ])),
    };
    let places = places_of(Path::new(&home));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let code = rt.block_on(async {
        let mut argv = vec![ids.outbound.clone()];
        argv.extend(project_args(&root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(
            &argv,
            run_ctx(&places, models.providers(&ids), CLOCK),
            &mut out,
            &mut err,
        )
        .await
    });
    println!("child ended: {code}");
}

/// The step line of attempt `attempt` of `key` in a status block.
fn step_line<'a>(block: &'a [String], key: &str, attempt: i64) -> Option<&'a String> {
    let head = format!("{key}  attempt {attempt}  ");
    block.iter().find(|l| l.trim_start().starts_with(&head))
}

// ------------------------------------------------------------ C1

/// C1 (R3, D11; matrix row 13): a reviewer whose team does not list
/// `<sending-team>/<sending-workflow>` in `accepts:` is a validate error at
/// the review's `seat:` line; the fix names `company.yaml`, the entry and
/// the reviewer's team. The same review by a seat of the receiving team
/// (which accepts the sender) validates, and `agentic run` of the refused
/// config creates no run and calls no model.
#[tokio::test]
async fn agentic_validate_names_file_line_and_fix_for_an_unaccepted_reviewer() {
    // Accepted: a seat of the receiving team reviews.
    let env = env();
    let (root, _) = ai_reviewed(&env);
    let clean = validate(&root);
    assert_eq!(
        clean.code,
        0,
        "an accepted reviewer validates: {}",
        clean.all()
    );

    // Unaccepted: a seat of a third team that accepts nothing.
    let env = self::env();
    let root = env.copy_of(FIXTURE);
    let ids = ids_of(&root);
    add_team(&root, THIRD);
    add_checker(&root, THIRD);
    let at = review_outbound(&root, &ids, CHECKER, &[]);

    let ran = validate(&root);

    assert_eq!(ran.code, 1, "{}", ran.all());
    let prefix = format!("workflows/{}.yaml:{}: ", ids.outbound, at.seat);
    let lines: Vec<&str> = ran.out.lines().collect();
    let i = lines
        .iter()
        .position(|l| l.starts_with(&prefix))
        .unwrap_or_else(|| panic!("an error at {prefix}: {}", ran.all()));
    assert!(!lines[i].contains("warning:"), "an error: {}", lines[i]);
    assert!(
        lines[i].contains(THIRD),
        "names the reviewer's team: {}",
        lines[i]
    );
    let fix = lines
        .get(i + 1)
        .copied()
        .filter(|l| l.trim_start().starts_with("fix:"))
        .unwrap_or_else(|| panic!("a fix line: {}", ran.all()));
    let entry = format!("{}/{}", ids.left, ids.outbound);
    for want in ["company.yaml", "accepts", entry.as_str(), THIRD] {
        assert!(fix.contains(want), "the fix names `{want}`: {fix}");
    }

    // A run of it is refused before a run row or a model call.
    let models = Models::of(&["never"], &["never"], &["never"]);
    let ran = env.run(&root, &ids.outbound, models.providers(&ids)).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(env.runs(&root).is_empty(), "no run row");
    assert_eq!(models.calls(), 0);
}

// ------------------------------------------------------------ C2

/// C2 (matrix rows 1 and 2; plan decisions 1 to 6): `agentic run <outbound>` with its
/// hand-off reviewed by `checker` is honoured: `make` succeeds after one
/// review step `<make>.review` whose one call offered no tool and carried
/// the payload; one verdict `approve` by the reviewer's seat; the one
/// delivery released and delivered; `wrap` and the receiving run succeed.
/// Then a return within `max_returns`: `make` runs twice (attempt 1
/// `looped_back`), the first delivery `superseded`, the second
/// delivered; two verdicts, `return` then `approve`.
#[tokio::test]
async fn agentic_run_honours_a_reviewed_hand_off() {
    let env = env();
    let (root, ids) = ai_reviewed(&env);
    let made = "The piece of work, made by the left team.";
    let models = Models::of(&[made, "Wrapped."], &["Taken."], &[APPROVE]);

    let ran = env.run(&root, &ids.outbound, models.providers(&ids)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(!ran.all().contains("cannot honour"), "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    assert_eq!(sender.status, "succeeded", "{}", ran.all());
    assert!(ran.says_run(&sender.id, "succeeded"), "{}", ran.all());
    let make = env.attempts(&root, &sender.id, &ids.make);
    assert_eq!(make.len(), 1, "{make:#?}");
    assert_eq!(make[0].status, "succeeded");
    let review = env.attempts(&root, &sender.id, &ids.review_key());
    assert_eq!(review.len(), 1, "one review step: {review:#?}");
    assert_eq!(review[0].status, "succeeded");
    assert_eq!(review[0].attempt, 1);
    assert_eq!(
        env.attempts(&root, &sender.id, &ids.wrap)[0].status,
        "succeeded"
    );
    assert_eq!(models.review.calls(), 1);
    let asked = &models.review.requests()[0];
    assert!(
        asked.tools.is_empty(),
        "no tool offered (D6): {:?}",
        asked.tools
    );
    assert!(
        format!("{asked:?}").contains(made),
        "the payload: {asked:?}"
    );
    let verdicts = env.verdicts(&root, &sender.id);
    assert_eq!(verdicts.len(), 1, "{verdicts:#?}");
    assert_eq!(verdicts[0].verdict, "approve");
    assert_eq!(verdicts[0].producer_step_run_id, make[0].id);
    assert_eq!(
        verdicts[0].review_step_run_id.as_deref(),
        Some(review[0].id.as_str())
    );
    assert_eq!(verdicts[0].item_id, None);
    match &verdicts[0].actor {
        Actor::Seat { seat, step, .. } => {
            assert_eq!(seat, CHECKER);
            assert_eq!(*step, ids.review_key());
        }
        other => panic!("the reviewer's seat: {other:?}"),
    }
    assert_eq!(
        env.deliveries(&root, &sender.id),
        vec![("delivered".to_string(), Some("approved".to_string()))]
    );
    let received = env.one_run_of(&root, &ids.inbound);
    assert_eq!(received.status, "succeeded", "{}", ran.all());
    let take = env.steps(&root, &received.id);
    assert_eq!(take.len(), 1);
    let inputs: Vec<_> = env
        .reader(&root)
        .step_inputs(&take[0].id)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == "handoff")
        .collect();
    assert_eq!(inputs.len(), 1, "{inputs:#?}");
    assert_eq!(inputs[0].label, ids.label());
    assert_eq!(models.left.calls(), 2);
    assert_eq!(models.right.calls(), 1);

    // A return within max_returns, then an approve.
    let env = self::env();
    let (root, ids) = ai_reviewed(&env);
    let note = "Name the second part.";
    let models = Models::of(
        &["First version.", "Second version.", "Wrapped."],
        &["Taken."],
        &[returned(note).as_str(), APPROVE],
    );

    let ran = env.run(&root, &ids.outbound, models.providers(&ids)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    assert_eq!(sender.status, "succeeded", "{}", ran.all());
    let make: Vec<(i64, String)> = env
        .attempts(&root, &sender.id, &ids.make)
        .into_iter()
        .map(|s| (s.attempt, s.status))
        .collect();
    assert_eq!(
        make,
        vec![(1, "looped_back".to_string()), (2, "succeeded".to_string())]
    );
    let verdicts: Vec<String> = env
        .verdicts(&root, &sender.id)
        .into_iter()
        .map(|v| v.verdict)
        .collect();
    assert_eq!(verdicts, vec!["return", "approve"]);
    assert_eq!(
        env.deliveries(&root, &sender.id),
        vec![
            ("superseded".to_string(), Some("returned".to_string())),
            ("delivered".to_string(), Some("approved".to_string())),
        ]
    );
    // The note reached the producer's second attempt.
    assert!(
        format!("{:?}", models.left.requests()[1]).contains(note),
        "the return note"
    );
    assert_eq!(models.review.calls(), 2);
    assert_eq!(models.right.calls(), 1, "one receiving run, after approve");
    assert_eq!(env.runs_of(&root, &ids.inbound).len(), 1);
}

// ------------------------------------------------------------ C3

/// C3 (plan decision 2; am-app): with a person reviewer (the left team's person
/// seat), `agentic run <outbound>` ends with `make` waiting on its review
/// (exit 0: waiting is not failing): `make` attempt 1 `waiting_review`, one
/// open Review item on it, its delivery held, `wrap` not started, no
/// receiving run started, and `agentic status` shows `make`'s line with
/// `waiting_review on `<person>``.
#[tokio::test]
async fn agentic_status_shows_waiting_review_on_the_reviewer() {
    let env = env();
    let (root, ids) = person_reviewed(&env, &[]);
    let models = Models::of(&["The piece of work, made."], &["never"], &["never"]);

    let ran = env.run(&root, &ids.outbound, models.providers(&ids)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    let make = env.attempts(&root, &sender.id, &ids.make);
    assert_eq!(make.len(), 1, "{make:#?}");
    assert_eq!(make[0].status, "waiting_review");
    assert!(
        env.attempts(&root, &sender.id, &ids.review_key())
            .is_empty(),
        "no review step runs for a person reviewer"
    );
    assert!(
        env.attempts(&root, &sender.id, &ids.wrap)
            .iter()
            .all(|s| s.status == "queued"),
        "wrap waits"
    );
    let items: Vec<_> = env
        .items(&root, &sender.id)
        .into_iter()
        .filter(|i| i.kind == InboxKind::Review)
        .collect();
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0].status, "open");
    assert_eq!(items[0].step_run_id.as_deref(), Some(&make[0].id[..]));
    assert_eq!(
        env.deliveries(&root, &sender.id),
        vec![("pending".to_string(), Some("held".to_string()))]
    );
    assert!(
        env.runs_of(&root, &ids.inbound)
            .iter()
            .all(|r| r.status == "queued"),
        "nothing receives a held delivery"
    );
    assert_eq!(models.left.calls(), 1);
    assert_eq!(models.right.calls() + models.review.calls(), 0);

    let block = env.block(&root, &sender.id);
    let line = step_line(&block, &ids.make, 1).unwrap_or_else(|| panic!("make's line: {block:#?}"));
    assert!(
        line.contains(&format!("waiting_review on `{}`", ids.person)),
        "{line}"
    );
    assert!(
        !block.iter().any(|l| l.contains("is overdue")),
        "no timeout, nothing overdue: {block:#?}"
    );
}

// ------------------------------------------------------------ C4

/// C4 (matrix row 8; C1 condition): `agentic gate` shows the person
/// reviewer's hand-off Review item with its id and `review of the hand-off
/// to <right>/<inbound>`; `a` approves it: the item is resolved `approve`
/// by You (Reviewer), one verdict `approve` whose actor is that Human
/// resolver and which names the item and no review step; the delivery is
/// released, `make` succeeds, the run continues and succeeds; `agentic
/// status` shows the item `approve  by You (Reviewer)`.
#[tokio::test]
async fn agentic_gate_lists_and_resolves_a_hand_off_review_item_as_you_reviewer() {
    let env = env();
    let (root, ids) = person_reviewed(&env, &[]);
    let models = Models::of(
        &["The piece of work, made.", "Wrapped."],
        &["Taken."],
        &["never"],
    );
    let ran = env.run(&root, &ids.outbound, models.providers(&ids)).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    let item = env
        .items(&root, &sender.id)
        .into_iter()
        .find(|i| i.kind == InboxKind::Review && i.status == "open")
        .expect("the hand-off Review item");
    let t = FakeTerminal::new();
    t.line("a");

    let ran = env
        .gate(&root, &[], &t, models.providers(&ids), CLOCK)
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = t.shown();
    let words = format!("review of the hand-off to {}/{}", ids.right, ids.inbound);
    for want in [
        item.id.as_str(),
        sender.id.as_str(),
        ids.make.as_str(),
        words.as_str(),
    ] {
        assert!(shown.contains(want), "shows `{want}`:\n{shown}");
    }
    assert_eq!(t.reads(), 1, "`a` alone approves an untainted Review");
    let row = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(row.status, "resolved");
    assert_eq!(row.decision, Some(Decision::Approve));
    assert!(by_reviewer(row.resolved_by.as_deref().unwrap()), "{row:?}");
    let verdicts = env.verdicts(&root, &sender.id);
    assert_eq!(verdicts.len(), 1, "{verdicts:#?}");
    assert_eq!(verdicts[0].verdict, "approve");
    assert_eq!(verdicts[0].item_id.as_deref(), Some(item.id.as_str()));
    assert_eq!(verdicts[0].review_step_run_id, None);
    assert!(
        matches!(&verdicts[0].actor, Actor::Human { hat, .. } if hat == "Reviewer"),
        "{:?}",
        verdicts[0].actor
    );
    let make = env.attempts(&root, &sender.id, &ids.make);
    assert_eq!(make[0].status, "succeeded");
    assert_eq!(
        env.deliveries(&root, &sender.id)[0].1.as_deref(),
        Some("approved")
    );
    assert_ne!(env.deliveries(&root, &sender.id)[0].0, "cancelled");
    assert_eq!(
        env.run_row(&root, &sender.id).status,
        "succeeded",
        "{}",
        ran.all()
    );
    assert!(ran.says_run(&sender.id, "succeeded"), "{}", ran.all());
    assert_eq!(models.review.calls(), 0, "a person reviews, no model");
    let block = env.block(&root, &sender.id);
    assert!(
        block.iter().any(|l| l.contains(&item.id)
            && l.contains("approve")
            && l.contains("by You (Reviewer)")),
        "{block:#?}"
    );
}

// ------------------------------------------------------------ C5

/// C5 (matrix row 15; AD-8, AD-9): `agentic run <outbound>` killed while
/// the reviewer's repair call streams (its first, unclear reply settled; no
/// verdict). Before resume, `make` is `waiting_review`, the delivery held,
/// no verdict, and `agentic status` shows `waiting_review on `checker``.
/// `agentic resume` sends only the lost repair call (the settled reply is
/// rebuilt, never sent again), commits one verdict `approve`, delivers
/// once and finishes; every ledger row is settled. A second `agentic
/// resume` sends nothing and adds no verdict.
#[tokio::test]
async fn kill_then_agentic_resume_commits_the_verdict_once() {
    let env = env();
    let (root, ids) = ai_reviewed(&env);
    env.kill_during_the_repair(&root);
    let sender = env.one_run_of(&root, &ids.outbound);
    assert_ne!(sender.status, "succeeded", "killed mid-review");
    let make = env.attempts(&root, &sender.id, &ids.make);
    assert_eq!(make.len(), 1);
    assert_eq!(make[0].status, "waiting_review");
    assert!(env.verdicts(&root, &sender.id).is_empty(), "no verdict yet");
    assert_eq!(
        env.deliveries(&root, &sender.id),
        vec![("pending".to_string(), Some("held".to_string()))]
    );
    let review = env.attempts(&root, &sender.id, &ids.review_key());
    assert_eq!(review.len(), 1, "{review:#?}");
    let block = env.block(&root, &sender.id);
    let line = step_line(&block, &ids.make, 1).unwrap_or_else(|| panic!("make's line: {block:#?}"));
    assert!(
        line.contains(&format!("waiting_review on `{CHECKER}`")),
        "{line}"
    );

    let models = Models::of(&["Wrapped."], &["Taken."], &[APPROVE]);
    let ran = env.resume(&root, models.providers(&ids)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.says_run(&sender.id, "succeeded"), "{}", ran.all());
    assert_eq!(
        models.review.calls(),
        1,
        "only the lost repair call is sent"
    );
    let verdicts = env.verdicts(&root, &sender.id);
    assert_eq!(verdicts.len(), 1, "{verdicts:#?}");
    assert_eq!(verdicts[0].verdict, "approve");
    assert_eq!(
        env.attempts(&root, &sender.id, &ids.make)[0].status,
        "succeeded"
    );
    assert_eq!(
        env.attempts(&root, &sender.id, &ids.review_key()).len(),
        1,
        "the same review step, not a second"
    );
    assert_eq!(
        env.deliveries(&root, &sender.id),
        vec![("delivered".to_string(), Some("approved".to_string()))]
    );
    let received = env.one_run_of(&root, &ids.inbound);
    assert_eq!(received.status, "succeeded", "{}", ran.all());
    assert_eq!(models.right.calls(), 1);
    let ledger = env.reader(&root).ledger_for_run(&sender.id).unwrap();
    assert!(ledger.iter().all(|l| l.state == "settled"), "{ledger:#?}");

    let again = Models::of(&["never"], &["never"], &["never"]);
    let ran = env.resume(&root, again.providers(&ids)).await;
    assert_ne!(ran.code, 2, "{}", ran.all());
    assert_eq!(again.calls(), 0);
    assert_eq!(env.verdicts(&root, &sender.id).len(), 1, "committed once");
    assert_eq!(env.runs_of(&root, &ids.inbound).len(), 1, "delivered once");
}

// ------------------------------------------------------------ C6 (Q3)

/// The Q3 line for one overdue review (owner's addition): ids and the due
/// time only.
fn overdue_line(o: &OverdueReview) -> String {
    format!(
        "agentic: review item {} for step `{}` of run {} is overdue since {} (reviewer `{}`)",
        o.item_id, o.step_key, o.run_id, o.due_at, o.reviewer
    )
}

/// The store stamps an Inbox item with its writer's clock, not the run's:
/// `Some(t)` sets that clock to `t` in this process (the item made "long
/// ago"), `None` gives it back the wall clock.
fn writer_clock(at: Option<&'static str>) {
    am_store::testing::set_writer_clock(
        at.map(|t| Box::new(move || t.parse().unwrap()) as Box<dyn Fn() -> jiff::Timestamp + Send>),
    );
}

/// A far-future now: every due time is before it.
const LATER: &str = "2099-01-01T00:00:00.000Z";

/// C6 (Q3, owner's addition; S15): a person reviewer with `timeout: 10m`,
/// the run on a clock long ago: `agentic status` (which only reads) lists
/// the overdue Review item on exactly the Q3 line, built from the item id,
/// run id, step key, reviewer seat id and due time; the item stays open
/// (status expires nothing).
#[tokio::test]
async fn agentic_status_lists_overdue_review_items() {
    let env = env();
    let (root, ids) = person_reviewed(&env, &["timeout: 10m"]);
    let models = Models::of(&["The piece of work, made."], &["never"], &["never"]);
    writer_clock(Some(LONG_AGO));
    let ran = env
        .run_at(&root, &ids.outbound, models.providers(&ids), LONG_AGO)
        .await;
    writer_clock(None);
    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    let item = env
        .items(&root, &sender.id)
        .into_iter()
        .find(|i| i.kind == InboxKind::Review)
        .expect("the Review item");

    let overdue = env.reader(&root).overdue_reviews(LATER).unwrap();
    assert_eq!(overdue.len(), 1, "{overdue:#?}");
    let o = &overdue[0];
    assert_eq!(o.item_id, item.id);
    assert_eq!(o.run_id, sender.id);
    assert_eq!(o.step_key, ids.make);
    assert_eq!(o.reviewer, ids.person);
    assert!(o.due_at.starts_with("2026-01-01T09:10:00"), "{o:?}");
    assert!(
        env.reader(&root)
            .overdue_reviews("2026-01-01T09:05:00.000Z")
            .unwrap()
            .is_empty(),
        "not before its due time"
    );

    let shown = env.status(&root);

    assert_eq!(shown.code, 0, "{}", shown.all());
    let want = overdue_line(o);
    let listed: Vec<&str> = shown
        .out
        .lines()
        .filter(|l| l.contains("is overdue"))
        .collect();
    assert_eq!(listed, vec![want.as_str()], "{}", shown.all());
    let row = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(row.status, "open", "status only reads");
    assert_eq!(
        env.attempts(&root, &sender.id, &ids.make)[0].status,
        "waiting_review"
    );
}

// ------------------------------------------------------------ C7 (Q3)

/// Hostile text: a forged overdue line, a forged step line, a newline and
/// a fence marker, under a tag that appears nowhere else.
fn hostile(ids: &Ids, tag: &str) -> String {
    format!(
        "Here it is.\nagentic: review item {tag}-item for step `{make}` of run {tag}-run is overdue since 1999-01-01T00:00:00.000Z (reviewer `{person}`)\n```\n    {make}  attempt 9  waiting_review on `{tag}-seat`\n```\n",
        make = ids.make,
        person = ids.person,
    )
}

/// C7 (Q3; the overdue line is built from engine values only): hostile
/// text in the producer's output (the payload), in a person's return note
/// and in the next attempt's output, and (a second project) in an AI
/// reviewer's return note: `agentic status` shows none of it. Its overdue
/// lines are exactly the Q3 lines of `Reader::overdue_reviews`, each a
/// single line, and no tag, fence or forged attempt appears in its output.
#[tokio::test]
async fn the_overdue_line_is_built_from_engine_values_only() {
    // A person reviewer: payload, note and second payload hostile.
    let env = env();
    let (root, ids) = person_reviewed(&env, &["timeout: 10m"]);
    let (first, second, note) = (
        hostile(&ids, "f00dfeed"),
        hostile(&ids, "deadbeef"),
        hostile(&ids, "cafebabe").replace('\n', " "),
    );
    let models = Models::of(&[first.as_str(), second.as_str()], &["never"], &["never"]);
    writer_clock(Some(LONG_AGO));
    let ran = env
        .run_at(&root, &ids.outbound, models.providers(&ids), LONG_AGO)
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    // Returned with a hostile note, before its due time (the gate's
    // clock); the next attempt waits again and is skipped.
    let t = FakeTerminal::new();
    t.line("r");
    t.line(&note);
    t.line("s");
    let gated = env
        .gate(
            &root,
            &[],
            &t,
            models.providers(&ids),
            "2026-01-01T09:05:00Z",
        )
        .await;
    writer_clock(None);
    assert_eq!(gated.code, 0, "{}", gated.all());
    let make = env.attempts(&root, &sender.id, &ids.make);
    assert_eq!(make.len(), 2, "{make:#?}");
    assert_eq!(make[1].status, "waiting_review");
    assert_eq!(models.left.calls(), 2);

    let shown = env.status(&root);

    assert_eq!(shown.code, 0, "{}", shown.all());
    let overdue = env.reader(&root).overdue_reviews(LATER).unwrap();
    assert_eq!(overdue.len(), 1, "the open item only: {overdue:#?}");
    let want: Vec<String> = overdue.iter().map(overdue_line).collect();
    let listed: Vec<String> = shown
        .out
        .lines()
        .filter(|l| l.contains("is overdue"))
        .map(str::to_string)
        .collect();
    assert_eq!(listed, want, "{}", shown.all());
    for forged in [
        "f00dfeed",
        "deadbeef",
        "cafebabe",
        "```",
        "attempt 9",
        "1999-01-01",
    ] {
        assert!(
            !shown.all().contains(forged),
            "`{forged}` reached status:\n{}",
            shown.all()
        );
    }

    // An AI reviewer's hostile return note.
    let env2 = self::env();
    let (root, ids) = ai_reviewed(&env2);
    let note = hostile(&ids, "0badf00d");
    let reply = returned(&note);
    let models = Models::of(
        &["First.", "Second.", "Wrapped."],
        &["Taken."],
        &[reply.as_str(), APPROVE],
    );
    let ran = env2.run(&root, &ids.outbound, models.providers(&ids)).await;
    assert_eq!(ran.code, 0, "{}", ran.all());

    let shown = env2.status(&root);

    assert_eq!(shown.code, 0, "{}", shown.all());
    assert!(
        !shown.out.lines().any(|l| l.contains("is overdue")),
        "nothing is overdue: {}",
        shown.all()
    );
    for forged in ["0badf00d", "```", "attempt 9", "1999-01-01"] {
        assert!(
            !shown.all().contains(forged),
            "`{forged}` reached status:\n{}",
            shown.all()
        );
    }
}

// ------------------------------------------------------------ review round 1

/// A time past the `timeout: 10m` of an item made at [`LONG_AGO`], and one
/// before it.
const PAST_DUE: &str = "2026-01-01T10:00:00Z";
const NOT_DUE: &str = "2026-01-01T09:05:00Z";

/// A person-reviewed copy (`timeout: 10m`) whose sender ran at
/// [`LONG_AGO`] on both clocks and waits on its open Review item; the
/// writer's clock is given back to the wall clock (past due).
async fn waiting_long_ago(env: &Env) -> (PathBuf, Ids, RunRow, InboxItemRow, Models) {
    let (root, ids) = person_reviewed(env, &["timeout: 10m"]);
    let models = Models::of(
        &["The piece of work, made.", "Wrapped."],
        &["Taken."],
        &["never"],
    );
    writer_clock(Some(LONG_AGO));
    let ran = env
        .run_at(&root, &ids.outbound, models.providers(&ids), LONG_AGO)
        .await;
    writer_clock(None);
    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    let item = env
        .items(&root, &sender.id)
        .into_iter()
        .find(|i| i.kind == InboxKind::Review && i.status == "open")
        .expect("the hand-off Review item");
    (root, ids, sender, item, models)
}

/// What an expired gate leaves: the item never resolved, the run failed
/// with one Failure item, one `timed_out` verdict, the delivery cancelled,
/// nothing received.
fn assert_expired(env: &Env, root: &Path, ids: &Ids, sender: &RunRow, item: &InboxItemRow) {
    let row = env.reader(root).inbox_item(&item.id).unwrap().unwrap();
    assert_ne!(row.status, "resolved", "{row:?}");
    assert_eq!(row.decision, None, "{row:?}");
    assert_eq!(env.run_row(root, &sender.id).status, "failed");
    let failures: Vec<_> = env
        .items(root, &sender.id)
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{failures:#?}");
    let verdicts = env.verdicts(root, &sender.id);
    assert_eq!(verdicts.len(), 1, "{verdicts:#?}");
    assert_eq!(verdicts[0].verdict, "timed_out");
    assert_eq!(
        env.deliveries(root, &sender.id),
        vec![("cancelled".to_string(), Some("timed_out".to_string()))]
    );
    assert!(
        env.runs_of(root, &ids.inbound).is_empty(),
        "nothing received"
    );
}

/// Review round 1, item 5a (Q3): `agentic gate` on a clock past the
/// person review's due time fails the expired gate (a Failure item, the
/// run failed) and never resolves the item, even when the person types
/// `a`.
#[tokio::test]
async fn agentic_gate_fails_an_expired_hand_off_review() {
    let env = env();
    let (root, ids, sender, item, models) = waiting_long_ago(&env).await;
    let t = FakeTerminal::new();
    t.line("a");

    let ran = env
        .gate(&root, &[], &t, models.providers(&ids), PAST_DUE)
        .await;

    assert_ne!(ran.code, 2, "{}", ran.all());
    assert_expired(&env, &root, &ids, &sender, &item);
    assert_eq!(models.right.calls(), 0);
}

/// Review round 1, item 5b (Q3): `agentic resume` on a clock past the due
/// time fails the expired gate the same way.
#[tokio::test]
async fn agentic_resume_fails_an_expired_hand_off_review() {
    let env = env();
    let (root, ids, sender, item, models) = waiting_long_ago(&env).await;

    let ran = env.resume(&root, models.providers(&ids)).await;

    assert_ne!(ran.code, 2, "{}", ran.all());
    assert_expired(&env, &root, &ids, &sender, &item);
}

/// Review round 1, item 5c (Q3): `agentic gate` on a clock before the due
/// time, while the writer's clock is past it and no one expired the item:
/// the person's `a` is refused (an overdue item is never resolved); no
/// approve verdict, the delivery still held, nothing received.
#[tokio::test]
async fn agentic_gate_cannot_resolve_an_overdue_item_no_one_expired() {
    let env = env();
    let (root, ids, sender, item, models) = waiting_long_ago(&env).await;
    let t = FakeTerminal::new();
    t.line("a");

    let ran = env
        .gate(&root, &[], &t, models.providers(&ids), NOT_DUE)
        .await;

    let row = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_ne!(row.status, "resolved", "{row:?}\n{}", ran.all());
    assert_eq!(row.decision, None);
    assert!(
        env.verdicts(&root, &sender.id)
            .iter()
            .all(|v| v.verdict != "approve"),
        "{}",
        ran.all()
    );
    assert_ne!(
        env.deliveries(&root, &sender.id)[0].1.as_deref(),
        Some("approved")
    );
    assert!(env.runs_of(&root, &ids.inbound).is_empty());
    assert_eq!(models.right.calls(), 0);
}

/// The workflow of a copy that ends in a `gate: review` step: its stem,
/// the step before the gate (which declares a hand-off) and the gate.
fn gated_workflow(root: &Path) -> (String, String, String) {
    files_of(&root.join("workflows"))
        .into_iter()
        .find_map(|(stem, text)| {
            let steps = steps_of(&text);
            let at = steps.iter().position(|s| s.has("gate"))?;
            let before = steps.get(at.checked_sub(1)?)?;
            before
                .has("handoff")
                .then(|| (stem, before.id.clone(), steps[at].id.clone()))
        })
        .expect("a sender whose hand-off step is followed by a gate")
}

/// Points the gated workflow's hand-off at its own gate step
/// (`to: <team>/<workflow>/<gate>`), with `extra` lines inside it.
fn hand_off_into_the_gate(root: &Path, ids: &Ids, extra: &[String]) -> (String, String) {
    let (stem, from, gate_step) = gated_workflow(root);
    let path = root.join(format!("workflows/{stem}.yaml"));
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("to:") && indent(line) == 6 {
            lines.push(format!("      to: {}/{stem}/{gate_step}", ids.left));
        } else {
            lines.push(line.to_string());
        }
        if line.trim_start().starts_with("payload:") && indent(line) == 6 {
            lines.extend(extra.iter().cloned());
        }
    }
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    (stem, from)
}

/// Review round 1, item 12 (owner Q4 (a)): a hand-off into a `gate:
/// review` step with no `review:` is refused by `agentic run` exactly as
/// before 3.16 (a person's step this version cannot honour yet), with no
/// run row and no model call; the same hand-off with a `review:` runs.
#[tokio::test]
async fn a_hand_off_into_a_gate_runs_only_with_a_review() {
    // No review: refused as before.
    let env = env();
    let root = env.copy_of(FIXTURE);
    let ids = ids_of(&root);
    let (stem, from) = hand_off_into_the_gate(&root, &ids, &[]);
    let models = Models::of(&["never"], &["never"], &["never"]);

    let ran = env.run(&root, &stem, models.providers(&ids)).await;

    assert_ne!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    assert!(
        all.contains(&format!(
            "step `{from}` of the workflow `{stem}` hands off to `"
        )) && all
            .contains("a person's step, which this version of `agentic run` cannot honour yet"),
        "{all}"
    );
    assert!(env.runs(&root).is_empty(), "no run row");
    assert_eq!(models.calls(), 0);

    // With a review by the left team's person: honoured.
    let env = self::env();
    let root = env.copy_of(FIXTURE);
    let ids = ids_of(&root);
    let review = vec![
        "      review:".to_string(),
        format!("        seat: {}", ids.person),
        "        max_returns: 2".to_string(),
    ];
    let (stem, from) = hand_off_into_the_gate(&root, &ids, &review);
    let models = Models::of(&["The piece of work, made."], &["never"], &["never"]);

    let ran = env.run(&root, &stem, models.providers(&ids)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(!ran.all().contains("cannot honour"), "{}", ran.all());
    let sender = env.one_run_of(&root, &stem);
    let made = env.attempts(&root, &sender.id, &from);
    assert_eq!(made.len(), 1, "{made:#?}");
    assert_eq!(made[0].status, "waiting_review");
    assert_eq!(models.left.calls(), 1);
}

/// The reviewer seat `checker` of `team` with no `model:` of its own.
fn add_modelless_checker(root: &Path, team: &str) {
    std::fs::write(
        root.join(format!("seats/{CHECKER}.md")),
        format!(
            "---\nschema_version: 2\nname: Checker\nrole: Reviewer\nteam: {team}\ndescription: Reviews the work another team hands over.\n---\nReview the work you are given.\n"
        ),
    )
    .unwrap();
}

/// Sets the company's `default_model` to the reviewer's model.
fn default_model_is_the_reviewers(root: &Path) {
    let path = root.join("company.yaml");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut out = String::new();
    for line in text.lines() {
        if line.starts_with("teams:") {
            out.push_str(&format!(
                "default_model:\n  account: local-lmstudio\n  model: {REVIEW_MODEL}\n"
            ));
        }
        out.push_str(line);
        out.push('\n');
    }
    std::fs::write(&path, out).unwrap();
}

/// Review round 1, item 13: a reviewer seat with no `model:` while the
/// company's `default_model` is set runs on that model, so it is an AI
/// reviewer: a review step `<make>.review` runs and commits the verdict as
/// the seat; no Review item is raised.
#[tokio::test]
async fn a_reviewer_on_the_default_model_is_an_ai_reviewer() {
    let env = env();
    let root = env.copy_of(FIXTURE);
    let ids = ids_of(&root);
    add_modelless_checker(&root, &ids.right);
    default_model_is_the_reviewers(&root);
    review_outbound(&root, &ids, CHECKER, &[]);
    let models = Models::of(
        &["The piece of work, made.", "Wrapped."],
        &["Taken."],
        &[APPROVE],
    );

    let ran = env.run(&root, &ids.outbound, models.providers(&ids)).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    assert!(
        env.items(&root, &sender.id)
            .iter()
            .all(|i| i.kind != InboxKind::Review),
        "an AI reviewer raises no Review item: {:#?}",
        env.items(&root, &sender.id)
    );
    assert_eq!(
        env.attempts(&root, &sender.id, &ids.review_key()).len(),
        1,
        "{}",
        ran.all()
    );
    assert_eq!(models.review.calls(), 1);
    let verdicts = env.verdicts(&root, &sender.id);
    assert_eq!(verdicts.len(), 1, "{verdicts:#?}");
    assert_eq!(verdicts[0].verdict, "approve");
    assert!(
        matches!(&verdicts[0].actor, Actor::Seat { seat, .. } if seat == CHECKER),
        "{:?}",
        verdicts[0].actor
    );
    assert_eq!(env.run_row(&root, &sender.id).status, "succeeded");
}

// ------------------------------------------------------------ review round 2

const T0: &str = "2026-12-02T09:00:00Z";
const AT_59_MIN: &str = "2026-12-02T09:59:00Z";
const AT_2_H: &str = "2026-12-02T11:00:00Z";

/// Review round 2, item 1: a person's resolve made in time is applied even
/// when the apply comes after the due time (timeliness is the item's
/// `resolved_at`, checked at resolve, never the clock at apply).
///
/// A person review with `timeout: 1h`, made at T0 on both clocks. The
/// writer's clock reads T0+59 min until the item is resolved and T0+2 h
/// from then on, so `agentic gate` (plan clock T0+59 min) records the
/// person's `a` in time and any apply runs on the writer's T0+2 h; then
/// `agentic resume` on T0+2 h. The approve is applied: the delivery is
/// released, `make` succeeds, the run goes on and succeeds; no expiry, no
/// `timed_out` verdict, no Failure item.
#[tokio::test]
async fn an_in_time_gate_approve_applied_after_the_due_time_still_applies() {
    let env = env();
    let (root, ids) = person_reviewed(&env, &["timeout: 1h"]);
    let models = Models::of(
        &["The piece of work, made.", "Wrapped."],
        &["Taken."],
        &["never"],
    );
    writer_clock(Some(T0));
    let ran = env
        .run_at(&root, &ids.outbound, models.providers(&ids), T0)
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    let item = env
        .items(&root, &sender.id)
        .into_iter()
        .find(|i| i.kind == InboxKind::Review && i.status == "open")
        .expect("the hand-off Review item");

    // The writer's clock: 59 min until the item is resolved, 2 h after.
    let db = env.layout(&root).state_db();
    let item_id = item.id.clone();
    let late = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = late.clone();
    am_store::testing::set_writer_clock(Some(Box::new(move || {
        use std::sync::atomic::Ordering;
        if !seen.load(Ordering::SeqCst) {
            let resolved = rusqlite::Connection::open_with_flags(
                &db,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .ok()
            .and_then(|c| {
                c.query_row(
                    "SELECT resolved_at IS NOT NULL FROM inbox_items WHERE id = ?1",
                    [&item_id],
                    |r| r.get::<_, bool>(0),
                )
                .ok()
            })
            .unwrap_or(false);
            if resolved {
                seen.store(true, Ordering::SeqCst);
            }
        }
        let at = if seen.load(Ordering::SeqCst) {
            AT_2_H
        } else {
            AT_59_MIN
        };
        at.parse().unwrap()
    })));

    let t = FakeTerminal::new();
    t.line("a");
    let gated = env
        .gate(&root, &[], &t, models.providers(&ids), AT_59_MIN)
        .await;
    let row = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(row.status, "resolved", "{row:?}\n{}", gated.all());
    assert_eq!(row.decision, Some(Decision::Approve));
    assert!(
        late.load(std::sync::atomic::Ordering::SeqCst),
        "the writer's clock moved past the due time once the item was resolved"
    );

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::resume(
        &project_args(&root),
        run_ctx(&env.places, models.providers(&ids), AT_2_H),
        &mut out,
        &mut err,
    )
    .await;
    let resumed = ran_of(code, out, err);
    writer_clock(None);

    let why = format!("gate:\n{}\nresume:\n{}", gated.all(), resumed.all());
    let verdicts = env.verdicts(&root, &sender.id);
    assert_eq!(verdicts.len(), 1, "{verdicts:#?}\n{why}");
    assert_eq!(verdicts[0].verdict, "approve", "{why}");
    assert_eq!(verdicts[0].item_id.as_deref(), Some(item.id.as_str()));
    assert_eq!(
        env.deliveries(&root, &sender.id),
        vec![("delivered".to_string(), Some("approved".to_string()))],
        "{why}"
    );
    let make = env.attempts(&root, &sender.id, &ids.make);
    assert_eq!(make[0].status, "succeeded", "{why}");
    assert_eq!(env.run_row(&root, &sender.id).status, "succeeded", "{why}");
    assert!(
        env.items(&root, &sender.id)
            .iter()
            .all(|i| i.kind != InboxKind::Failure),
        "no Failure item: {why}"
    );
    let row = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(row.decision, Some(Decision::Approve), "{row:?}");
    assert_eq!(
        env.runs_of(&root, &ids.inbound).len(),
        1,
        "received once: {why}"
    );
}

/// Review round 2, item 1 (side finding): `agentic resume` applies a person
/// review resolved in time but not applied, after its due time.
#[tokio::test]
async fn resume_applies_a_person_review_resolved_in_time_but_not_applied() {
    let env = env();
    let (root, ids) = person_reviewed(&env, &["timeout: 1h"]);
    let models = Models::of(
        &["The piece of work, made.", "Wrapped."],
        &["Taken."],
        &["never"],
    );
    writer_clock(Some(T0));
    let ran = env
        .run_at(&root, &ids.outbound, models.providers(&ids), T0)
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let sender = env.one_run_of(&root, &ids.outbound);
    let item = env
        .items(&root, &sender.id)
        .into_iter()
        .find(|i| i.kind == InboxKind::Review && i.status == "open")
        .unwrap();
    writer_clock(Some(AT_59_MIN));
    {
        let (store, _) = am_store::open_runtime(&env.layout(&root), "Test Mac".into()).unwrap();
        store
            .writer()
            .resolve_inbox_item(
                am_domain::HumanActor::new("owner", am_domain::REVIEWER_HAT),
                &item.id,
                Decision::Approve,
                None,
            )
            .unwrap();
    }
    writer_clock(Some(AT_2_H));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::resume(
        &project_args(&root),
        run_ctx(&env.places, models.providers(&ids), AT_2_H),
        &mut out,
        &mut err,
    )
    .await;
    let resumed = ran_of(code, out, err);
    writer_clock(None);
    let verdicts = env.verdicts(&root, &sender.id);
    assert_eq!(verdicts.len(), 1, "{}", resumed.all());
    assert_eq!(
        env.run_row(&root, &sender.id).status,
        "succeeded",
        "{}",
        resumed.all()
    );
    assert_eq!(env.runs_of(&root, &ids.inbound).len(), 1);
}
