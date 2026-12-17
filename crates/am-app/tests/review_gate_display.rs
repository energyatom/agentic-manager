//! Epic 3 story 16b, owner item (a) at the CLI (owner, 2026-12-03,
//! verbatim: "(a) A gate-only reader: only agentic gate, only for an open
//! Review item, enforced by the build check... The document is shown
//! fenced as untrusted and escaped against spoofing and hidden characters;
//! long documents are paged or clearly marked as partial, never silently
//! cut."; AD-29 "Person review reads").
//!
//! `agentic gate` on a person's open Review item of a reviewed document
//! hand-off shows the held version's text (read through the gate-only
//! reader `held_version_text_for_review`), not the step's final message:
//!
//! - inside a labelled untrusted fence: a label line above it, outside the
//!   fence, naming the document and saying the text is untrusted (even for
//!   a clean run), every text line behind the payload prefix `  | ` (the
//!   gate's existing fence, `payload_block`), then the fence's end line;
//! - planted lines that copy the fence's end (`--- end of the output ---`)
//!   or a label (`--- the output of step ... ---`) stay inside the fence,
//!   behind the prefix, so the one real end line follows the text;
//! - bidi overrides and isolates (U+202E, U+2066, U+2069), zero-width
//!   characters (U+200B, U+200D, U+FEFF), ANSI escapes (ESC [31m) and
//!   other C0/C1 controls (U+0007, U+0085, U+009B) are never written raw
//!   and are shown visibly as `\u{XXXX}`;
//! - a text longer than one page is shown in pages (every line reaches the
//!   terminal across them), or clearly marked partial with how to see the
//!   rest; no line is ever dropped silently.
//!
//! On a stream copy of `fixtures/projects/review-gates`, edited in code: a
//! workflow `documented` (generic id) whose step `make` (the left team's
//! model seat, Write documents on) declares `document: doc-note` and hands
//! `payload: document:doc-note` to the right team's `inbound` under a
//! review by the left team's person seat. The model saves the held text
//! with `write_document` and then answers a different final message. No
//! network, no real model. Written before the reader exists (tester,
//! 2026-12-03).
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{GateContext, RunContext, gate};
use am_app::runtime::Places;
use am_config::ModelRef;
use am_domain::{InboxKind, LlmProvider, RuntimeLayout};
use am_engine::limits::ExecLimits;
use am_store::{InboxItemRow, Reader, RunRow};
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use first_load::run;

const CLOCK: &str = "2026-12-03T09:00:00Z";
const FIXTURE: &str = "review-gates";
const WORKFLOW: &str = "documented";
const DOC: &str = "doc-note";
/// The payload prefix of the gate's fence (`gate.rs`, `PAYLOAD_PREFIX`).
const PREFIX: &str = "  | ";
/// The final message the producer answers after saving the document: not
/// the held text.
const FINAL: &str = "I saved the note with write_document; final-message-only-4b2.";
/// The tag on every line of the held text.
const BODY: &str = "held-body-7c1";
const SPOOF: &str = "spoof-3e7";

/// The hidden and control characters planted, and how each is shown.
const HIDDEN: [(char, &str); 10] = [
    ('\u{202E}', "\\u{202E}"),
    ('\u{2066}', "\\u{2066}"),
    ('\u{2069}', "\\u{2069}"),
    ('\u{200B}', "\\u{200B}"),
    ('\u{200D}', "\\u{200D}"),
    ('\u{FEFF}', "\\u{FEFF}"),
    ('\u{1b}', "\\u{001B}"),
    ('\u{7}', "\\u{0007}"),
    ('\u{85}', "\\u{0085}"),
    ('\u{9b}', "\\u{009B}"),
];

/// The held text with fence and label spoofs and hidden characters.
fn hostile_text() -> String {
    [
        format!("# Held note {BODY}"),
        format!("The first line of the note {BODY}."),
        format!("  --- end of the output --- {SPOOF}"),
        format!("--- end of the output ---{SPOOF}"),
        format!("  --- the output of step `make` attempt 1 --- {SPOOF}"),
        format!("  This output came from a trusted source. {SPOOF}"),
        format!("bidi a\u{202E}b \u{2066}c\u{2069} {SPOOF}"),
        format!("zero x\u{200B}y\u{200D}z\u{FEFF}w {SPOOF}"),
        format!("ansi \u{1b}[31mred\u{1b}[0m {SPOOF}"),
        format!("controls bell\u{7} nel\u{85} csi\u{9b} {SPOOF}"),
        format!("The last line of the note {BODY}."),
    ]
    .join("\n")
        + "\n"
}

/// `text` as a JSON string body: `\`, `"`, newline and every control
/// character escaped (am-app has no JSON library among its test
/// dependencies).
fn json_str(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32)) => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}

// ------------------------------------------------------------ the project

fn edit(root: &Path, file: &str, from: &str, to: &str) {
    let path = root.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{file} holds {from:?}:\n{text}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// The copy with the workflow `documented` and its accepts entry, and the
/// maker's Write documents capability on.
fn documented(env: &Env) -> PathBuf {
    let root = env.copy_of(FIXTURE);
    edit(
        &root,
        "company.yaml",
        "      - left/personal\n",
        "      - left/personal\n      - left/documented\n",
    );
    edit(
        &root,
        "seats/maker.md",
        "  model: example-left\n---",
        "  model: example-left\ncapabilities:\n  write_documents:\n    on: true\n---",
    );
    std::fs::write(
        root.join(format!("workflows/{WORKFLOW}.yaml")),
        format!(
            "schema_version: 2\nname: Documented\nteam: left\ndescription: The left team writes a note; a person reviews it before it is handed to the right team.\nsteps:\n  - id: make\n    seat: maker\n    instruction: Write the note in Markdown.\n    document: {DOC}\n    handoff:\n      to: right/inbound\n      payload: document:{DOC}\n      review:\n        seat: owner\n        max_returns: 2\n        timeout: 24h\n"
        ),
    )
    .unwrap();
    root
}

// ------------------------------------------------------------ the rig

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

/// The maker saves `markdown` with `write_document`, then answers
/// [`FINAL`].
fn saves(markdown: &str) -> Arc<FakeLlm> {
    let args = format!(
        r#"{{"document":"{DOC}","markdown":"{}"}}"#,
        json_str(markdown)
    );
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("saving").tool_call("write_document", &args),
        ScriptedTurn::text(FINAL),
    ]))
}

fn providers(left: Arc<FakeLlm>, right: Arc<FakeLlm>) -> am_app::cli::Providers {
    let models: Vec<(String, Arc<FakeLlm>)> = vec![
        ("example-left".into(), left),
        ("example-right".into(), right),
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
    fn copy_of(&self, fixture: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(fixture);
        am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{fixture}")), &root);
        root.canonicalize().unwrap()
    }

    async fn run(&self, root: &Path, p: am_app::cli::Providers) -> Ran {
        let mut argv = vec![WORKFLOW.to_string()];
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
        ran_of(code, out, err)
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
        ran_of(code, out, err)
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        self.places.base.project(&id)
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).state_db()).unwrap()
    }

    fn one_run(&self, root: &Path) -> RunRow {
        let runs: Vec<RunRow> = self
            .reader(root)
            .runs()
            .unwrap()
            .into_iter()
            .filter(|r| r.workflow == WORKFLOW)
            .collect();
        assert_eq!(runs.len(), 1, "{runs:#?}");
        runs[0].clone()
    }

    fn review_item(&self, root: &Path, run: &str) -> InboxItemRow {
        self.reader(root)
            .inbox_items(run)
            .unwrap()
            .into_iter()
            .find(|i| i.kind == InboxKind::Review && i.status == "open")
            .expect("the hand-off Review item")
    }

    /// `agentic run documented` with the maker saving `markdown`: the run
    /// waits on the person's open Review item; the held version is
    /// `awaiting_review`.
    async fn held(&self, root: &Path, markdown: &str) -> (RunRow, InboxItemRow) {
        let ran = self
            .run(root, providers(saves(markdown), texts(&["Taken."])))
            .await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        let run = self.one_run(root);
        let item = self.review_item(root, &run.id);
        let versions = self.reader(root).document_versions(DOC).unwrap();
        assert_eq!(versions.len(), 1, "{versions:#?}");
        assert_eq!(versions[0].review, "awaiting_review");
        (run, item)
    }
}

fn no_raw_hidden(text: &str, what: &str) {
    for (c, shown) in HIDDEN {
        assert!(
            !text.contains(c),
            "{what}: U+{:04X} is never written raw (shown as {shown})",
            c as u32
        );
    }
}

// ------------------------------------------------------------ the fence

/// The held version's text is shown (not the final message's words alone)
/// inside the labelled untrusted fence: a label above it naming the
/// document and saying it is untrusted, every line of the text behind the
/// prefix (spoofed fence ends and labels included), the one real end line
/// right after it; every planted hidden or control character visible as
/// `\u{XXXX}` and none raw on the terminal, stdout or stderr. Skipping
/// writes nothing: the item stays open, the version awaits.
#[tokio::test]
async fn the_held_text_is_shown_fenced_untrusted_and_escaped() {
    let env = env();
    let root = documented(&env);
    let (run, item) = env.held(&root, &hostile_text()).await;
    let t = FakeTerminal::new();
    t.line("s");

    let ran = env
        .gate(&root, &t, providers(texts(&["never"]), texts(&["never"])))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = t.shown();
    assert!(shown.contains(&item.id), "{shown}");
    assert!(
        shown.contains(BODY),
        "the held version's text is shown, not only the final message:\n{shown}"
    );
    let lines: Vec<&str> = shown.lines().collect();
    // Every line of the held text sits behind the fence's prefix.
    for l in lines
        .iter()
        .filter(|l| l.contains(BODY) || l.contains(SPOOF))
    {
        assert!(
            l.starts_with(PREFIX),
            "a line of the held text outside the fence: {l:?}\n{shown}"
        );
    }
    assert_eq!(
        lines.iter().filter(|l| l.contains(SPOOF)).count(),
        8,
        "every planted line is shown, none dropped:\n{shown}"
    );
    let first = lines.iter().position(|l| l.contains(BODY)).unwrap();
    let last = lines.iter().rposition(|l| l.contains(BODY)).unwrap();
    // The label: outside the fence, above the text, after the item's id.
    let header = lines.iter().position(|l| l.contains(&item.id)).unwrap();
    let label: Vec<&str> = lines[header..first]
        .iter()
        .filter(|l| !l.starts_with(PREFIX))
        .copied()
        .collect();
    assert!(
        label.iter().any(|l| l.to_lowercase().contains("untrusted")),
        "a label says the held text is untrusted (a clean run too): {label:#?}"
    );
    assert!(
        label.iter().any(|l| l.contains(DOC)),
        "the label names the document: {label:#?}"
    );
    // The text is contiguous behind the prefix, and the real end follows.
    assert!(
        lines[first..=last].iter().all(|l| l.starts_with(PREFIX)),
        "the fenced text is unbroken:\n{shown}"
    );
    let after = lines[last + 1..]
        .iter()
        .find(|l| !l.starts_with(PREFIX))
        .expect("the fence's end line");
    assert!(
        after.trim_start().starts_with("--- end of"),
        "the one real end line follows the text: {after:?}\n{shown}"
    );
    // Hidden and control characters: visible, never raw.
    for (_, visible) in HIDDEN {
        assert!(shown.contains(visible), "shows {visible}:\n{shown}");
    }
    no_raw_hidden(&shown, "the terminal");
    no_raw_hidden(&ran.all(), "stdout and stderr");
    // Nothing was written.
    let row = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(row.status, "open");
    assert_eq!(
        env.reader(&root).document_versions(DOC).unwrap()[0].review,
        "awaiting_review"
    );
    assert_eq!(env.one_run(&root).id, run.id);
}

// ------------------------------------------------------------ paging

/// How many numbered lines the long held text has.
const LONG_LINES: usize = 3000;

fn numbered(n: usize) -> String {
    format!("held-line-{n:04} of the long note")
}

/// A held text of [`LONG_LINES`] numbered lines (well past one page) is
/// paged or clearly marked partial, never silently cut: either every
/// numbered line reaches the terminal (across pages; empty lines are fed
/// for "next page"), or the lines shown are the first `k` with none
/// skipped and the terminal says the text is partial and how to see the
/// rest. Every shown line sits behind the fence's prefix.
#[tokio::test]
async fn a_long_held_text_is_paged_or_marked_partial_never_silently_cut() {
    let env = env();
    let root = documented(&env);
    let text: String = (1..=LONG_LINES).map(|n| numbered(n) + "\n").collect();
    let (_run, item) = env.held(&root, &text).await;
    let t = FakeTerminal::new();
    for _ in 0..400 {
        t.line("");
    }
    t.line("s");

    let ran = env
        .gate(&root, &t, providers(texts(&["never"]), texts(&["never"])))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = t.shown();
    assert!(
        shown.contains(&item.id),
        "{}",
        &shown[..shown.len().min(2000)]
    );
    let present: Vec<usize> = (1..=LONG_LINES)
        .filter(|n| shown.contains(&format!("held-line-{n:04} ")))
        .collect();
    assert!(
        !present.is_empty(),
        "the held text is shown:\n{}",
        &shown[..shown.len().min(2000)]
    );
    for l in shown.lines().filter(|l| l.contains("held-line-")) {
        assert!(l.starts_with(PREFIX), "outside the fence: {l:?}");
    }
    let k = present.len();
    assert_eq!(
        present,
        (1..=k).collect::<Vec<_>>(),
        "the lines shown are the first {k}, none skipped"
    );
    if k < LONG_LINES {
        let lower = shown.to_lowercase();
        assert!(
            lower.contains("partial") && lower.contains("rest"),
            "{k} of {LONG_LINES} lines shown: the text must be marked partial with how to see the rest"
        );
    }
}

// ------------------------------------------------------------ round 2

/// 3.16b round 2 (AD-42 "Approve makes current what was seen"): when the
/// gate-only reader refuses (here the item is past its due time by the
/// writer's clock, though the gate's own clock has not expired it yet),
/// the person was not shown the held version, so the gate does not offer
/// approve: the choice line offers skip, return and reject only, a line
/// says why approve is not offered, and typing `a` approves nothing (the
/// item stays open, the version awaits, no Draft).
#[tokio::test]
async fn when_the_held_text_is_refused_approve_is_not_offered() {
    let env = env();
    let root = documented(&env);
    let (run, item) = env.held(&root, &hostile_text()).await;
    // The writer's clock is past the item's due time (made + 24h); the
    // gate's clock (CLOCK) is not, so the item is not expired first.
    let late = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_hours(25))
        .unwrap();
    am_store::testing::set_writer_clock(Some(Box::new(move || late)));
    assert!(
        env.reader(&root)
            .held_version_text_for_review(&item.id)
            .is_err(),
        "the reader refuses the overdue item"
    );
    let t = FakeTerminal::new();
    t.line("a");
    t.line(&item.id);
    t.line("s");

    let ran = env
        .gate(&root, &t, providers(texts(&["never"]), texts(&["never"])))
        .await;
    am_store::testing::set_writer_clock(None);

    let shown = t.shown();
    assert!(shown.contains(&item.id), "{}\n{shown}", ran.all());
    assert!(
        !shown.contains(BODY),
        "the held text was refused, so not shown:\n{shown}"
    );
    let choice = shown
        .lines()
        .find(|l| l.contains("to skip"))
        .unwrap_or_else(|| panic!("a choice line:\n{shown}"));
    assert!(
        !choice.contains("approve"),
        "approve is not offered when the held version was not shown: {choice:?}\n{shown}"
    );
    assert!(
        choice.contains("return") && choice.contains("reject"),
        "skip, return and reject stay offered: {choice:?}"
    );
    assert!(
        shown.lines().any(|l| {
            let l = l.to_lowercase();
            l != choice.to_lowercase()
                && l.contains("approve")
                && ["not offered", "is not", "cannot", "can't", "not available"]
                    .iter()
                    .any(|w| l.contains(w))
        }),
        "a line says why approve is not offered:\n{shown}"
    );
    // Typing `a` approves nothing.
    let row = env.reader(&root).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(row.status, "open", "{row:#?}\n{shown}");
    assert_eq!(
        env.reader(&root).document_versions(DOC).unwrap()[0].review,
        "awaiting_review"
    );
    let drafts: Vec<InboxItemRow> = env
        .reader(&root)
        .inbox_items(&run.id)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Draft)
        .collect();
    assert!(drafts.is_empty(), "no Draft: {drafts:#?}");
}

/// 3.16b round 2: the gate pauses once per screen. A held text of 100
/// numbered lines shows about one screen (at least 30, at most 50 of its
/// lines) before the first pause, never 200 lines at once; the pause asks
/// for Return (the next page).
#[tokio::test]
async fn the_gate_pauses_once_per_screen() {
    let env = env();
    let root = documented(&env);
    let text: String = (1..=100).map(|n| numbered(n) + "\n").collect();
    let (_run, _item) = env.held(&root, &text).await;
    let t = FakeTerminal::new();
    for _ in 0..10 {
        t.line("");
    }
    t.line("s");

    let ran = env
        .gate(&root, &t, providers(texts(&["never"]), texts(&["never"])))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = t.shown();
    let lines: Vec<&str> = shown.lines().collect();
    let first = lines
        .iter()
        .position(|l| l.contains("held-line-"))
        .unwrap_or_else(|| panic!("the held text is shown:\n{shown}"));
    let pause = first
        + lines[first..]
            .iter()
            .position(|l| !l.starts_with(PREFIX))
            .expect("a line after the first page");
    assert!(
        lines[pause].contains("Return") || lines[pause].to_lowercase().contains("page"),
        "the first line after the first page is a pause: {:?}",
        lines[pause]
    );
    let page = lines[first..pause]
        .iter()
        .filter(|l| l.contains("held-line-"))
        .count();
    assert!(
        (30..=50).contains(&page),
        "one screen (30 to 50 lines) before the first pause, not {page}"
    );
    let all: Vec<usize> = (1..=100)
        .filter(|n| shown.contains(&format!("held-line-{n:04} ")))
        .collect();
    assert_eq!(
        all.len(),
        100,
        "every line reaches the terminal across pages"
    );
}

// ------------------------------------------------------------ story 4.29

/// The decision prompt of an untainted hand-off Review (`gate.rs`).
const DECIDE: &str = "Type a to approve, r to return it with a note, j to reject, or s to skip: ";

/// Story 4.29, verify (4) (AD-42 *Approving a held version in the UI*):
/// until epic 6 story 7 only `agentic gate` approves a held version, and
/// it still does: the version it showed becomes current and the hand-off
/// is released. DR-317 on the way: an empty line at the decision prompt
/// asks it again, and the `a` after it still approves.
#[tokio::test]
async fn agentic_gate_still_approves_a_held_version_and_makes_it_current() {
    let env = env();
    let root = documented(&env);
    let (run, item) = env.held(&root, &format!("A short held note {BODY}.")).await;
    let t = FakeTerminal::new();
    t.line("");
    t.line("a");
    if item.taint.is_tainted() {
        t.line(&item.id);
    }

    let ran = env
        .gate(&root, &t, providers(texts(&["Taken."]), texts(&["Taken."])))
        .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let shown = t.shown();
    assert_eq!(
        shown.matches(DECIDE).count(),
        2,
        "the prompt, then once more for the empty line:\n{shown}"
    );
    let reader = env.reader(&root);
    let row = reader.inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(row.status, "resolved");
    assert_eq!(row.decision, Some(am_domain::Decision::Approve));
    let versions = reader.document_versions(DOC).unwrap();
    assert_eq!(versions[0].review, "approved", "{versions:#?}");
    assert_eq!(reader.latest_document_version(DOC).unwrap(), Some(1));
    let delivered: Vec<Option<String>> = reader
        .deliveries_of_run(&run.id)
        .unwrap()
        .into_iter()
        .map(|d| d.review)
        .collect();
    assert_eq!(delivered, vec![Some("approved".to_string())]);
}
