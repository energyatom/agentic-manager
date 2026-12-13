//! Epic 4 story 3 (AD-8, AD-13, AD-15, AD-18; plan matrix row "Schedules
//! CLI", DR-318): `agentic schedules pause <id>` and `agentic schedules
//! resume <id>` beside `list`, run in process with am-testkit's
//! `FakeTerminal`, on stream copies of `fixtures/projects/scheduled`.
//!
//! Pinned here (tester, 2026-12-12; the plan's Code Map):
//!
//! ```text
//! am_app::cli::SchedulesContext {
//!     places: Places,
//!     identity: Arc<dyn ProjectIdentity>,   // the open's identity checks
//!     terminal: Box<dyn Terminal>,          // interactive TTY only for pause/resume
//!     clock: Arc<dyn am_domain::Clock>,     // a resume's next fire is computed from it
//! }
//! am_app::cli::schedules_with(args: &[String], ctx: SchedulesContext, out, err) -> i32
//!     args: list | pause <id> | resume <id>, then [--project <folder>]
//!     (`am_app::cli::schedules(args, places, out, err)` stays for `list`)
//! am_app::cli::SCHEDULES_USAGE names `pause <id>` and `resume <id>`
//! ```
//!
//! - Checks, in order: usage (2); stdin and stdout an interactive terminal
//!   (nothing read, the project not opened); no enabled stdio MCP server or
//!   `render: true` Source (a broken config fails closed); the project not
//!   held by `agentic serve` (refused naming it, and that it must be
//!   stopped first); then the engine's `resume_trigger` / `pause_trigger`
//!   as the person. One schedule per call; audited as a person.
//! - Resume: `paused:owner` / `paused:budget` to `active`, next fire from
//!   the clock; refused for an unknown id and an `active` schedule (a
//!   `paused:invalid-config` one resumes, story 4.1). Pause: `active`
//!   to `paused:owner`.
//!
//! No network, no real model. Written before the command exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

/// Each synced schedule's index in `hello`'s list (one row per index).
static NEXT_INDEX: AtomicU32 = AtomicU32::new(0);

use am_app::cli::{SCHEDULES_USAGE, SchedulesContext, schedules_with};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::{Actor, RuntimeLayout};
use am_store::{Reader, WriteCommand};
use am_testkit::{FakeClock, FakeProjectIdentity, FakeTerminal};

const NOW: &str = "2026-12-14T12:00:00Z";
const STDIO_TOOLS: &str = "schema_version: 2\nmcp_servers:\n  - id: notes\n    transport: stdio\n    command: example-notes-server\n    version: 1.0.0\n    network: none\n    tools:\n      - name: list_notes\n        class: read\n";

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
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

fn scheduler() -> Actor {
    Actor::System {
        component: "scheduler".into(),
    }
}

impl Env {
    fn copy(&self) -> PathBuf {
        let root = self.dir.path().join("projects").join("scheduled");
        am_testkit::copy_tree(&am_testkit::fixture("projects/scheduled"), &root);
        root.canonicalize().unwrap()
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root)
            .unwrap()
            .project_id
            .expect("opened once");
        self.places.base.project(&id)
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).state_db()).unwrap()
    }

    /// Opens the project in process and syncs one trigger of `hello`
    /// (`paused:owner`); `state` then sets it as the app would: its id.
    fn with_schedule(&self, root: &Path, state: &str) -> String {
        let opened = open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &OpenRequest {
                root: root.to_path_buf(),
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap();
        let w = opened.store.writer();
        let id = am_store::new_id();
        w.exec(
            scheduler(),
            WriteCommand::SyncTrigger {
                trigger_id: id.clone(),
                workflow: "hello".into(),
                // Manager fix: one row per (workflow, index), so each
                // schedule of a test takes its own index.
                index: NEXT_INDEX.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
                cron: "0 8 * * 2".into(),
                tz: "UTC".into(),
                catch_up: "once".into(),
                next_fire: Some("2026-12-15T08:00:00Z".into()),
            },
        )
        .unwrap();
        match state {
            "paused:owner" => {}
            "active" => w
                .exec(
                    Actor::Human {
                        person: "owner".into(),
                        hat: "Owner".into(),
                    },
                    WriteCommand::ResumeTrigger {
                        trigger_id: id.clone(),
                        next_fire: "2026-12-15T08:00:00Z".into(),
                    },
                )
                .unwrap(),
            "paused:invalid-config" => w
                .exec(
                    scheduler(),
                    WriteCommand::PauseTrigger {
                        trigger_id: id.clone(),
                        reason: "invalid-config".into(),
                    },
                )
                .unwrap(),
            other => panic!("{other}"),
        }
        drop(w);
        drop(opened);
        id
    }

    fn state(&self, root: &Path, id: &str) -> am_store::TriggerRow {
        self.reader(root).trigger(id).unwrap().unwrap()
    }

    fn audit(&self, root: &Path) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        self.reader(root).export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn run(&self, args: &[&str], root: &Path, term: &FakeTerminal) -> Ran {
        let mut argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        argv.push("--project".into());
        argv.push(root.to_string_lossy().into_owned());
        let ctx = SchedulesContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term.clone()),
            clock: FakeClock::at(NOW),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = schedules_with(&argv, ctx, &mut out, &mut err);
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn assert_closed(&self, root: &Path) {
        assert!(!am_store::lock_is_held(&self.layout(root)), "lock released");
    }
}

/// On a terminal, resume takes `paused:owner` to `active` with its next
/// fire after the clock, audited `trigger.resumed` as a person; pause takes
/// it back to `paused:owner` (reason owner). One schedule per call.
#[test]
fn resume_and_pause_one_schedule_on_a_terminal() {
    let env = env();
    let root = env.copy();
    let id = env.with_schedule(&root, "paused:owner");
    let t = FakeTerminal::new();

    let ran = env.run(&["resume", &id], &root, &t);

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.out.contains(&id), "{}", ran.all());
    let row = env.state(&root, &id);
    assert_eq!(row.state, "active");
    let next: jiff::Timestamp = row.next_fire.unwrap().parse().unwrap();
    assert_eq!(
        next.to_string(),
        "2026-12-15T08:00:00Z",
        "next fire from the clock"
    );
    let last = env.audit(&root).last().cloned().unwrap();
    assert_eq!(last["action"], "trigger.resumed", "{last}");
    assert_eq!(last["actor"]["kind"], "human", "{last}");
    env.assert_closed(&root);

    let ran = env.run(&["pause", &id], &root, &t);

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.state(&root, &id).state, "paused:owner");
    let last = env.audit(&root).last().cloned().unwrap();
    assert_eq!(last["action"], "trigger.paused", "{last}");
    assert_eq!(last["actor"]["kind"], "human", "{last}");
    assert_eq!(last["args"]["reason"], "owner", "{last}");
    env.assert_closed(&root);
}

/// Piped stdin: refused in words naming the terminal, nothing read, the
/// project not opened, the schedule unchanged.
#[test]
fn piped_stdin_is_refused() {
    let env = env();
    let root = env.copy();
    let id = env.with_schedule(&root, "paused:owner");
    let db = env.layout(&root).state_db();
    let bytes = std::fs::read(&db).unwrap();
    for verb in ["resume", "pause"] {
        let t = FakeTerminal::piped();
        let ran = env.run(&[verb, &id], &root, &t);
        assert_eq!(ran.code, 1, "{verb}: {}", ran.all());
        assert!(ran.err.contains("terminal"), "{verb}: {}", ran.all());
        assert_eq!(t.reads(), 0);
    }
    assert_eq!(std::fs::read(&db).unwrap(), bytes, "not opened");
    assert_eq!(env.state(&root, &id).state, "paused:owner");
    env.assert_closed(&root);
}

/// Refusals in words, nothing changed: an unknown id; resume of an active
/// schedule; pause of a paused one. (A `paused:invalid-config` resume is
/// allowed: story 4.1's `schedule_identity` test binds it; manager fix.) Usage errors exit 2.
#[test]
fn refusals_in_words_change_nothing() {
    let env = env();
    let root = env.copy();
    let t = FakeTerminal::new();

    let ran = env.run(&["resume", &am_store::new_id()], &root, &t);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("no schedule"), "{}", ran.all());

    let active = env.with_schedule(&root, "active");
    let before = env.state(&root, &active);
    let ran = env.run(&["resume", &active], &root, &t);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("active"), "{}", ran.all());
    assert_eq!(env.state(&root, &active), before);

    let paused = env.with_schedule(&root, "paused:owner");
    let before = env.state(&root, &paused);
    let ran = env.run(&["pause", &paused], &root, &t);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(env.state(&root, &paused), before);

    for args in [vec!["pause"], vec!["resume"], vec!["stop", "x"]] {
        let ran = env.run(&args, &root, &t);
        assert_eq!(ran.code, 2, "{args:?}: {}", ran.all());
        assert!(
            ran.err.contains("usage: agentic schedules"),
            "{}",
            ran.all()
        );
    }
    assert!(SCHEDULES_USAGE.contains("pause <id>"), "{SCHEDULES_USAGE}");
    assert!(SCHEDULES_USAGE.contains("resume <id>"), "{SCHEDULES_USAGE}");
    env.assert_closed(&root);
}

/// An enabled stdio MCP server (a program that runs as the owner) or a
/// broken `tools.yaml` (fails closed) refuses the command, naming it;
/// nothing read or written.
#[test]
fn an_owner_child_refuses_pause_and_resume() {
    for (what, text, name) in [
        ("a stdio MCP server", STDIO_TOOLS, "notes"),
        (
            "a tools.yaml with an error",
            "schema_version: 2\nmcp_servers: [\n",
            "tools.yaml",
        ),
    ] {
        let env = env();
        let root = env.copy();
        let id = env.with_schedule(&root, "paused:owner");
        std::fs::write(root.join("tools.yaml"), text).unwrap();
        let t = FakeTerminal::new();
        let ran = env.run(&["resume", &id], &root, &t);
        assert_eq!(ran.code, 1, "{what}: {}", ran.all());
        assert!(ran.err.contains(name), "{what}: {}", ran.all());
        assert_eq!(env.state(&root, &id).state, "paused:owner", "{what}");
        env.assert_closed(&root);
    }
}

/// DR-318: while `agentic serve` holds the project, the command is refused
/// naming `agentic serve` and that it must be stopped first.
#[test]
fn a_project_held_by_serve_is_refused() {
    let env = env();
    let root = env.copy();
    let id = env.with_schedule(&root, "paused:owner");
    let (held, _) = am_store::open_runtime(&env.layout(&root), "Holder Mac".into()).unwrap();
    let t = FakeTerminal::new();

    let ran = env.run(&["resume", &id], &root, &t);

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("agentic serve"), "{}", ran.all());
    assert!(ran.err.contains("stopped first"), "{}", ran.all());
    drop(held);
    assert_eq!(env.state(&root, &id).state, "paused:owner");
}

/// `list` through the same entry still reads without a terminal and
/// names how to resume a paused schedule (DR-318: stop `agentic serve`
/// first).
#[test]
fn list_reads_without_a_terminal() {
    let env = env();
    let root = env.copy();
    let id = env.with_schedule(&root, "paused:owner");
    let t = FakeTerminal::piped();
    let ran = env.run(&["list"], &root, &t);
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        ran.out.contains(&format!("agentic schedules resume {id}")),
        "{}",
        ran.all()
    );
    assert!(ran.out.contains("agentic serve"), "{}", ran.all());
}

impl Env {
    /// Story 4.15: one synced event trigger of `hello` (`paused:owner`),
    /// from another department's source when `cross_team`: its id.
    fn with_event_trigger(&self, root: &Path, cross_team: bool) -> String {
        let opened = open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &OpenRequest {
                root: root.to_path_buf(),
                confirm_move: false,
                take_over: false,
            },
            &mut NoPrompt,
        )
        .unwrap();
        let id = am_store::new_id();
        opened
            .store
            .writer()
            .exec(
                scheduler(),
                WriteCommand::SyncEventTrigger {
                    trigger_id: id.clone(),
                    workflow: "hello".into(),
                    index: NEXT_INDEX.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
                    on: "workflow_completed:wf-source".into(),
                    only_if: "succeeded".into(),
                    cross_team,
                    max_chain_depth: 3,
                },
            )
            .unwrap();
        drop(opened);
        id
    }
}

/// Owner answer (a) to PR 159 (2026-12-13): a person at a real
/// interactive terminal resumes an event trigger from another department
/// by typing the confirmation the command asks for (as `agentic stop
/// --release` does); anything else typed, or a piped stdin, resumes
/// nothing and writes nothing. A same-department event trigger resumes
/// with no question.
#[test]
fn a_cross_department_event_trigger_resumes_on_a_terminal_only_with_the_typed_confirmation() {
    let env = env();
    let root = env.copy();
    let id = env.with_event_trigger(&root, true);
    let before = env.audit(&root);

    let piped = FakeTerminal::piped();
    let ran = env.run(&["resume", &id], &root, &piped);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("terminal"), "{}", ran.all());
    assert_eq!(piped.reads(), 0);

    let t = FakeTerminal::new();
    t.line("yes");
    let ran = env.run(&["resume", &id], &root, &t);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.err.contains("widen"),
        "says what to type: {}",
        ran.all()
    );
    assert_eq!(env.state(&root, &id).state, "paused:owner");
    assert_eq!(env.audit(&root), before, "nothing written");
    env.assert_closed(&root);

    // Ctrl-C at the prompt, or the input ending: nothing written.
    for t in [
        {
            let t = FakeTerminal::new();
            t.interrupt();
            t
        },
        FakeTerminal::new(),
    ] {
        let ran = env.run(&["resume", &id], &root, &t);
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert_eq!(env.state(&root, &id).state, "paused:owner");
        assert_eq!(env.audit(&root), before, "nothing written");
        env.assert_closed(&root);
    }

    let t = FakeTerminal::new();
    t.line("widen");
    let ran = env.run(&["resume", &id], &root, &t);
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        ran.out.contains("wf-source"),
        "names the source: {}",
        ran.all()
    );
    assert_eq!(env.state(&root, &id).state, "active");
    let last = env.audit(&root).last().cloned().unwrap();
    assert_eq!(last["action"], "trigger.resumed", "{last}");
    assert_eq!(last["actor"]["kind"], "human", "{last}");
    assert_eq!(last["args"]["confirmed"], true, "{last}");
    env.assert_closed(&root);

    let same = env.with_event_trigger(&root, false);
    let ran = env.run(&["resume", &same], &root, &FakeTerminal::new());
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.state(&root, &same).state, "active");
}
