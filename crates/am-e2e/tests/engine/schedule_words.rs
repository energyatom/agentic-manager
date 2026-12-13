//! Epic 4 story 1, schedule words (ticket verify (3); plan matrix row
//! "Words table"; R1, R17; ux EXPERIENCE.md "Schedule picker"): the core
//! reads every supported cron shape back in hand-written words, with the
//! catch-up phrase for once, skip and all, joined by " · ". The words read
//! the cron's own fields, which are in the trigger's timezone (the
//! company's unless the trigger names one), so a non-UTC zone changes the
//! next fire, never the words. A cron the words do not cover is shown as
//! its raw text, never guessed. No new dependency: am-engine's and
//! am-domain's dependency lists are the ones before this story.
//!
//! API: `am_engine::schedule_words::describe(cron: &str, catch_up: CatchUp)
//! -> String`, and the rig's (`support/schedule.rs`). Written before the
//! words exist (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

use am_engine::schedule_words::describe;
use am_engine::scheduler::{CatchUp, ScheduleSpec};
use am_testkit::FakeClock;
use schedule::*;

const ONCE: &str = "if the Mac was asleep, run once on wake";
const SKIP: &str = "if the Mac was asleep, skip what was missed";
const ALL: &str = "if the Mac was asleep, run the newest 10 missed times on wake";

/// Every supported shape: (cron, its words before the catch-up phrase).
const SHAPES: [(&str, &str); 13] = [
    ("* * * * *", "Every minute"),
    ("*/15 * * * *", "Every 15 minutes"),
    ("*/5 * * * *", "Every 5 minutes"),
    ("5 * * * *", "Every hour at :05"),
    ("0 * * * *", "Every hour at :00"),
    ("0 8 * * *", "Every day at 08:00"),
    ("30 17 * * *", "Every day at 17:30"),
    ("0 8 * * 2", "Every Tuesday at 08:00"),
    ("0 8 * * 0", "Every Sunday at 08:00"),
    ("30 9 * * 1-5", "Every Monday to Friday at 09:30"),
    (
        "0 17 * * 1,3,5",
        "Every Monday, Wednesday and Friday at 17:00",
    ),
    ("0 6 1 * *", "Every month on day 1 at 06:00"),
    ("0 7 25 12 *", "Every year on 25 December at 07:00"),
];

/// Shapes the words do not cover: shown as the raw cron text.
const RAW: [&str; 14] = [
    "15,45 9 * * *",
    "0 9-17/2 * * 1-5",
    "0 9 1-7 * 1",
    "0 9 * 1-6 *",
    "0 0 L * *",
    "61 * * * *",
    // Review (2026-12-12): a weekday named twice (7 is Sunday, as 0 is) or a
    // range from a day to itself has no words.
    "0 9 * * 0-7",
    "0 9 * * 1,3,1",
    "0 9 * * 0,7",
    // Review (2026-12-12): a day that month never has, and a minute step
    // that does not divide the hour.
    "0 9 31 2 *",
    "0 9 30 2 *",
    "0 9 31 4 *",
    "*/7 * * * *",
    "*/45 * * * *",
];

/// Verify (3): every shape × once, skip and all reads back exactly.
#[test]
fn every_supported_cron_shape_reads_back_in_words_with_each_catch_up_phrase() {
    for (cron, words) in SHAPES {
        for (policy, phrase) in [
            (CatchUp::Once, ONCE),
            (CatchUp::Skip, SKIP),
            (CatchUp::All, ALL),
        ] {
            assert_eq!(
                describe(cron, policy),
                format!("{words} · {phrase}"),
                "`{cron}` with {policy:?}"
            );
        }
    }
}

/// An unsupported cron is its raw text, whatever the catch-up policy:
/// never a guess.
#[test]
fn an_unsupported_cron_shows_its_raw_cron_text() {
    for cron in RAW {
        for policy in [CatchUp::Once, CatchUp::Skip, CatchUp::All] {
            assert_eq!(describe(cron, policy), cron, "{policy:?}");
        }
    }
}

/// The tracer's words, as the plan's matrix spells them.
#[test]
fn the_tracer_reads_every_tuesday_at_eight_run_once_on_wake() {
    assert_eq!(describe(TUESDAY_8, CatchUp::Once), TUESDAY_WORDS);
}

/// A trigger in Asia/Kolkata: the list's words are the cron's own (08:00),
/// its next fire is 08:00 there (02:30 UTC), not 08:00 UTC.
#[tokio::test]
async fn a_non_utc_zone_keeps_the_words_and_moves_the_next_fire() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![ScheduleSpec {
        timezone: "Asia/Kolkata".into(),
        ..spec(WF, 0, TUESDAY_8)
    }]);
    let mut l = schedule_loop(&s.store, &clock, FakeDriver::new(&s.db), &config);
    tick(&mut l).await;
    let e = entry(&s.db, WF, 0);
    assert_eq!(e.words, TUESDAY_WORDS);
    assert_eq!(e.timezone, "Asia/Kolkata");
    assert_eq!(e.next_fire.as_deref(), Some("2026-12-15T02:30:00.000Z"));
}

/// The names under `[dependencies]` (and target-specific dependency
/// tables) of a crate's manifest.
fn dependencies(krate: &str) -> Vec<String> {
    let path = format!("{}/../{krate}/Cargo.toml", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap();
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line.ends_with("dependencies]") && !line.contains("dev-dependencies");
            continue;
        }
        if inside && !line.is_empty() && !line.starts_with('#') {
            out.push(line.split(['.', '=', ' ']).next().unwrap().to_string());
        }
    }
    out.sort();
    out
}

/// Verify (3), `cargo tree` unchanged for the words and the loop: the
/// crates they live in depend on what they did before this story (the
/// words are hand-written; croner, jiff and jiff-croner were there).
#[test]
fn the_words_and_the_loop_add_no_dependency() {
    assert_eq!(
        dependencies("am-engine"),
        [
            "am-domain",
            "am-store",
            "croner",
            "futures-util",
            "jiff",
            "jiff-croner",
            "jsonschema",
            "serde_json",
            "thiserror",
            "tokio",
            "tokio-util",
            "tracing",
            "uuid",
        ]
    );
    assert_eq!(
        dependencies("am-domain"),
        ["jiff", "serde", "thiserror", "uuid"]
    );
}
