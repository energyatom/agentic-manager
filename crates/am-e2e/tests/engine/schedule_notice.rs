//! Epic 4 story 1, Q8 addendum (owner, 2026-12-12; ticket verify (11);
//! AD-10, AD-18, AD-28): a notice, not tied to a run, when a config that
//! does not load pauses schedules. One notice per pause event (a sync that
//! moves at least one trigger row into `paused:invalid-config`); later
//! invalid ticks, an invalid config with no rows, and invalid-again with
//! rows already paused raise none. The loader's finding is stored as
//! untrusted data (never an Instruction). Only a person dismisses a notice,
//! once; only a System actor raises one; both are audited.
//!
//! API pinned here (tester, 2026-12-12; build exactly these names):
//!
//! ```text
//! am_engine::scheduler:
//!   enum ScheduleConfig { Valid(Vec<ScheduleSpec>), Invalid(Vec<ConfigProblem>) }
//!   struct ConfigProblem { file: String, message: String }       // Debug, Clone, PartialEq, Eq
//!   the loop raises the notice as `System(scheduler)` through `WriteCommand::RaiseNotice`
//! am_store:
//!   struct NewNotice { id: String /* UUIDv7 */, kind: String /* "config_invalid" */,
//!                      title: String, body: String, detail: am_domain::UntrustedData }
//!   WriteCommand::RaiseNotice { notice: NewNotice }    // System actors only; audit `notice.raised`
//!   WriteCommand::DismissNotice { notice_id: String }  // Actor::Human only, once; audit `notice.dismissed`
//!   struct NoticeRow { id, kind, title, body: String, detail: am_domain::UntrustedData
//!                      /* labelled `notice:<id>` */, created_at: String,
//!                      status: String /* "open" | "dismissed" */,
//!                      dismissed_by: Option<String> /* the Actor as JSON */,
//!                      dismissed_at: Option<String> }        // Debug, Clone, PartialEq
//!   Reader::open_notices(&self) -> Result<Vec<NoticeRow>, StoreError>   // newest first
//!   Reader::notice(&self, id: &str) -> Result<Option<NoticeRow>, StoreError>
//!   migration 0032_notices.sql (additive)
//! ```
//!
//! FakeClock only. Written before the notice exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

use am_domain::{Actor, UntrustedData};
use am_engine::scheduler::ScheduleLoop;
use am_store::{NewNotice, NoticeRow, Reader, WriteCommand};
use am_testkit::FakeClock;
use schedule::*;
use support::*;

const OTHER: &str = "wf-other";
const FILE: &str = "workflows/wf.yaml";
const FINDING: &str = "unknown seat 'nobody-here'";

/// Two synced triggers (one resumed, one paused for the owner), then a
/// config that does not load, ticked once: the loop and its config.
async fn paused_by_a_broken_config(s: &Shared) -> (ScheduleLoop, Config) {
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8), spec(OTHER, 0, TUESDAY_8)]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    resume_trigger(&s.store, &entry(&s.db, WF, 0).id, MONDAY);
    config.set(invalid(FILE, FINDING));
    tick(&mut l).await;
    (l, config)
}

fn open_notices(s: &Shared) -> Vec<NoticeRow> {
    Reader::open(&s.db).unwrap().open_notices().unwrap()
}

/// Type-level (AD-10): the stored detail is `UntrustedData`, read for a
/// person only through `person_words`.
fn detail_words(detail: &UntrustedData) -> String {
    am_store::person_words(detail).to_string()
}

/// The pause event raises exactly one notice: kind `config_invalid`, a
/// UUIDv7 id, words that say why and what to do with commands that exist,
/// the finding as untrusted detail, audited as the scheduler.
#[tokio::test]
async fn the_pause_event_raises_exactly_one_notice_with_its_words_and_untrusted_detail() {
    let s = shared();
    let (_l, _config) = paused_by_a_broken_config(&s).await;
    assert!(
        schedule_entries(&s.db)
            .iter()
            .all(|e| e.state == "paused:invalid-config")
    );

    let notices = open_notices(&s);
    assert_eq!(notices.len(), 1, "{notices:#?}");
    let n = &notices[0];
    assert_eq!(uuid::Uuid::parse_str(&n.id).unwrap().get_version_num(), 7);
    assert_eq!(n.kind, "config_invalid");
    assert_eq!(n.status, "open");
    assert!(n.dismissed_by.is_none() && n.dismissed_at.is_none());
    let title = n.title.to_lowercase();
    for w in ["schedules", "paused", "config", "does not load"] {
        assert!(title.contains(w), "title names {w:?}: {}", n.title);
    }
    // Story 4.3 (DR-323): the real project folder, not a placeholder.
    let validate = format!("agentic validate {PROJECT_FOLDER}");
    for w in [
        "2 schedules",
        validate.as_str(),
        "agentic schedules list",
        "stay paused",
        "resume",
    ] {
        assert!(n.body.contains(w), "body names {w:?}: {}", n.body);
    }
    assert!(
        !n.body.contains("<project folder>"),
        "DR-323: no placeholder: {}",
        n.body
    );
    assert!(
        !n.body.contains("schedules resume"),
        "only commands that exist are named: {}",
        n.body
    );
    assert_eq!(n.detail.label(), format!("notice:{}", n.id));
    let detail = detail_words(&n.detail);
    assert!(
        detail.contains(FILE) && detail.contains(FINDING),
        "{detail}"
    );
    assert!(
        !n.body.contains(FINDING),
        "the finding is only in the detail"
    );

    let raised = journal(&s.db).entries("notice.raised");
    assert_eq!(raised.len(), 1, "{raised:#?}");
    assert_eq!(raised[0]["target"], n.id.as_str());
    assert_eq!(raised[0]["actor"], scheduler_json());
}

/// A second tick with the config still invalid (even with other words)
/// changes no row and raises nothing.
#[tokio::test]
async fn later_invalid_ticks_raise_no_second_notice() {
    let s = shared();
    let (mut l, config) = paused_by_a_broken_config(&s).await;
    tick(&mut l).await;
    config.set(invalid("company.yaml", "the file does not parse"));
    tick(&mut l).await;
    assert_eq!(open_notices(&s).len(), 1);
    assert_eq!(journal(&s.db).entries("notice.raised").len(), 1);
}

/// Valid again (the rows stay paused, fail closed), then invalid again:
/// no row moves into `paused:invalid-config`, so no second notice.
#[tokio::test]
async fn valid_then_invalid_again_with_rows_already_paused_raises_none() {
    let s = shared();
    let (mut l, config) = paused_by_a_broken_config(&s).await;
    config.set_valid(vec![spec(WF, 0, TUESDAY_8), spec(OTHER, 0, TUESDAY_8)]);
    tick(&mut l).await;
    assert!(
        schedule_entries(&s.db)
            .iter()
            .all(|e| e.state == "paused:invalid-config"),
        "still paused after the fix"
    );
    config.set(invalid(FILE, FINDING));
    tick(&mut l).await;
    assert_eq!(open_notices(&s).len(), 1);
    assert_eq!(journal(&s.db).entries("notice.raised").len(), 1);
}

/// No rows at all: an invalid config pauses nothing and raises nothing,
/// on the first tick and after a valid config with no schedules.
#[tokio::test]
async fn no_rows_means_no_pause_and_no_notice() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![]);
    config.set(invalid(FILE, FINDING));
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    config.set_valid(vec![]);
    tick(&mut l).await;
    config.set(invalid(FILE, FINDING));
    tick(&mut l).await;
    assert!(schedule_entries(&s.db).is_empty());
    assert!(open_notices(&s).is_empty());
    assert!(journal(&s.db).entries("notice.raised").is_empty());
}

/// Only a person dismisses: the scheduler, the engine, a seat and the
/// Assistant are refused with nothing written; the owner's dismiss is
/// taken once and audited; a second dismiss is refused, nothing written.
#[tokio::test]
async fn only_a_person_dismisses_a_notice_and_only_once() {
    let s = shared();
    let _ = paused_by_a_broken_config(&s).await;
    let id = open_notices(&s)[0].id.clone();
    let row = Reader::open(&s.db).unwrap().notice(&id).unwrap().unwrap();
    let before = journal(&s.db).audit;
    let dismiss = || WriteCommand::DismissNotice {
        notice_id: id.clone(),
    };
    for actor in [
        scheduler(),
        engine(),
        Actor::Seat {
            seat: "seat-a".into(),
            run: uuid::Uuid::now_v7(),
            step: "work".into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
    ] {
        let refused = s.store.writer().exec(actor.clone(), dismiss());
        assert!(refused.is_err(), "{actor:?} dismissed a notice");
    }
    assert_eq!(
        Reader::open(&s.db).unwrap().notice(&id).unwrap().unwrap(),
        row
    );
    assert_eq!(journal(&s.db).audit, before, "nothing was written");

    s.store
        .writer()
        .exec(owner(), dismiss())
        .expect("the owner dismisses the notice");
    let done = Reader::open(&s.db).unwrap().notice(&id).unwrap().unwrap();
    assert_eq!(done.status, "dismissed");
    assert!(done.dismissed_at.is_some());
    let by: Actor = serde_json::from_str(done.dismissed_by.as_deref().unwrap()).unwrap();
    assert_eq!(by, owner());
    assert!(open_notices(&s).is_empty());
    let entries = journal(&s.db).entries("notice.dismissed");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["target"], id.as_str());

    let after = journal(&s.db).audit;
    assert!(
        s.store.writer().exec(owner(), dismiss()).is_err(),
        "a dismissed notice is never dismissed again"
    );
    assert_eq!(journal(&s.db).audit, after, "nothing was written");
    assert_eq!(
        Reader::open(&s.db).unwrap().notice(&id).unwrap().unwrap(),
        done
    );
}

/// Only a System actor raises a notice: a person, a seat and the
/// Assistant are refused with nothing written.
#[tokio::test]
async fn only_a_system_actor_raises_a_notice() {
    let s = shared();
    let before = journal(&s.db).audit;
    let id = uuid::Uuid::now_v7().to_string();
    let notice = || NewNotice {
        id: id.clone(),
        kind: "config_invalid".into(),
        title: "title".into(),
        body: "body".into(),
        detail: UntrustedData::text(format!("notice:{id}"), FINDING),
    };
    for actor in [
        owner(),
        Actor::Seat {
            seat: "seat-a".into(),
            run: uuid::Uuid::now_v7(),
            step: "work".into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
    ] {
        let refused = s.store.writer().exec(
            actor.clone(),
            WriteCommand::RaiseNotice { notice: notice() },
        );
        assert!(refused.is_err(), "{actor:?} raised a notice");
    }
    assert!(open_notices(&s).is_empty());
    assert_eq!(journal(&s.db).audit, before, "nothing was written");

    s.store
        .writer()
        .exec(engine(), WriteCommand::RaiseNotice { notice: notice() })
        .expect("the engine raises a notice");
    assert_eq!(open_notices(&s).len(), 1);
}

/// Owner answer (2): a schedule whose timing cannot be worked out, in a
/// config that otherwise loads, is paused with its own notice: kind
/// `schedule_invalid`, naming the schedule (its workflow and trigger) and
/// the problem; the cron and the zone (config text) only in the untrusted
/// detail; one notice per pause event (a later tick raises none); the
/// other schedule is untouched; raised as the scheduler, in one
/// transaction with the pause.
#[tokio::test]
async fn a_schedule_whose_timing_cannot_be_worked_out_gets_its_own_notice() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let mut bad = spec(OTHER, 1, TUESDAY_8);
    bad.timezone = "Nowhere/Never".into();
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8), bad]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;

    assert_eq!(entry(&s.db, OTHER, 1).state, "paused:invalid-config");
    assert_eq!(entry(&s.db, WF, 0).state, "paused:owner");
    let notices = open_notices(&s);
    assert_eq!(notices.len(), 1, "{notices:#?}");
    let n = &notices[0];
    assert_eq!(n.kind, "schedule_invalid");
    let words = format!("{}\n{}", n.title, n.body);
    for w in [
        OTHER,
        "trigger 1",
        "timing",
        "paused",
        "agentic schedules list",
        "resume",
    ] {
        assert!(words.contains(w), "names {w:?}: {words}");
    }
    assert!(!words.contains("schedules resume"), "{words}");
    // Story 4.3 (DR-323): the real project folder, not a placeholder.
    assert!(
        words.contains(&format!("agentic validate {PROJECT_FOLDER}")),
        "{words}"
    );
    assert!(!words.contains("<project folder>"), "{words}");
    assert!(
        !words.contains("Nowhere/Never"),
        "config text only in the detail: {words}"
    );
    assert_eq!(n.detail.label(), format!("notice:{}", n.id));
    assert!(detail_words(&n.detail).contains("Nowhere/Never"));
    let raised = journal(&s.db).entries("notice.raised");
    assert_eq!(raised.len(), 1);
    assert_eq!(raised[0]["actor"], scheduler_json());

    tick(&mut l).await;
    assert_eq!(open_notices(&s).len(), 1, "one notice per pause event");
}
