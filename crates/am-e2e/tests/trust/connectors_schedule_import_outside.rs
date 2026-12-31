//! Story 12.27 trust test (DR-564; AD-15, AD-16, AD-18, AD-39): an import
//! that replaces the owner seat or the table of a Source it does not bring
//! names that Source before the confirmation and pauses its active schedule
//! as the person, so no load starts by itself until a person resumes it. An
//! import that touches neither names no Source and pauses none. A Source
//! that gains a schedule between the plan and the apply makes the apply ask
//! again.
//!
//! The project is `fixtures/projects/import-outside` with four more
//! Sources. The scheduler loop reads the project's own files, on a
//! FakeClock. No model, no network. Written before an import named a Source
//! outside it.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/import.rs"]
mod import;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use am_api::{ApplyPreviewDto, ImportAppliedDto};
use am_domain::{BoxFuture, RunDriver, RunDriverError, RunStartRequest, RunStarted};
use am_engine::scheduler::{LoopParts, ScheduleLoop};
use am_testkit::FakeClock;
use import::*;

const TRIGGER: &str = "trigger:\n  schedule:\n    cron: \"0 8 * * 2\"\n";
const RECORDS: &str = "output:\n  records: true\n";
const TALLY: &str = "output:\n  table: tally\n  key: ref\n  mapping:\n    ref: ref\n";

const MONDAY: &str = "2026-12-14T12:00:00Z";
const FIRST: &str = "2026-12-15T08:00:01Z";
const SECOND: &str = "2026-12-22T08:00:01Z";

fn source(owner: &str, rest: &[&str]) -> String {
    format!(
        "schema_version: 2\nname: A Source\ndescription: Loads files.\ntype: local-repository\nowner_seat: {owner}\n{}",
        rest.concat()
    )
}

/// Records the workflows it was asked to start, and starts none.
#[derive(Default)]
struct Asked(Mutex<Vec<String>>);

impl Asked {
    fn take(&self) -> Vec<String> {
        let mut all = std::mem::take(&mut *self.0.lock().unwrap());
        all.sort();
        all
    }
}

impl RunDriver for Asked {
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        let (RunStartRequest::Scheduled { workflow, .. }
        | RunStartRequest::CatchUp { workflow, .. }
        | RunStartRequest::Manual { workflow, .. }) = request;
        self.0.lock().unwrap().push(workflow);
        Box::pin(async { Err(RunDriverError("this rig starts nothing".into())) })
    }
    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        panic!("a run of {workflow} was queued")
    }
    fn driving(&self) -> Vec<String> {
        Vec::new()
    }
    fn cancel_all(&self) {}
}

/// The served project with an import of `paths` (each description edited)
/// recorded, and its scheduler loop. `owned` is the seat spare's Source,
/// `stored` loads into the table tally and `apart` does neither: their
/// schedules are active. `idle`, the seat spare's, has none.
struct Project {
    _cli: support::Cli,
    served: Served,
    id: String,
    clock: Arc<FakeClock>,
    asked: Arc<Asked>,
    ticks: ScheduleLoop,
}

impl Project {
    async fn importing(paths: &[&str]) -> Project {
        let cli = support::cli();
        let staged = cli.dir.path().join("staged/project");
        support::copy_files(&repo("fixtures/projects/import-outside"), &staged);
        for (id, text) in [
            ("owned", source("spare", &[RECORDS, TRIGGER])),
            ("stored", source("worker", &[TALLY, TRIGGER])),
            ("apart", source("worker", &[RECORDS, TRIGGER])),
            ("idle", source("spare", &[RECORDS])),
        ] {
            std::fs::write(staged.join(format!("sources/{id}.yaml")), text).unwrap();
        }
        let from = cli.dir.path().join("import");
        for path in paths {
            let text = std::fs::read_to_string(staged.join(path)).unwrap();
            let edited = text.replacen("description: ", "description: Imported. ", 1);
            assert_ne!(edited, text, "{path} has a description");
            let at: PathBuf = from.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, edited).unwrap();
        }
        let (root, id) = opened_with(&cli, &staged, &from).await;
        let served = served(&cli, &root).await;
        let clock = FakeClock::at(MONDAY);
        let asked = Arc::new(Asked::default());
        let ticks = ScheduleLoop::new(LoopParts {
            clock: clock.clone(),
            store: served.store.clone(),
            driver: asked.clone(),
            config: am_app::schedules::config_source(root.clone()),
            stop: None,
            project: root,
        });
        let mut p = Project {
            _cli: cli,
            served,
            id,
            clock,
            asked,
            ticks,
        };
        p.fired_at(MONDAY).await;
        for source in ["apart", "owned", "stored"] {
            p.resume(source, MONDAY);
            assert_eq!(p.state(source), "active");
        }
        p
    }

    /// The workflows the loop asked to start in one tick at `at`, sorted.
    async fn fired_at(&mut self, at: &str) -> Vec<String> {
        self.clock.set(at);
        self.ticks.tick().await.unwrap();
        self.asked.take()
    }

    /// The trigger id of the Source `source`'s schedule.
    fn trigger(&self, source: &str) -> String {
        am_engine::scheduler::list(&self.served.store.reader().unwrap())
            .unwrap()
            .into_iter()
            .find(|e| e.workflow == format!("source:{source}"))
            .unwrap_or_else(|| panic!("{source} has a schedule"))
            .id
    }

    fn state(&self, source: &str) -> String {
        trigger_state(&self.served.store, &self.trigger(source))
    }

    /// A person resumes the schedule of `source`.
    fn resume(&self, source: &str, now: &str) {
        am_engine::scheduler::resume_trigger(
            &self.served.store,
            support::owner(),
            &self.trigger(source),
            now.parse().unwrap(),
        )
        .unwrap();
    }

    /// Call 1's preview, then the apply the person confirmed.
    async fn applied(&self) -> (ApplyPreviewDto, ImportAppliedDto) {
        let s = self.served.rig.sign_in().await;
        let mut ws = self.served.rig.events_with_session(&s, None).await;
        let (issued, token) = self.served.call_one(&s, &mut ws, &self.id).await;
        for source in ["apart", "owned", "stored"] {
            assert_eq!(self.state(source), "active", "call 1 pauses nothing");
        }
        let r = self.served.apply(&s, &self.id, &with_token(&token)).await;
        assert_eq!(r.status, 200, "{}", r.text());
        (
            issued.preview.expect("the import's preview"),
            serde_json::from_str(&r.body).unwrap(),
        )
    }
}

/// The import of `path` names and pauses `reached` alone, for `why`, and
/// nothing loads it until a person resumes it.
async fn pauses_only(path: &str, reached: &str, why: &str, others: [&str; 2]) {
    let mut p = Project::importing(&[path]).await;
    let (preview, applied) = p.applied().await;
    assert!(
        preview.words.contains(&format!(
            "1 Source(s) outside the import whose owner seat or table it brings: {reached};"
        )),
        "{}",
        preview.words
    );
    assert!(
        preview.diff.text.contains(&format!("{reached}: {why}")),
        "{}",
        preview.diff.text
    );
    assert!(
        !preview.words.contains("source:"),
        "a Source is named by its own id: {}",
        preview.words
    );

    assert_eq!(p.state(reached), "paused:owner");
    assert!(applied.paused_schedules.contains(&p.trigger(reached)));
    for other in others {
        assert_eq!(p.state(other), "active", "{other} is not touched");
        assert!(!applied.paused_schedules.contains(&p.trigger(other)));
    }

    let rest = others.map(|o| format!("source:{o}"));
    assert_eq!(p.fired_at(FIRST).await, rest, "{reached} loads nothing");
    p.resume(reached, FIRST);
    let fired = p.fired_at(SECOND).await;
    assert!(
        fired.contains(&format!("source:{reached}")),
        "a person's resume starts it again: {fired:?}"
    );
}

#[tokio::test]
async fn a_replaced_owner_seat_pauses_the_outside_sources_schedule_and_names_it_first() {
    pauses_only(
        "seats/spare.md",
        "owned",
        "its owner seat is the imported seat spare",
        ["apart", "stored"],
    )
    .await;
}

#[tokio::test]
async fn a_replaced_table_pauses_the_outside_sources_schedule_and_names_it_first() {
    pauses_only(
        "tables/tally.yaml",
        "stored",
        "it loads into the imported table tally",
        ["apart", "owned"],
    )
    .await;
}

#[tokio::test]
async fn an_import_that_touches_neither_names_no_source_and_pauses_none() {
    let mut p = Project::importing(&["dashboards/board.yaml"]).await;
    let (preview, applied) = p.applied().await;
    for text in [&preview.words, &preview.diff.text] {
        assert!(!text.contains("outside the import"), "{text}");
    }
    assert!(applied.paused_schedules.is_empty(), "{applied:?}");
    assert_eq!(
        p.fired_at(FIRST).await,
        ["source:apart", "source:owned", "source:stored"]
    );
}

#[tokio::test]
async fn a_source_that_gains_a_schedule_after_the_plan_makes_the_apply_ask_again() {
    let mut p = Project::importing(&["seats/spare.md"]).await;
    let s = p.served.rig.sign_in().await;
    let mut ws = p.served.rig.events_with_session(&s, None).await;
    let (_, token) = p.served.call_one(&s, &mut ws, &p.id).await;

    let idle = p.served.root.join("sources/idle.yaml");
    std::fs::write(&idle, source("spare", &[RECORDS, TRIGGER])).unwrap();
    p.fired_at(MONDAY).await;
    p.resume("idle", MONDAY);

    let before = project_tree(&p.served.root);
    let r = p.served.apply(&s, &p.id, &with_token(&token)).await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(code(&r), "confirm-token-invalid");
    assert_eq!(project_tree(&p.served.root), before, "nothing written");
    assert_eq!(p.state("idle"), "active");

    let (issued, token) = p.served.call_one(&s, &mut ws, &p.id).await;
    let words = issued.preview.expect("the import's preview").words;
    assert!(
        words.contains(
            "2 Source(s) outside the import whose owner seat or table it brings: idle, owned;"
        ),
        "{words}"
    );
    let r = p.served.apply(&s, &p.id, &with_token(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(p.state("idle"), "paused:owner");
    assert_eq!(p.state("owned"), "paused:owner");
}
