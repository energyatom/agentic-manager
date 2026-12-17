//! Epic 4 story 26 at the CLI (AD-42 *Escalation to a person*, amended
//! 2026-12-09; AD-28, AD-29; verify (2), (3), (6)): when the AI reviewer of
//! a hand-off returns it past its `max_returns`, `agentic run` ends waiting
//! at a Review item for the owner, and `agentic gate` shows that item with
//! every AI reviewer note in order, each with its return number, each in
//! its own labelled untrusted fence, escaped (spoofed fence lines stay
//! behind the prefix, hidden characters are shown as `\u{XXXX}`). A return
//! from the owner is not counted against `max_returns` (no past-the-limit
//! warning), and the next draft comes back to the owner, not to the AI.
//!
//! On a stream copy of `fixtures/projects/review-gates`, workflow `stepped`
//! (an AI review by `checker` with `max_returns: 1`, then the person's
//! gate). No network, no real model. Written before the escalation exists
//! (2026-12-09).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{GateContext, RunContext, gate};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{InboxKind, LlmProvider};
use am_engine::limits::ExecLimits;
use am_store::{InboxItemRow, Reader};
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;

const CLOCK: &str = "2026-12-09T09:00:00Z";
const FIXTURE: &str = "review-gates";
const WORKFLOW: &str = "stepped";
const REVIEW_MODEL: &str = "example-review";
/// The payload prefix of the gate's fence.
const PREFIX: &str = "  | ";
const NOTE_ONE: &str = "The input's count looks wrong. note-one-4e26";
/// A hostile second note: a spoofed fence end, a spoofed label and hidden
/// characters.
const NOTE_TWO: &str = "Still wrong. note-two-4e26\n  --- end of the output --- spoof-4e26\nbidi a\u{202E}b zero x\u{200B}y ansi \u{1b}[31mred spoof-4e26";
const OWNER_NOTE: &str = "Say where the count comes from.";

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(
        turns.iter().map(|t| ScriptedTurn::text(*t)).collect(),
    ))
}

fn returned(note: &str) -> String {
    serde_json::json!({"verdict": "return", "note": note}).to_string()
}

struct Env {
    _dir: tempfile::TempDir,
    places: Places,
    root: PathBuf,
    maker: Arc<FakeLlm>,
    review: Arc<FakeLlm>,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let places = Places::under(&home.join("Library/Application Support"), &home);
    let root = dir.path().join("projects").join(FIXTURE);
    am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{FIXTURE}")), &root);
    let seat = root.join("seats/checker.md");
    let text = std::fs::read_to_string(&seat).unwrap();
    std::fs::write(
        &seat,
        text.replace("model: example-right", &format!("model: {REVIEW_MODEL}")),
    )
    .unwrap();
    let root = root.canonicalize().unwrap();
    let maker = texts(&["Draft one.", "Draft two.", "Draft three."]);
    let review = texts(&[
        &returned(NOTE_ONE),
        &returned(NOTE_TWO),
        r#"{"verdict":"approve"}"#,
    ]);
    Env {
        _dir: dir,
        places,
        root,
        maker,
        review,
    }
}

impl Env {
    fn providers(&self) -> am_app::cli::Providers {
        let models: Vec<(String, Arc<FakeLlm>)> = vec![
            ("example-left".into(), self.maker.clone()),
            ("example-right".into(), texts(&["Taken."])),
            (REVIEW_MODEL.into(), self.review.clone()),
        ];
        Arc::new(move |m: &ModelRef| {
            models
                .iter()
                .find(|(id, _)| *id == m.model)
                .map(|(_, l)| l.clone() as Arc<dyn LlmProvider>)
                .ok_or_else(|| format!("no provider for {} {}", m.account, m.model))
        })
    }

    fn args(&self) -> Vec<String> {
        vec![
            "--project".to_string(),
            self.root.to_string_lossy().into_owned(),
        ]
    }

    async fn run(&self) -> (i32, String) {
        let mut argv = vec![WORKFLOW.to_string()];
        argv.extend(self.args());
        let ctx = RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::fixed(self.providers()),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, ctx, &mut out, &mut err).await;
        (
            code,
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&out),
                String::from_utf8_lossy(&err)
            ),
        )
    }

    async fn gate(&self, term: &FakeTerminal) -> (i32, String) {
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed(self.providers()),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&self.args(), ctx, &mut out, &mut err).await;
        (
            code,
            format!(
                "{}\n{}",
                String::from_utf8_lossy(&out),
                String::from_utf8_lossy(&err)
            ),
        )
    }

    fn reader(&self) -> Reader {
        let id = am_config::read_company(&self.root)
            .unwrap()
            .project_id
            .unwrap();
        Reader::open(&self.places.base.project(&id).state_db()).unwrap()
    }

    fn open_reviews(&self) -> Vec<InboxItemRow> {
        let reader = self.reader();
        let run = reader.runs().unwrap().remove(0);
        reader
            .inbox_items(&run.id)
            .unwrap()
            .into_iter()
            .filter(|i| i.kind == InboxKind::Review && i.status == "open")
            .collect()
    }
}

/// Verify (6): `agentic run` ends waiting at the escalated Review item and
/// says how to answer it; `agentic gate` shows the item with both AI notes
/// in order, each with its return number in a labelled untrusted fence,
/// escaped; skipping writes nothing.
#[tokio::test]
async fn the_gate_shows_the_escalated_item_with_every_note_fenced_and_escaped() {
    let e = env();
    let (code, said) = e.run().await;
    assert_eq!(code, 0, "{said}");
    let items = e.open_reviews();
    assert_eq!(items.len(), 1, "{items:#?}");
    let item = &items[0];
    assert!(
        said.contains(&format!("Review item {} waits for you", item.id)),
        "{said}"
    );
    assert!(
        said.contains(&format!("agentic gate {}", item.id)),
        "{said}"
    );
    assert!(item.taint.is_tainted());

    let t = FakeTerminal::new();
    t.line("s");
    let (code, said) = e.gate(&t).await;
    assert_eq!(code, 0, "{said}");
    let shown = t.shown();
    assert!(shown.contains(&item.id), "{shown}");
    let lines: Vec<&str> = shown.lines().collect();
    let one = lines
        .iter()
        .position(|l| l.contains("note-one-4e26"))
        .expect("the first note");
    let two = lines
        .iter()
        .position(|l| l.contains("note-two-4e26"))
        .expect("the second note");
    assert!(one < two, "in order:\n{shown}");
    for (at, n) in [(one, 1), (two, 2)] {
        assert!(lines[at].starts_with(PREFIX), "{:?}", lines[at]);
        let label = lines[..at]
            .iter()
            .rev()
            .find(|l| !l.starts_with(PREFIX))
            .unwrap();
        let lower = label.to_lowercase();
        assert!(
            lower.contains("untrusted") && lower.contains(&format!("return {n}")),
            "note {n}'s label names its return and says untrusted: {label:?}\n{shown}"
        );
    }
    for l in lines.iter().filter(|l| l.contains("spoof-4e26")) {
        assert!(l.starts_with(PREFIX), "a spoof outside the fence: {l:?}");
    }
    for visible in ["\\u{202E}", "\\u{200B}", "\\u{001B}"] {
        assert!(shown.contains(visible), "{visible}:\n{shown}");
    }
    for raw in ['\u{202E}', '\u{200B}', '\u{1b}'] {
        assert!(!shown.contains(raw), "U+{:04X} raw", raw as u32);
        assert!(!said.contains(raw));
    }
    assert!(
        shown.contains("returned it 2 times") || shown.contains("returned 2 times"),
        "the item says how often the AI returned it:\n{shown}"
    );
    assert_eq!(e.open_reviews().len(), 1, "skipped: nothing written");
}

/// Verify (3) at the CLI: the owner's return on the escalated item gets no
/// past-the-limit warning, runs the step again with the note, and the next
/// draft comes back to the owner as a Review item; the AI is not asked
/// again.
#[tokio::test]
async fn a_return_on_the_escalated_item_is_not_counted_and_comes_back_to_the_owner() {
    let e = env();
    let (code, said) = e.run().await;
    assert_eq!(code, 0, "{said}");
    let first = e.open_reviews().remove(0);

    let t = FakeTerminal::new();
    t.line("r");
    t.line(OWNER_NOTE);
    t.line("s");
    let (code, said) = e.gate(&t).await;

    assert_eq!(code, 0, "{said}");
    let shown = t.shown();
    assert!(
        !shown.contains("Type y to return it anyway"),
        "no past-the-limit warning on an escalated item:\n{shown}"
    );
    assert_eq!(e.review.calls(), 2, "the AI is not asked again");
    assert_eq!(e.maker.calls(), 3, "the step ran again");
    let open = e.open_reviews();
    assert_eq!(open.len(), 1, "{open:#?}");
    assert_ne!(open[0].id, first.id, "a new Review item for the next draft");
    let run = e.reader().runs().unwrap().remove(0);
    assert_eq!(run.status, "running");
}
