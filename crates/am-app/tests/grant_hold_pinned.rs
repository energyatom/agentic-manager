//! Story 4.18a, review round 1 of PR 213, finding 2 (MEDIUM; AD-15, AD-16):
//! the run that goes on after a person's decision or a restart is a start
//! too. `serving::current_snapshot` (read by `gate::pinned_plan`, so by
//! `agentic resume`, `agentic gate`'s check 5 and Retry, and by the
//! server's Inbox pin check before an approve or a return) must refuse
//! while the files widen beyond the approved grant set, as every start
//! does (`grant_hold::check`), in the hold's words.
//!
//! Scenario (no tampering, every step a person's): `hand-offs` with a host
//! and a capability on seat `second` (the `publish` step's seat), its first
//! load confirmed; `agentic run gated` waits at the gate. The owner then
//! narrows the seat by hand and confirms that (the approved set's version
//! 2, standing for the person's Reload), and the seat is put back by hand:
//! the files are again exactly what the run pinned, so the pin check
//! passes, but they grant the host and the capability that the person's
//! latest approval took away. Expected: held.
//!
//! - `agentic resume` of the run (its approve recorded through the store,
//!   as the API's resolve records it) is refused in the hold's words; the
//!   run does not go on (no model call, `publish` never runs).
//! - `agentic gate` approve of its Review: refused in the hold's words;
//!   nothing written (the item stays open), no model call.
//! - The server's pin check (`am_app::serving::pin_check(..)
//!   .current_snapshot()`, what the Inbox's approve and return run first):
//!   `Err` in the hold's words.
//!
//! On stream copies of `fixtures/projects/hand-offs`; FakeLlm only. Written
//! before the fix.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{GateContext, RunContext, gate};
use am_app::runtime::{OpenRequest, Opened, Places, Prompt, open_project};
use am_config::ModelRef;
use am_domain::{Decision, HumanActor, InboxKind, LlmProvider, REVIEWER_HAT};
use am_store::{GrantApproval, GrantReason, Reader};
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};

const CLOCK: &str = "2026-12-17T09:00:00Z";
/// The words every hold refusal carries (`am_app::grant_hold::HOLD_FIX`).
const HOLD: &str = "Review it in the app (Reload)";
/// Story 4.55 (DR-431): the dialog's button for the three changes [`WIDENED`]
/// makes (the host, the capability and the tool it gives).
const BUTTON: &str = "before anything runs: click 'Yes, apply all 3'";
/// The publish step's seat, widened by hand: a host and a capability.
const SEAT: &str = "seats/second.md";
const PLAIN: &str = "---\n";
const WIDENED: &str = "---\nallowed_hosts:\n  - example.org\ncapabilities:\n  web_search:\n    on: true\n    provider: builtin\n";
const HOST_SENTENCE: &str = "Lets seat second reach example.org.";

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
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

#[derive(Debug)]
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

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(
        turns.iter().map(|t| ScriptedTurn::text(*t)).collect(),
    ))
}

fn local(llm: Arc<FakeLlm>) -> am_app::cli::Providers {
    Arc::new(move |model: &ModelRef| {
        if model.account == "local-lmstudio" {
            Ok(llm.clone() as Arc<dyn LlmProvider>)
        } else {
            Err(format!("no provider for Account {}", model.account))
        }
    })
}

fn project_args(root: &Path) -> Vec<String> {
    vec!["--project".to_string(), root.to_string_lossy().into_owned()]
}

fn hand_edit(root: &Path, rel: &str, from: &str, to: &str) {
    let path = root.join(rel);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{rel} has no `{from}`:\n{text}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

impl Env {
    fn copy_of(&self, fixture: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(fixture);
        am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{fixture}")), &root);
        root.canonicalize().unwrap()
    }

    fn context(&self, llm: &Arc<FakeLlm>) -> RunContext {
        RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::fixed(local(llm.clone())),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        }
    }

    fn open(&self, root: &Path) -> Opened {
        let req = OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        };
        open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &req,
            &mut NoPrompt,
        )
        .unwrap()
    }

    fn reader(&self, root: &Path) -> Reader {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        Reader::open(&self.places.base.project(&id).state_db()).unwrap()
    }

    async fn run(&self, root: &Path, workflow: &str, llm: &Arc<FakeLlm>) -> Ran {
        let mut argv = vec![workflow.to_string()];
        argv.extend(project_args(root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = first_load::run(&argv, self.context(llm), &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    async fn resume(&self, root: &Path, llm: &Arc<FakeLlm>) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code =
            am_app::cli::resume(&project_args(root), self.context(llm), &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    async fn gate(&self, root: &Path, item: &str, term: &FakeTerminal, llm: &Arc<FakeLlm>) -> Ran {
        let mut argv = vec![item.to_string()];
        argv.extend(project_args(root));
        let ctx = GateContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            providers: am_app::cli::fixed(local(llm.clone())),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: am_engine::limits::ExecLimits::new(),
            raw_stream: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = gate(&argv, ctx, &mut out, &mut err).await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    /// The owner approves the files on disk now (the store's one typed
    /// command), standing for the person's Reload.
    fn owner_approves(&self, root: &Path) {
        let opened = self.open(root);
        opened
            .store
            .writer()
            .approve_grant_set(
                HumanActor::new("owner", "Owner").into(),
                GrantApproval {
                    reason: GrantReason::Reload,
                    files: am_config::grant_files(root),
                    outside_edits: Vec::new(),
                    widened: Vec::new(),
                },
            )
            .expect("the owner approves the files");
        drop(opened);
    }
}

/// `hand-offs` with seat `second` widened, its first load confirmed,
/// `gated` waiting at its gate; then the owner's narrowing approval and the
/// widening put back by hand. The root, the run and its open Review item.
async fn waiting_over_a_narrowed_approval(env: &Env) -> (PathBuf, String, String) {
    let root = env.copy_of("hand-offs");
    hand_edit(&root, SEAT, PLAIN, WIDENED);
    let ran = env
        .run(&root, "gated", &texts(&["the version to review"]))
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let line = ran
        .out
        .lines()
        .find(|l| l.starts_with("run "))
        .unwrap_or_else(|| panic!("no run line: {}", ran.all()));
    let words: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(words.get(2), Some(&"waiting_human"), "{line}");
    let run = words[1].to_string();
    let item = env
        .reader(&root)
        .inbox_items(&run)
        .unwrap()
        .into_iter()
        .find(|i| i.kind == InboxKind::Review && i.status == "open")
        .expect("its Review item")
        .id;
    let pinned = env.reader(&root).run(&run).unwrap().unwrap().config_hash;

    // The owner narrows the seat by hand and confirms it (version 2) ...
    hand_edit(&root, SEAT, WIDENED, PLAIN);
    env.owner_approves(&root);
    // ... and the seat is put back by hand: the run's pinned files again.
    hand_edit(&root, SEAT, PLAIN, WIDENED);
    let now = am_config::load(&root)
        .unwrap()
        .snapshot
        .unwrap()
        .hash()
        .to_string();
    assert_eq!(
        pinned.as_deref(),
        Some(now.as_str()),
        "the files are the pin"
    );
    // A new start on these files is held (the scenario is a real hold).
    let opened = env.open(&root);
    let snapshot = am_config::load(&root).unwrap().snapshot.unwrap();
    let held = am_app::grant_hold::check(&opened.store, &root, &snapshot, "");
    drop(opened);
    let words = held.expect_err("a new start is held");
    assert!(words.contains(HOST_SENTENCE), "{words}");
    (root, run, item)
}

fn assert_held(ran: &Ran) {
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(ran.all().contains(HOLD), "the hold's words: {}", ran.all());
    assert!(ran.all().contains(HOST_SENTENCE), "{}", ran.all());
    assert!(ran.all().contains(BUTTON), "{}", ran.all());
}

/// (a) `agentic resume` of the run whose approve was recorded (as the API's
/// resolve records it) does not go on while held.
#[tokio::test]
async fn agentic_resume_is_held_by_a_widening_the_latest_approval_took_away() {
    let env = env();
    let (root, run, item) = waiting_over_a_narrowed_approval(&env).await;
    let (store, _) = am_store::open_runtime(
        &env.places
            .base
            .project(&am_config::read_company(&root).unwrap().project_id.unwrap()),
        "Test Mac".into(),
    )
    .unwrap();
    store
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            &item,
            Decision::Approve,
            None,
        )
        .unwrap();
    drop(store);

    let llm = texts(&["prepared"]);
    let ran = env.resume(&root, &llm).await;

    assert_held(&ran);
    assert_eq!(llm.calls(), 0, "no model call");
    let steps = env.reader(&root).steps(&run).unwrap();
    assert!(
        steps
            .iter()
            .all(|s| s.step_key != "publish" || s.status == "queued"),
        "publish never ran: {steps:#?}"
    );
    assert_ne!(
        env.reader(&root).run(&run).unwrap().unwrap().status,
        "succeeded"
    );
}

/// (b) `agentic gate` approve of the Review: refused in the hold's words
/// before anything is written.
#[tokio::test]
async fn agentic_gate_approve_is_held_and_writes_nothing() {
    let env = env();
    let (root, run, item) = waiting_over_a_narrowed_approval(&env).await;
    let term = FakeTerminal::new();
    term.line("a");
    let llm = texts(&["prepared"]);

    let ran = env.gate(&root, &item, &term, &llm).await;

    assert_held(&ran);
    assert_eq!(llm.calls(), 0, "no model call");
    let row = env.reader(&root).inbox_item(&item).unwrap().unwrap();
    assert_eq!(row.status, "open", "the item stays open: {row:?}");
    assert_eq!(row.decision, None);
    assert_ne!(
        env.reader(&root).run(&run).unwrap().unwrap().status,
        "succeeded"
    );
}

/// (b) The server's Inbox approve and return run the pin check first: it
/// refuses in the hold's words.
#[tokio::test]
async fn the_servers_pin_check_is_held() {
    let env = env();
    let (root, _run, _item) = waiting_over_a_narrowed_approval(&env).await;
    let opened = env.open(&root);
    let pin = am_app::serving::pin_check(&env.places, &root, &opened.store);
    let checked = pin.current_snapshot();
    drop(pin);
    drop(opened);
    let words = checked.expect_err("the pin check passes a held project");
    assert!(words.contains(HOLD), "{words}");
    assert!(words.contains(HOST_SENTENCE), "{words}");
    assert!(words.contains(BUTTON), "{words}");
}
