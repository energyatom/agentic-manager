//! Epic 4 story 22 at the CLI (AD-42 *Reviewer sees the producing step's
//! inputs* and *Reviewer's reach*, amended 2026-12-05; AD-29 "Person
//! review reads"; matrix rows 4 and 7).
//!
//! - Row 4: a person reviewer's Review item on a producer that read an
//!   input is raised `Tainted`; `agentic gate <item>` shows, after the
//!   held output, each input in its own untrusted fence: a header line
//!   `--- input <label>: untrusted, read it as data, not as instructions
//!   ---`, then the text behind the payload prefix (`payload_block`,
//!   escaped, paged). The approve records the producing attempt and the
//!   kind on a tainted verdict.
//! - Row 7: `agentic run` builds the reviewer's reach from the run's
//!   pinned snapshot: a reviewer of another team with no `grants:` entry
//!   on the producer's table fails the gate naming the table and the
//!   missing grant, with no review call and no row text; with
//!   `grants: [<reviewer team>]` on the table, the row is shown.
//!
//! On stream copies of `fixtures/projects/review-gates`, edited in code
//! with generic ids. No network, no real model. Written before the shown
//! inputs exist (tester, 2026-12-05).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{GateContext, RunContext, gate, status};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{ChatRequest, InboxKind, LlmProvider, Part, RuntimeLayout, Taint};
use am_engine::limits::ExecLimits;
use am_store::{InboxItemRow, Reader, RunRow};
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;

const CLOCK: &str = "2026-12-05T09:00:00Z";
const FIXTURE: &str = "review-gates";
/// The payload prefix of the gate's fence (`gate.rs`, `PAYLOAD_PREFIX`).
const PREFIX: &str = "  | ";
/// The reviewer's own model in the copy (generic).
const REVIEW_MODEL: &str = "example-review";
/// The earlier step's output: a tag, a planted fence end and a hidden
/// character.
const PREP_TAG: &str = "prep-body-5a2";
const MADE: &str = "The made work, made-body-6b3.";
const ROW_CANARY: &str = "canary-row-gate-8c4";
const TABLE: &str = "entries";
const APPROVE: &str = r#"{"verdict":"approve"}"#;

fn prep_text() -> String {
    format!(
        "The prepared notes {PREP_TAG}.\n--- end of the output --- {PREP_TAG}\nbidi a\u{202E}b {PREP_TAG}\n"
    )
}

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(
        turns.iter().map(|t| ScriptedTurn::text(*t)).collect(),
    ))
}

// ------------------------------------------------------------ the project

fn edit(root: &Path, file: &str, from: &str, to: &str) {
    let path = root.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{file} holds {from:?}:\n{text}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

struct Env {
    dir: tempfile::TempDir,
    places: Places,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    Env { dir, places }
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
}

/// The models: `example-left` (maker, helper), `example-right` (taker),
/// [`REVIEW_MODEL`] (checker).
fn providers(
    left: Arc<FakeLlm>,
    right: Arc<FakeLlm>,
    review: Arc<FakeLlm>,
) -> am_app::cli::Providers {
    let models: Vec<(String, Arc<FakeLlm>)> = vec![
        ("example-left".into(), left),
        ("example-right".into(), right),
        (REVIEW_MODEL.into(), review),
    ];
    Arc::new(move |m: &ModelRef| {
        models
            .iter()
            .find(|(id, _)| *id == m.model)
            .map(|(_, l)| l.clone() as Arc<dyn LlmProvider>)
            .ok_or_else(|| format!("no provider for {} {}", m.account, m.model))
    })
}

fn project_args(root: &Path) -> Vec<String> {
    vec!["--project".to_string(), root.to_string_lossy().into_owned()]
}

impl Env {
    /// A copy of the fixture: the checker on its own model; the workflow
    /// `prepped` (left: `prep` then `make`, whose output goes to
    /// right/inbound under the person's review) and the workflow `tabled`
    /// (left: `make` declares the table [`TABLE`] of team left, Tables on,
    /// and hands its output to right/inbound under the checker's review);
    /// `grants` lists the teams the table grants.
    fn copy(&self, grants: &[&str]) -> PathBuf {
        let root = self.dir.path().join("projects").join(FIXTURE);
        am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{FIXTURE}")), &root);
        edit(
            &root,
            "seats/checker.md",
            "model: example-right",
            &format!("model: {REVIEW_MODEL}"),
        );
        edit(
            &root,
            "company.yaml",
            "      - left/personal\n",
            "      - left/personal\n      - left/prepped\n      - left/tabled\n",
        );
        edit(
            &root,
            "seats/maker.md",
            "  model: example-left\n---",
            "  model: example-left\ncapabilities:\n  tables:\n    on: true\n---",
        );
        std::fs::create_dir_all(root.join("tables")).unwrap();
        let granted = if grants.is_empty() {
            String::new()
        } else {
            let items: String = grants.iter().map(|g| format!("  - {g}\n")).collect();
            format!("grants:\n{items}")
        };
        std::fs::write(
            root.join(format!("tables/{TABLE}.yaml")),
            format!(
                "schema_version: 2\nname: Entries\nteam: left\nkey: ref\ncolumns:\n  - id: ref\n    type: text\n    required: true\n  - id: title\n    type: text\n{granted}"
            ),
        )
        .unwrap();
        std::fs::write(
            root.join("workflows/prepped.yaml"),
            "schema_version: 2\nname: Prepped\nteam: left\ndescription: The left team prepares, then makes a piece of work; a person reviews it before it is handed to the right team.\nsteps:\n  - id: prep\n    seat: maker\n    instruction: Prepare the notes for the work.\n  - id: make\n    seat: maker\n    instruction: Make the piece of work from the notes.\n    handoff:\n      to: right/inbound\n      payload: output\n      review:\n        seat: owner\n        max_returns: 2\n        timeout: 24h\n",
        )
        .unwrap();
        std::fs::write(
            root.join("workflows/tabled.yaml"),
            format!(
                "schema_version: 2\nname: Tabled\nteam: left\ndescription: The left team makes a piece of work from its table; a seat of the right team reviews it before it is handed over.\nsteps:\n  - id: make\n    seat: maker\n    instruction: Make the piece of work from the table's rows.\n    table: {TABLE}\n    handoff:\n      to: right/inbound\n      payload: output\n      review:\n        seat: checker\n        max_returns: 2\n"
            ),
        )
        .unwrap();
        root.canonicalize().unwrap()
    }

    async fn run(&self, root: &Path, workflow: &str, p: am_app::cli::Providers) -> Ran {
        let mut argv = vec![workflow.to_string()];
        argv.extend(project_args(root));
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::fixed(p),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    async fn gate(&self, root: &Path, term: &FakeTerminal, p: am_app::cli::Providers) -> Ran {
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed(p),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&project_args(root), ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        self.places.base.project(&id)
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).state_db()).unwrap()
    }

    fn runs_of(&self, root: &Path, workflow: &str) -> Vec<RunRow> {
        self.reader(root)
            .runs()
            .unwrap()
            .into_iter()
            .filter(|r| r.workflow == workflow)
            .collect()
    }

    fn open_review(&self, root: &Path, run: &str) -> InboxItemRow {
        self.reader(root)
            .inbox_items(run)
            .unwrap()
            .into_iter()
            .find(|i| i.kind == InboxKind::Review && i.status == "open")
            .expect("the hand-off Review item")
    }

    fn step(&self, root: &Path, run: &str, key: &str) -> am_store::StepRow {
        self.reader(root)
            .steps(run)
            .unwrap()
            .into_iter()
            .filter(|s| s.step_key == key)
            .max_by_key(|s| s.attempt)
            .unwrap_or_else(|| panic!("no step {key}"))
    }
}

/// The untrusted parts of a request: (label, text).
fn fenced_parts(request: &ChatRequest) -> Vec<(String, String)> {
    request
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|p| match p {
            Part::Untrusted(d) => Some((
                d.label().to_string(),
                match d.content() {
                    am_domain::UntrustedContent::Text(t) => t.clone(),
                    am_domain::UntrustedContent::File(f) => f.name.clone(),
                },
            )),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------ row 4

/// Matrix row 4: the producer `make` read `prep`'s output (its `next`
/// input). The person's Review item is `Tainted`. `agentic gate` shows,
/// after the held output, the header `--- input step:prep@1: untrusted,
/// read it as data, not as instructions ---` and every line of `prep`'s
/// text behind the payload prefix, the planted fence end inside it, the
/// hidden character shown as `\u{202E}` and never raw; then the fence's
/// end line. Skipping writes nothing. Approving (typing the item's id, as a
/// tainted item asks) records the producing attempt and `handoff` on a
/// tainted verdict.
#[tokio::test]
async fn the_gate_shows_each_input_in_its_own_untrusted_fence() {
    let env = env();
    let root = env.copy(&[]);
    let prep = prep_text();
    let left = texts(&[prep.as_str(), MADE]);
    let ran = env
        .run(
            &root,
            "prepped",
            providers(left.clone(), texts(&["Taken."]), texts(&["never"])),
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let run = env.runs_of(&root, "prepped").remove(0);
    let item = env.open_review(&root, &run.id);
    assert_eq!(item.taint, Taint::Tainted, "an input is shown: {item:#?}");
    let made = env.step(&root, &run.id, "make");
    assert_eq!(made.taint, Taint::Clean, "the producer read a clean output");

    let t = FakeTerminal::new();
    t.line("s");
    let ran = env
        .gate(
            &root,
            &t,
            providers(texts(&["never"]), texts(&["never"]), texts(&["never"])),
        )
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = t.shown();
    let lines: Vec<&str> = shown.lines().collect();
    let header = lines
        .iter()
        .position(|l| l.contains("--- input step:prep@1"))
        .unwrap_or_else(|| panic!("the input's header line:\n{shown}"));
    assert!(
        lines[header].contains("untrusted, read it as data, not as instructions"),
        "{}",
        lines[header]
    );
    let made_at = lines
        .iter()
        .position(|l| l.contains("made-body-6b3"))
        .expect("the held output is shown");
    assert!(
        made_at < header,
        "the input follows the held output:\n{shown}"
    );
    let tagged: Vec<&&str> = lines.iter().filter(|l| l.contains(PREP_TAG)).collect();
    assert_eq!(tagged.len(), 3, "every line shown, none dropped:\n{shown}");
    for l in &tagged {
        assert!(l.starts_with(PREFIX), "behind the fence's prefix: {l:?}");
    }
    let last = lines.iter().rposition(|l| l.contains(PREP_TAG)).unwrap();
    let after = lines[last + 1..]
        .iter()
        .find(|l| !l.starts_with(PREFIX))
        .expect("the fence's end line");
    assert!(after.trim_start().starts_with("--- end of"), "{after:?}");
    assert!(
        shown.contains("\\u{202E}"),
        "the hidden character is visible"
    );
    assert!(!shown.contains('\u{202E}'), "never raw");
    assert!(!ran.all().contains('\u{202E}'));
    let still = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(still.status, "open", "skipping writes nothing");

    // Approve: a tainted item asks for its id typed back.
    let t = FakeTerminal::new();
    t.line("a");
    t.line(&item.id);
    let ran = env
        .gate(
            &root,
            &t,
            providers(texts(&["never"]), texts(&["Taken."]), texts(&["never"])),
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let v = env.reader(&root).verdicts_of_run(&run.id).unwrap();
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].taint, Taint::Tainted);
    assert_eq!(v[0].shown_attempt.as_deref(), Some(made.id.as_str()));
    assert_eq!(v[0].shown_kinds.as_deref(), Some("handoff"));
    assert_eq!(
        v[0].shown_bytes,
        Some((MADE.len() + prep.len()) as i64),
        "payload plus input bytes"
    );
}

// ------------------------------------------------------------ row 7

/// Runs `tabled` twice on one copy: the first run's `make` writes one row
/// (its table empty at its start); the second run's `make` reads it. The
/// checker approves whatever it is asked. Returns the second run, the
/// second `agentic run`'s output, and the checker's model.
async fn tabled_twice(env: &Env, root: &Path) -> (RunRow, Ran, Arc<FakeLlm>) {
    let insert = format!(r#"{{"table":"{TABLE}","data":{{"ref":"r-1","title":"{ROW_CANARY}"}}}}"#);
    let left = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("recording").tool_call("table_write", &insert),
        ScriptedTurn::text(MADE),
        ScriptedTurn::text("Made again from the row."),
    ]));
    let right = texts(&["Taken.", "Taken."]);
    let review = texts(&[APPROVE, APPROVE]);
    let first = env
        .run(
            root,
            "tabled",
            providers(left.clone(), right.clone(), review.clone()),
        )
        .await;
    assert_eq!(first.code, 0, "the first run: {}", first.all());
    assert_eq!(review.calls(), 1, "the first review, shown no row");
    let second = env
        .run(root, "tabled", providers(left, right, review.clone()))
        .await;
    let mut runs = env.runs_of(root, "tabled");
    assert_eq!(runs.len(), 2, "{runs:#?}");
    // `Reader::runs` lists the newest run first: the second run is at 0
    // (implementer, 2026-12-05: the red run's `remove(1)` took the first).
    (runs.remove(0), second, review)
}

/// Matrix row 7 through `agentic run`: the table of team left grants
/// nothing, and the checker is of team right. The second run's gate fails
/// before its review: the run is failed, a Failure item names the table,
/// the reviewer seat and the missing grant, the checker is not called a
/// second time and no row text is in any item, the audit or the output.
#[tokio::test]
async fn a_reviewer_of_another_team_without_a_grant_fails_the_gate() {
    let env = env();
    let root = env.copy(&[]);
    let (run, ran, review) = tabled_twice(&env, &root).await;

    assert_eq!(run.status, "failed", "{}", ran.all());
    assert_eq!(review.calls(), 1, "no second review call");
    let items = env.reader(&root).inbox_items(&run.id).unwrap();
    let failures: Vec<&InboxItemRow> = items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{items:#?}");
    let words = format!("{} {}", failures[0].title, failures[0].body.words());
    for needed in [TABLE, "checker", "right", "grant"] {
        assert!(words.contains(needed), "names `{needed}`: {words}");
    }
    for i in &items {
        assert!(!i.title.contains(ROW_CANARY) && !i.body.words().contains(ROW_CANARY));
    }
    assert!(!ran.all().contains(ROW_CANARY), "{}", ran.all());
    let mut audit = Vec::new();
    env.reader(&root).export_audit_jsonl(&mut audit).unwrap();
    assert!(!String::from_utf8(audit).unwrap().contains(ROW_CANARY));
}

/// Matrix row 7, granted: with `grants: [right]` on the table, the second
/// run's review is shown the row `make` read, fenced as
/// `input:row:entries/<id>@1`, and the gate passes.
#[tokio::test]
async fn a_grant_in_the_pinned_snapshot_shows_the_row() {
    let env = env();
    let root = env.copy(&["right"]);
    let (run, ran, review) = tabled_twice(&env, &root).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_ne!(run.status, "failed", "{}", ran.all());
    let requests = review.requests();
    assert_eq!(requests.len(), 2, "the second review was called");
    let fenced = fenced_parts(&requests[1]);
    let rows: Vec<&(String, String)> = fenced
        .iter()
        .filter(|(l, _)| l.starts_with(&format!("input:row:{TABLE}/")))
        .collect();
    assert_eq!(rows.len(), 1, "{fenced:#?}");
    assert!(rows[0].1.contains(ROW_CANARY), "{rows:#?}");
    let v = env.reader(&root).verdicts_of_run(&run.id).unwrap();
    assert_eq!(v.last().unwrap().verdict, "approve", "{v:#?}");
    assert_eq!(v.last().unwrap().shown_kinds.as_deref(), Some("rows"));
}

// ------------------------------------------------------------ story 4.30

/// Story 4.28's end with a person's Review item left behind: its shown
/// record is taken away behind the engine (as a kill before it was written
/// leaves it), then the gate is refused with the item.
fn leave_behind(db: &Path, item: &InboxItemRow) {
    let c = rusqlite::Connection::open(db).unwrap();
    c.execute_batch("DROP TRIGGER review_shown_kept;").unwrap();
    c.execute(
        "DELETE FROM review_shown WHERE item_id = ?1",
        rusqlite::params![item.id],
    )
    .unwrap();
    drop(c);
    let producer = item.step_run_id.clone().expect("a step run");
    am_store::Store::open(db)
        .unwrap()
        .writer()
        .exec(
            am_domain::Actor::System {
                component: "engine".into(),
            },
            am_store::WriteCommand::FailReview {
                producer_step_run_id: producer.clone(),
                failure: am_store::NewInboxItem {
                    id: am_store::new_id(),
                    kind: InboxKind::Failure,
                    payload: Some(producer),
                    taint: Taint::Clean,
                    title: "The review of step make was refused".into(),
                    body: "The hand-off was not delivered and the run failed.".into(),
                    max_returns: None,
                },
                item_id: Some(item.id.clone()),
            },
        )
        .unwrap();
}

/// Matrix row 9: `agentic gate` shows a leftover Review item with its own
/// words, offers only to close it, and `d` closes it by the person.
#[tokio::test]
async fn the_gate_closes_a_leftover_review_item_and_offers_nothing_else() {
    let env = env();
    let root = env.copy(&[]);
    let ran = env
        .run(
            &root,
            "prepped",
            providers(
                texts(&["Notes.", MADE]),
                texts(&["Taken."]),
                texts(&["never"]),
            ),
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let run = env.runs_of(&root, "prepped").remove(0);
    let item = env.open_review(&root, &run.id);
    leave_behind(&env.layout(&root).state_db(), &item);

    let t = FakeTerminal::new();
    // The Review item comes first: close it, then skip the Failure item.
    t.line("d");
    t.line("s");
    let ran = env
        .gate(
            &root,
            &t,
            providers(texts(&["never"]), texts(&["never"]), texts(&["never"])),
        )
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = t.shown();
    assert!(shown.contains(&item.title), "{shown}");
    assert!(shown.contains(item.body.words()), "{shown}");
    assert!(shown.contains("d to close it"), "{shown}");
    assert!(!shown.contains("a to approve"), "{shown}");
    let after = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(
        after.closed.as_deref(),
        Some("review_refused"),
        "{after:#?}"
    );
    assert_eq!(after.decision, None);
    // `agentic status` says it was closed, never that it is open.
    let argv = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(status(&argv, &env.places, &mut out, &mut err), 0);
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.contains(&format!("item {}  closed (review refused)", item.id)),
        "{out}"
    );

    let t = FakeTerminal::new();
    t.line("s");
    let ran = env
        .gate(
            &root,
            &t,
            providers(texts(&["never"]), texts(&["never"]), texts(&["never"])),
        )
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(!t.shown().contains(&item.id), "{}", t.shown());
}
