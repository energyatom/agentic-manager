//! Epic 4 story 4 at the CLI (R6; AD-8, AD-15, AD-20 as amended
//! 2026-12-12; owner 2026-12-12: "a manual start runs only that run and
//! never clears the global stop; releasing Stop everything needs its own
//! explicit command"; the release command's name `agentic stop --release`
//! is the owner's):
//!
//! - `agentic stop` with no server sets the persisted flag through the
//!   store, pauses every active schedule with reason stop and says what it
//!   stopped in words ("Stopped 0 running workflows and paused 1
//!   schedule"); `agentic status` then says everything is stopped;
//!   `agentic schedules list` shows a schedule resumed in the hold as held.
//! - `agentic stop --release` is refused from piped input (nothing
//!   written); on a terminal, after the owner types `release`, it clears
//!   the flag with one `stop.released` entry naming the person and resumes
//!   no schedule.
//! - With the flag set, `agentic run` runs only that run to its end; the
//!   flag is still set afterwards and the run's hand-off into another
//!   workflow stays queued; `agentic resume` in the hold starts no queued
//!   run; after the release, `agentic resume` starts it.
//!
//! On stream copies of `fixtures/projects/hand-offs` and
//! `fixtures/projects/cross-teams` (ids read from the fixture's files, never
//! spelled here, AD-23); every model behind one `FakeLlm`. No network, no
//! real model. Written before the release exists (tester, 2026-12-13).
//!
//! What these tests pin:
//!
//! ```text
//! am_app::cli::ReleaseContext { places, identity, terminal: Box<dyn Terminal>, clock: Arc<dyn Clock> }
//! am_app::cli::release(args: &[String] /* [--project <folder>] */, ctx, out, err) -> i32
//!     // `agentic stop --release`; 0 released, 1 refused (in words), 2 usage
//! ```
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[path = "support/first_load.rs"]
mod first_load;
use am_app::cli::{ReleaseContext, RunContext, StopContext};
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_config::ModelRef;
use am_domain::{Actor, LlmProvider, RuntimeLayout};
use am_engine::limits::ExecLimits;
use am_store::{Reader, RunRow, WriteCommand};
use am_testkit::{FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};

const CLOCK: &str = "2026-12-14T12:00:00Z";
const HELD: &str = "everything is stopped";
const RELEASE: &str = "agentic stop --release";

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

struct NoPrompt;

impl Prompt for NoPrompt {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

fn texts(turns: &[&str]) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(
        turns.iter().map(|t| ScriptedTurn::text(*t)).collect(),
    ))
}

/// Every model of the fixture on `llm` (both teams' seats use the one
/// local Account).
fn on(llm: &Arc<FakeLlm>) -> am_app::cli::Providers {
    let llm = llm.clone();
    Arc::new(move |_m: &ModelRef| Ok(llm.clone() as Arc<dyn LlmProvider>))
}

fn project_args(root: &Path) -> Vec<String> {
    vec!["--project".to_string(), root.to_string_lossy().into_owned()]
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// The workflow ids of a fixture: the one with no `handoff:` (receives)
/// and the one whose steps hand off with neither a gate nor a table.
fn sender_and_receiver(root: &Path) -> (String, String) {
    let mut sender = None;
    let mut receiver = None;
    for e in std::fs::read_dir(root.join("workflows")).unwrap() {
        let p = e.unwrap().path();
        let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&p).unwrap();
        if !text.contains("handoff:") {
            receiver = Some(stem);
        } else if !text.contains("gate:") && !text.contains("table:") {
            sender = Some(stem);
        }
    }
    (sender.unwrap(), receiver.unwrap())
}

impl Env {
    fn copy_of(&self, fixture: &str) -> PathBuf {
        let root = self.dir.path().join("projects").join(fixture);
        am_testkit::copy_tree(&am_testkit::fixture(&format!("projects/{fixture}")), &root);
        root.canonicalize().unwrap()
    }

    fn run_ctx(&self, llm: &Arc<FakeLlm>) -> RunContext {
        RunContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            providers: am_app::cli::fixed(on(llm)),
            clock: am_testkit::FakeClock::at(CLOCK),
            limits: ExecLimits::new(),
            raw_stream: None,
        }
    }

    async fn run(&self, root: &Path, workflow: &str, llm: &Arc<FakeLlm>) -> Ran {
        let mut argv = vec![workflow.to_string()];
        argv.extend(project_args(root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = first_load::run(&argv, self.run_ctx(llm), &mut out, &mut err).await;
        ran_of(code, out, err)
    }

    async fn resume(&self, root: &Path, llm: &Arc<FakeLlm>) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code =
            am_app::cli::resume(&project_args(root), self.run_ctx(llm), &mut out, &mut err).await;
        ran_of(code, out, err)
    }

    fn stop(&self, root: &Path) -> Ran {
        let ctx = StopContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::stop(&project_args(root), ctx, &mut out, &mut err);
        ran_of(code, out, err)
    }

    fn release(&self, root: &Path, term: FakeTerminal) -> Ran {
        let ctx = ReleaseContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(term),
            clock: am_testkit::FakeClock::at(CLOCK),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::release(&project_args(root), ctx, &mut out, &mut err);
        ran_of(code, out, err)
    }

    fn status(&self, root: &Path) -> Ran {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::status(&project_args(root), &self.places, &mut out, &mut err);
        ran_of(code, out, err)
    }

    fn schedules_list(&self, root: &Path) -> Ran {
        let mut argv = vec!["list".to_string()];
        argv.extend(project_args(root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::schedules(&argv, &self.places, &mut out, &mut err);
        ran_of(code, out, err)
    }

    fn layout(&self, root: &Path) -> RuntimeLayout {
        let id = am_config::read_company(root).unwrap().project_id.unwrap();
        self.places.base.project(&id)
    }

    fn reader(&self, root: &Path) -> Reader {
        Reader::open(&self.layout(root).state_db()).unwrap()
    }

    fn held(&self, root: &Path) -> bool {
        self.reader(root).global_stop().unwrap().is_some()
    }

    fn runs_of(&self, root: &Path, workflow: &str) -> Vec<RunRow> {
        self.reader(root)
            .runs()
            .unwrap()
            .into_iter()
            .filter(|r| r.workflow == workflow)
            .collect()
    }

    fn audit(&self, root: &Path, action: &str) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        self.reader(root).export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|e| e["action"] == action)
            .collect()
    }

    /// One active schedule of `workflow`, written as the loop and the
    /// owner would; its id.
    fn active_schedule(&self, root: &Path, workflow: &str) -> String {
        let req = OpenRequest {
            root: root.to_path_buf(),
            confirm_move: false,
            take_over: false,
        };
        let opened = open_project(
            &self.places,
            &FakeProjectIdentity::new("Test Mac"),
            &req,
            &mut NoPrompt,
        )
        .unwrap();
        let id = am_store::new_id();
        let w = opened.store.writer();
        w.exec(
            Actor::System {
                component: "scheduler".into(),
            },
            WriteCommand::SyncTrigger {
                trigger_id: id.clone(),
                workflow: workflow.into(),
                index: 0,
                cron: "0 8 * * 2".into(),
                tz: "UTC".into(),
                catch_up: "once".into(),
                next_fire: Some("2026-12-15T08:00:00Z".into()),
            },
        )
        .unwrap();
        w.exec(
            owner(),
            WriteCommand::ResumeTrigger {
                trigger_id: id.clone(),
                next_fire: "2026-12-15T08:00:00Z".into(),
            },
        )
        .unwrap();
        id
    }

    /// The owner resumes schedule `id` from a terminal.
    fn resume_schedule(&self, root: &Path, id: &str) -> Ran {
        let ctx = am_app::cli::SchedulesContext {
            places: self.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
            terminal: Box::new(FakeTerminal::new()),
            clock: am_testkit::FakeClock::at(CLOCK),
        };
        let mut argv = vec!["resume".to_string(), id.to_string()];
        argv.extend(project_args(root));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::schedules_with(&argv, ctx, &mut out, &mut err);
        ran_of(code, out, err)
    }

    fn state(&self, root: &Path, id: &str) -> String {
        self.reader(root).trigger(id).unwrap().unwrap().state
    }
}

/// `agentic stop` with no server: the flag is set and persisted, the one
/// active schedule paused with reason stop, the words say what it stopped;
/// `agentic status` says everything is stopped and how to release it; a
/// schedule resumed in the hold is listed as held, the flag still set.
#[tokio::test]
async fn stop_with_no_server_sets_the_flag_and_says_what_it_stopped() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let id = env.active_schedule(&root, "wf-any");

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped
            .out
            .contains("Stopped 0 running workflows and paused 1 schedule"),
        "{}",
        stopped.all()
    );
    assert!(stopped.out.contains(RELEASE), "{}", stopped.all());
    assert!(env.held(&root));
    assert_eq!(env.state(&root, &id), "paused:stop");
    let set = env.audit(&root, "stop.set");
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["actor"]["kind"], "human", "{}", set[0]);

    let status = env.status(&root);
    assert_eq!(status.code, 0, "{}", status.all());
    assert!(status.out.contains(HELD), "{}", status.all());
    assert!(status.out.contains(RELEASE), "{}", status.all());

    let resumed = env.resume_schedule(&root, &id);
    assert_eq!(resumed.code, 0, "{}", resumed.all());
    assert!(env.held(&root), "a schedule resume never clears the flag");
    let listed = env.schedules_list(&root);
    assert!(
        listed.out.contains("held") && listed.out.contains(RELEASE),
        "{}",
        listed.all()
    );
}

/// Story 4.5: a queued catch-up run that the stop cancels with its paused
/// schedule is still named as cancelled, and nothing says nothing was
/// running.
#[tokio::test]
async fn stop_with_no_server_names_the_queued_catch_up_run_it_cancels() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let id = env.active_schedule(&root, "wf-any");
    let queued = am_store::new_id();
    let fire = |run_id: String, at: &str| am_store::CatchUpRun {
        run_id,
        scheduled_for: at.into(),
    };
    am_store::Store::open(&env.layout(&root).state_db())
        .unwrap()
        .writer()
        .exec(
            Actor::System {
                component: "scheduler".into(),
            },
            WriteCommand::RecordCatchUp {
                trigger_id: id,
                first: fire(am_store::new_id(), "2026-12-15T08:00:00Z"),
                queued: vec![fire(queued.clone(), "2026-12-22T08:00:00Z")],
                dropped: None,
                missed: am_store::MissedFires {
                    count: 2,
                    at_least: false,
                    first: "2026-12-15T08:00:00Z".into(),
                    last: "2026-12-22T08:00:00Z".into(),
                },
                next_fire: "2026-12-29T08:00:00Z".into(),
            },
        )
        .unwrap();

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(
        stopped.out.contains(&format!("run {queued} cancelled")),
        "{}",
        stopped.all()
    );
    assert!(
        !stopped.out.contains("nothing is running"),
        "{}",
        stopped.all()
    );
}

/// Epic connectors-sources story 42 (DR-621): `agentic stop` with no server
/// whose flag cannot be written. When the queued run cannot be cancelled
/// either, it says that the run can start after a restart; once it can be, the
/// run is cancelled and nothing says so.
#[tokio::test]
async fn an_unsaved_stop_with_no_server_says_whether_queued_runs_can_start() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let id = env.active_schedule(&root, "wf-any");
    let queued = am_store::new_id();
    let fire = |run_id: String, at: &str| am_store::CatchUpRun {
        run_id,
        scheduled_for: at.into(),
    };
    am_store::Store::open(&env.layout(&root).state_db())
        .unwrap()
        .writer()
        .exec(
            Actor::System {
                component: "scheduler".into(),
            },
            WriteCommand::RecordCatchUp {
                trigger_id: id,
                first: fire(am_store::new_id(), "2026-12-15T08:00:00Z"),
                queued: vec![fire(queued.clone(), "2026-12-22T08:00:00Z")],
                dropped: None,
                missed: am_store::MissedFires {
                    count: 2,
                    at_least: false,
                    first: "2026-12-15T08:00:00Z".into(),
                    last: "2026-12-22T08:00:00Z".into(),
                },
                next_fire: "2026-12-29T08:00:00Z".into(),
            },
        )
        .unwrap();
    let status = || {
        let run = env.reader(&root).run(&queued).unwrap().unwrap();
        run.status
    };
    let db = rusqlite::Connection::open(env.layout(&root).state_db()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;
         CREATE TRIGGER no_cancel BEFORE UPDATE ON runs WHEN NEW.status = 'cancelled'
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    )
    .unwrap();

    let failed = env.stop(&root);
    assert_eq!(failed.code, 1, "{}", failed.all());
    assert_eq!(status(), "queued");
    assert!(
        failed.err.contains("can start after a restart"),
        "{}",
        failed.all()
    );
    // Story 47.
    assert!(
        failed
            .err
            .contains(&format!("run {queued} was not cancelled")),
        "{}",
        failed.all()
    );
    assert_eq!(failed.out, unsaved_words(0), "{}", failed.err);

    db.execute_batch("DROP TRIGGER no_cancel").unwrap();
    let stopped = env.stop(&root);
    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(!env.held(&root), "it was saved");
    assert_eq!(status(), "cancelled");
    assert!(
        !stopped.all().contains("can start after a restart"),
        "{}",
        stopped.all()
    );
    assert_eq!(
        stopped.out,
        format!("run {queued} cancelled\n{}", unsaved_words(1)),
        "{}",
        stopped.err
    );
    assert!(
        !stopped.err.contains("was not cancelled"),
        "{}",
        stopped.err
    );
}

/// Epic connectors-sources story 47 (DR-629): the last line of a stop that
/// could not be saved and that cancelled `queued` queued runs.
fn unsaved_words(queued: usize) -> String {
    let runs = if queued == 1 { "run" } else { "runs" };
    format!(
        "agentic: Stopped 0 running workflows and cancelled {queued} queued {runs}, but this stop is not saved: active schedules and any run still in the queue start again with the next `agentic serve`. Run `agentic stop` again before that\n"
    )
}

/// The last line of a saved stop that paused nothing.
const SAVED_WORDS: &str = "agentic: Stopped 0 running workflows and paused 0 schedules; nothing starts on its own until `agentic stop --release` (a run you start yourself runs, only that run)\n";

impl Env {
    /// A project opened once, and a connection to its database.
    fn opened_once(&self) -> (PathBuf, rusqlite::Connection) {
        let root = self.copy_of("hand-offs");
        assert_eq!(self.stop(&root).code, 0);
        let db = rusqlite::Connection::open(self.layout(&root).state_db()).unwrap();
        db.execute_batch("DELETE FROM global_stop").unwrap();
        (root, db)
    }
}

const NO_STOP: &str = "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
     BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;";

/// Story 47: with no run at all, an unsaved stop says so too; a saved one
/// says what it always said, byte for byte.
#[tokio::test]
async fn a_stop_with_no_run_says_whether_it_is_saved() {
    let env = env();
    let (root, db) = env.opened_once();
    let nothing = format!(
        "agentic: nothing is running in {}: no run is running, waiting, queued or interrupted\n",
        root.display()
    );

    db.execute_batch(NO_STOP).unwrap();
    let unsaved = env.stop(&root);
    assert_eq!(unsaved.code, 1, "{}", unsaved.all());
    assert!(!env.held(&root), "it was saved");
    assert_eq!(unsaved.out, format!("{nothing}{}", unsaved_words(0)));
    assert!(!unsaved.all().contains(RELEASE), "{}", unsaved.all());

    db.execute_batch("DROP TRIGGER no_stop").unwrap();
    let saved = env.stop(&root);
    assert_eq!(saved.code, 0, "{}", saved.all());
    assert_eq!(saved.out, format!("{nothing}{SAVED_WORDS}"));
    assert_eq!(saved.err, "");
}

/// Story 47 (PR 423's review, L2): after an unsaved stop the writer cancels
/// the queued runs of schedules itself, before the command asks for it
/// (`true`) or after the command's own try failed (`false`). Either way the
/// run is named once as cancelled, and never as not cancelled.
#[tokio::test]
async fn a_queued_run_that_the_writer_cancelled_is_never_said_to_be_left() {
    for writer_first in [true, false] {
        let env = env();
        let (root, db) = env.opened_once();
        env.active_schedule(&root, "wf-any");
        // The newest is cancelled first.
        let (timed, own) = if writer_first {
            ("2026-12-01T09:00:00.000Z", "2026-12-02T09:00:00.000Z")
        } else {
            ("2026-12-02T09:00:00.000Z", "2026-12-01T09:00:00.000Z")
        };
        for (id, origin, at) in [("r-timed", "catch-up", timed), ("r-own", "manual", own)] {
            db.execute(
                "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at)
                 VALUES (?1, 'wf-any', ?2, 'queued', ?3, ?3)",
                [id, origin, at],
            )
            .unwrap();
        }
        // The schedule's run can be cancelled only once the person's is.
        db.execute_batch(&format!(
            "INSERT INTO fires (trigger_id, scheduled_for, fired_at, kind, run_id)
             SELECT id, '{CLOCK}', '{CLOCK}', 'catch_up', 'r-timed' FROM triggers;
             {NO_STOP}
             CREATE TRIGGER no_cancel BEFORE UPDATE ON runs
             WHEN NEW.status = 'cancelled' AND NEW.id = 'r-timed'
              AND (SELECT status FROM runs WHERE id = 'r-own') = 'queued'
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;"
        ))
        .unwrap();

        let stopped = env.stop(&root);

        for id in ["r-timed", "r-own"] {
            let run = env.reader(&root).run(id).unwrap().unwrap();
            assert_eq!(run.status, "cancelled", "{id}");
        }
        assert!(
            !stopped.err.contains("was not cancelled"),
            "writer first: {writer_first}\n{}",
            stopped.all()
        );
        assert_eq!(
            stopped.out,
            format!(
                "run r-own cancelled\nrun r-timed cancelled\n{}",
                unsaved_words(2)
            ),
            "{}",
            stopped.err
        );
        assert_eq!(stopped.code, 1, "{}", stopped.all());
    }
}

/// Story 47: a saved stop with queued runs says what it always said, byte
/// for byte. One that is saved, but whose count of schedules cannot be read,
/// never says that it is not saved.
#[tokio::test]
async fn a_saved_stop_with_a_queued_run_says_what_it_always_said() {
    let env = env();
    let (root, db) = env.opened_once();
    let queue = |id: &str| {
        db.execute(
            "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at)
             VALUES (?1, 'wf-any', 'manual', 'queued', ?2, ?2)",
            [id, CLOCK],
        )
        .unwrap();
    };
    queue("r-one");
    let saved = env.stop(&root);
    assert_eq!(saved.code, 0, "{}", saved.all());
    assert_eq!(saved.out, format!("run r-one cancelled\n{SAVED_WORDS}"));
    assert_eq!(saved.err, "");

    queue("r-two");
    db.execute_batch(
        "DELETE FROM global_stop;
         CREATE TRIGGER no_count AFTER INSERT ON global_stop
         BEGIN UPDATE global_stop SET paused = 'x'; END;",
    )
    .unwrap();
    let unread = env.stop(&root);
    assert_eq!(unread.code, 1, "{}", unread.all());
    assert!(unread.err.contains("is saved"), "{}", unread.all());
    assert!(
        unread.err.contains("nothing starts on its own until"),
        "{}",
        unread.all()
    );
    for wrong in ["not saved", "could not be persisted", "paused 0"] {
        assert!(!unread.all().contains(wrong), "{}", unread.all());
    }
    assert_eq!(unread.out, "run r-two cancelled\n");
}

/// `agentic stop --release` from piped input is refused, nothing written;
/// on a terminal, once the owner types `release`, the flag is cleared
/// with one entry naming the person, and no schedule is resumed. A
/// release with nothing held is refused.
#[tokio::test]
async fn release_is_refused_from_piped_input_and_clears_the_flag_on_a_terminal() {
    let env = env();
    let root = env.copy_of("hand-offs");
    let id = env.active_schedule(&root, "wf-any");
    assert_eq!(env.stop(&root).code, 0);

    let piped = FakeTerminal::piped();
    piped.line("release");
    let refused = env.release(&root, piped);
    assert_eq!(refused.code, 1, "{}", refused.all());
    assert!(
        refused.err.contains("interactive terminal"),
        "{}",
        refused.all()
    );
    assert!(env.held(&root), "still set");
    assert!(env.audit(&root, "stop.released").is_empty());

    // Anything but `release` typed: nothing is released.
    let t = FakeTerminal::new();
    t.line("yes");
    let declined = env.release(&root, t);
    assert_eq!(declined.code, 1, "{}", declined.all());
    assert!(env.held(&root));

    let t = FakeTerminal::new();
    t.line("release");
    let released = env.release(&root, t);
    assert_eq!(released.code, 0, "{}", released.all());
    assert!(!env.held(&root));
    let entries = env.audit(&root, "stop.released");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["actor"]["kind"], "human", "{}", entries[0]);
    assert_eq!(env.state(&root, &id), "paused:stop", "no schedule resumed");
    assert!(
        !env.status(&root).out.contains(HELD),
        "status no longer says everything is stopped"
    );

    let t = FakeTerminal::new();
    t.line("release");
    let again = env.release(&root, t);
    assert_eq!(again.code, 1, "{}", again.all());
    assert_eq!(env.audit(&root, "stop.released").len(), 1);
}

impl Env {
    /// A run of `sender` whose step sent its output to `receiver`, past
    /// `review` when given, and whose process ended before the delivery.
    fn undelivered(
        &self,
        root: &Path,
        (sender, receiver): (&str, &str),
        review: Option<am_store::NewReview>,
    ) -> am_store::DeliveryRow {
        let store = am_store::Store::open(&self.layout(root).state_db()).unwrap();
        let exec = |cmd| {
            let engine = Actor::System {
                component: "engine".into(),
            };
            store.writer().exec(engine, cmd).unwrap();
        };
        let held = review.is_some();
        let run_id = am_store::new_id();
        exec(WriteCommand::CreateRun {
            run_id: run_id.clone(),
            workflow: sender.into(),
            origin: "manual".into(),
            steps: vec!["send".into()],
            config_hash: None,
            accounts_sha256: None,
            destinations: vec![],
            branches: vec![],
            hand_offs: vec![am_store::NewHandOff {
                from_step: "send".into(),
                from_team: "team-a".into(),
                to_teams: vec!["team-b".into()],
                to_workflow: receiver.into(),
                to_step: None,
                payload: am_store::HandOffPayload::Output,
                review,
            }],
        });
        let step_run_id = store.reader().unwrap().steps(&run_id).unwrap()[0]
            .id
            .clone();
        exec(WriteCommand::StartAttempt {
            step_run_id: step_run_id.clone(),
            inputs: vec![],
            taint: am_domain::Taint::Clean,
            prompt: vec![],
            writes: am_store::AttemptWrites {
                seat: "seat-a".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        });
        let status = "succeeded".to_string();
        exec(WriteCommand::FinishStep {
            step_run_id,
            status: status.clone(),
            output: Some("done".into()),
        });
        if !held {
            let run_id = run_id.clone();
            exec(WriteCommand::FinishRun { run_id, status });
        }
        self.sent(root, &run_id)
    }

    /// The one hand-off that the run `run_id` sent.
    fn sent(&self, root: &Path, run_id: &str) -> am_store::DeliveryRow {
        let mut sent = self.reader(root).deliveries_of_run(run_id).unwrap();
        assert_eq!(sent.len(), 1, "{sent:#?}");
        sent.remove(0)
    }

    /// The release, then `agentic resume`: nothing starts.
    async fn nothing_starts_after_the_release(&self, root: &Path, receiver: &str) {
        let t = FakeTerminal::new();
        t.line("release");
        let released = self.release(root, t);
        assert_eq!(released.code, 0, "{}", released.all());
        let llm = texts(&["Taken."]);
        let resumed = self.resume(root, &llm).await;
        let made = self.runs_of(root, receiver);
        assert!(made.is_empty(), "{}\n{made:#?}", resumed.all());
        assert_eq!(llm.calls(), 0, "{}", resumed.all());
    }
}

/// Epic connectors-sources story 65 (DR-648): `agentic stop` with no server
/// cancels a hand-off that is not delivered yet, names it, and never says
/// that nothing was running; no run comes of it after the release.
#[tokio::test]
async fn stop_with_no_server_cancels_a_hand_off_that_is_not_delivered() {
    let env = env();
    let root = env.copy_of("cross-teams");
    let (sender, receiver) = sender_and_receiver(&root);
    assert_eq!(env.stop(&root).code, 0);
    let t = FakeTerminal::new();
    t.line("release");
    assert_eq!(env.release(&root, t).code, 0);
    let sent = env.undelivered(&root, (&sender, &receiver), None);

    let stopped = env.stop(&root);

    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert_eq!(
        stopped.out,
        format!(
            "hand-off {} into {receiver} cancelled: it was not delivered yet\n{SAVED_WORDS}",
            sent.id
        ),
        "{}",
        stopped.err
    );
    assert_eq!(env.sent(&root, &sent.from_run).status, "cancelled");
    let entries = env.audit(&root, "handoff.cancelled");
    assert_eq!(entries.len(), 1, "{entries:#?}");
    assert_eq!(entries[0]["target"], sent.id.as_str());
    assert_eq!(entries[0]["actor"]["kind"], "human");
    env.nothing_starts_after_the_release(&root, &receiver).await;
}

/// Story 65: the same with a stop that cannot be saved. While no write can
/// cancel it, it is said to be left; the next `agentic stop` cancels it.
#[tokio::test]
async fn an_unsaved_stop_with_no_server_cancels_a_hand_off_that_is_not_delivered() {
    let env = env();
    let root = env.copy_of("cross-teams");
    let (sender, receiver) = sender_and_receiver(&root);
    assert_eq!(env.stop(&root).code, 0);
    let db = rusqlite::Connection::open(env.layout(&root).state_db()).unwrap();
    db.execute_batch("DELETE FROM global_stop").unwrap();
    let sent = env.undelivered(&root, (&sender, &receiver), None);
    let id = &sent.id;
    db.execute_batch(NO_STOP).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_drop BEFORE UPDATE ON handoff_deliveries WHEN NEW.status = 'cancelled'
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    )
    .unwrap();

    let failed = env.stop(&root);
    assert_eq!(failed.code, 1, "{}", failed.all());
    assert_eq!(env.sent(&root, &sent.from_run).status, "pending");
    let left = format!("hand-off {id} into {receiver} was not cancelled");
    assert!(failed.err.contains(&left), "{}", failed.all());
    assert!(
        failed.err.contains("can start after a restart"),
        "{}",
        failed.all()
    );

    db.execute_batch("DROP TRIGGER no_drop").unwrap();
    let stopped = env.stop(&root);
    assert_eq!(stopped.code, 1, "{}", stopped.all());
    assert!(!env.held(&root), "it was saved");
    assert_eq!(env.sent(&root, &sent.from_run).status, "cancelled");
    let named = format!("hand-off {id} into {receiver} cancelled");
    assert!(stopped.out.contains(&named), "{}", stopped.all());
    assert!(!stopped.err.contains(&left), "{}", stopped.all());
    let llm = texts(&["Taken."]);
    env.resume(&root, &llm).await;
    assert!(env.runs_of(&root, &receiver).is_empty());
    assert_eq!(llm.calls(), 0);
}

/// Story 65, option B (owner, 2027-01-02): what `agentic stop` with no server
/// does to an interrupted run whose hand-off is held for an AI review. With a
/// stop that cannot be saved, a run whose cancel the writer makes only as the
/// project closes is never said to be left.
#[tokio::test]
async fn stop_with_no_server_cancels_a_run_held_for_an_ai_review() {
    for saved in [true, false] {
        let env = env();
        let root = env.copy_of("cross-teams");
        let (sender, receiver) = sender_and_receiver(&root);
        assert_eq!(env.stop(&root).code, 0);
        let db = rusqlite::Connection::open(env.layout(&root).state_db()).unwrap();
        db.execute_batch("DELETE FROM global_stop").unwrap();
        let review = am_store::NewReview {
            seat: "seat-b".into(),
            team: "team-b".into(),
            person: false,
            max_returns: 1,
            timeout_ms: None,
        };
        let held = env.undelivered(&root, (&sender, &receiver), Some(review));
        let run = &held.from_run;
        if !saved {
            // The run can be cancelled only once the queued one is.
            db.execute_batch(&format!(
                "INSERT INTO runs (id, workflow, origin, status, created_at, updated_at)
                 VALUES ('r-own', '{sender}', 'manual', 'queued', '{CLOCK}', '{CLOCK}');
                 {NO_STOP}
                 CREATE TRIGGER no_cancel BEFORE UPDATE ON runs
                 WHEN NEW.status = 'cancelled' AND NEW.id = '{run}'
                  AND (SELECT status FROM runs WHERE id = 'r-own') = 'queued'
                 BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;"
            ))
            .unwrap();
        }

        let stopped = env.stop(&root);

        assert_eq!(stopped.code, if saved { 0 } else { 1 }, "{}", stopped.all());
        let status = env.reader(&root).run(run).unwrap().unwrap().status;
        assert_eq!(status, "cancelled", "saved: {saved}\n{}", stopped.all());
        assert!(
            stopped.out.contains(&format!("run {run} cancelled")),
            "{}",
            stopped.all()
        );
        assert!(
            !stopped.err.contains("was not cancelled"),
            "{}",
            stopped.all()
        );
        if saved {
            env.nothing_starts_after_the_release(&root, &receiver).await;
        }
        assert!(env.reader(&root).interrupted_runs().unwrap().is_empty());
    }
}

/// With the flag set, `agentic run` runs only that run to its end; the
/// flag is still set and its hand-off run stays queued; `agentic resume`
/// in the hold starts no queued run; after the release `agentic resume`
/// starts it.
#[tokio::test]
async fn a_manual_run_in_the_hold_runs_only_that_run_and_leaves_the_flag_set() {
    let env = env();
    let root = env.copy_of("cross-teams");
    let (sender, receiver) = sender_and_receiver(&root);
    let stopped = env.stop(&root);
    assert_eq!(stopped.code, 0, "{}", stopped.all());
    assert!(env.held(&root));

    let llm = texts(&["The work, made.", "Handed it over.", "Taken."]);
    let ran = env.run(&root, &sender, &llm).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let sent = env.runs_of(&root, &sender);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].status, "succeeded", "{}", ran.all());
    assert!(env.held(&root), "a manual start never clears the flag");
    assert!(env.status(&root).out.contains(HELD));
    let received = env.runs_of(&root, &receiver);
    assert_eq!(received.len(), 1, "{}", ran.all());
    assert_eq!(received[0].status, "queued", "{}", ran.all());
    assert_eq!(llm.calls(), 2, "the receiving run made no call");

    let resumed = env.resume(&root, &llm).await;
    assert_eq!(
        env.runs_of(&root, &receiver)[0].status,
        "queued",
        "resume in the hold starts no queued run: {}",
        resumed.all()
    );
    assert_eq!(llm.calls(), 2);

    let t = FakeTerminal::new();
    t.line("release");
    let released = env.release(&root, t);
    assert_eq!(released.code, 0, "{}", released.all());
    let after = env.resume(&root, &llm).await;
    assert_eq!(
        env.runs_of(&root, &receiver)[0].status,
        "succeeded",
        "{}",
        after.all()
    );
    assert_eq!(llm.calls(), 3);
}
