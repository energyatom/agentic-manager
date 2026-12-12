//! Story 4.25 (AD-19 *Per-call limit*): each model call of a step attempt
//! ends at its Account's limit or at the step's wall clock, whichever is
//! first (a tie is the step's), and the words name which and how long.
//!
//! The API these tests pin:
//!
//! ```text
//! RunPlan { .., call_limits: BTreeMap<String /* Account id */, Duration> }
//!     // an Account not in it: 180 s
//! run-log line: "<link> timed out at this Account's call limit of 10 minutes; used fallback <to>."
//! run-log line: "<link> was cut off at the step's wall_clock cap of 10m (limits.wall_clock)."
//! audit: one `model_call.cut_off` entry per call a limit ended, `words` naming it
//! ```
//!
//! Paused tokio time, a scripted provider, no network. Written before the
//! limits exist.
#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use am_engine::run::{RunOutcome, RunPlan, StepPlan, run_plan};
use common::*;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

fn limited(steps: Vec<StepPlan>, limits: &[(&str, u64)]) -> RunPlan {
    RunPlan {
        call_limits: limits
            .iter()
            .map(|(id, s)| (id.to_string(), secs(*s)))
            .collect::<BTreeMap<_, _>>(),
        ..plan(steps, limits_with(Zero))
    }
}

async fn run(p: &Project, plan: &RunPlan) -> RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

/// No timeout path says a bare "timed out": every use names its limit.
fn no_bare_timeout(text: &str) {
    for (at, _) in text.match_indices("timed out") {
        assert!(
            text[at..].starts_with("timed out at this Account's call limit of "),
            "a bare \"timed out\": {text}"
        );
    }
}

fn cut_entries(j: &Journal) -> Vec<String> {
    j.audit_lines("model_call.cut_off")
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// A local Account's call runs past 180 s and ends at its limit; the cloud
/// fallback then ends at 180 s; run log, Failure item and audit name each.
#[tokio::test(start_paused = true)]
async fn each_link_ends_at_its_own_accounts_limit_and_says_so() {
    let p = project();
    let zero = Scripted::new("local-ollama", vec![Act::Hang]);
    let one = Scripted::new("cloud-a", vec![Act::Hang]);
    let plan = limited(
        vec![wall(
            step(&zero, vec![link(&one, "model-1", "Link One", local())]),
            secs(1800),
        )],
        &[("local-ollama", 600)],
    );
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let switched = one.starts(t0)[0];
    assert!(
        switched >= secs(600) && switched < secs(601),
        "the local limit: {switched:?}"
    );
    let ended = t0.elapsed();
    assert!(
        ended >= secs(780) && ended < secs(790),
        "then 180 s for the cloud link: {ended:?}"
    );
    let j = journal(&p.db, &outcome.run_id);
    assert_eq!(
        j.calls[0].left_words.as_ref().map(am_store::person_words),
        Some(
            "Link Zero timed out at this Account's call limit of 10 minutes; used fallback Link One."
        )
    );
    assert_eq!(
        j.calls[1].left_words.as_ref().map(am_store::person_words),
        Some("Link One timed out at this Account's call limit of 3 minutes; no fallback was left.")
    );
    let body = &j.failure().body.words();
    assert!(
        body.contains("Link Zero timed out at this Account's call limit of 10 minutes")
            && body.contains("Link One timed out at this Account's call limit of 3 minutes"),
        "{body}"
    );
    no_bare_timeout(body);
    let switch = switches(&p.db);
    assert_eq!(switch.len(), 1);
    assert_eq!(
        switch[0]["words"],
        "timed out at this Account's call limit of 10 minutes"
    );
    let cut = cut_entries(&j);
    assert_eq!(cut.len(), 2, "{cut:#?}");
    assert!(cut[0].contains("call limit of 10 minutes"), "{cut:#?}");
    assert!(cut[1].contains("call limit of 3 minutes"), "{cut:#?}");
    cut.iter().for_each(|l| no_bare_timeout(l));
    assert_settled_once(&p.db, &outcome.run_id);
}

#[tokio::test(start_paused = true)]
async fn a_set_limit_ends_the_call_at_it() {
    for (limit, words) in [(1200, "20 minutes"), (30, "30 seconds"), (90, "90 seconds")] {
        let p = project();
        let zero = Scripted::new("local-ollama", vec![Act::Hang]);
        let plan = limited(
            vec![wall(step(&zero, vec![]), secs(1800))],
            &[("local-ollama", limit)],
        );
        let t0 = Instant::now();

        let outcome = run(&p, &plan).await;

        let ended = t0.elapsed();
        assert!(
            ended >= secs(limit) && ended < secs(limit + 6),
            "{limit}: {ended:?}"
        );
        let j = journal(&p.db, &outcome.run_id);
        assert!(
            j.failure().body.words().contains(&format!(
                "timed out at this Account's call limit of {words}"
            )),
            "{}",
            j.failure().body.words()
        );
    }
}

/// Both defaults (and the cloud tie at 180 s, and a shorter step): the
/// step's own limit ends the call and is the one named; no switch.
#[tokio::test(start_paused = true)]
async fn the_steps_wall_clock_wins_a_tie_and_a_shorter_clock() {
    for (account, wall_s, limit, shown) in [
        ("local-ollama", 600, Some(600), "10m"),
        ("local-ollama", 300, Some(1200), "5m"),
        ("cloud-a", 180, None, "3m"),
    ] {
        let p = project();
        let zero = Scripted::new(account, vec![Act::Hang]);
        let one = Scripted::new("cloud-b", vec![ok("never")]);
        let limits: Vec<(&str, u64)> = limit.map(|l| (account, l)).into_iter().collect();
        let plan = limited(
            vec![wall(
                step(&zero, vec![link(&one, "model-1", "Link One", local())]),
                secs(wall_s),
            )],
            &limits,
        );
        let t0 = Instant::now();

        let outcome = run(&p, &plan).await;

        let ended = t0.elapsed();
        assert!(
            ended >= secs(wall_s) && ended < secs(wall_s + 6),
            "{account} {wall_s}: {ended:?}"
        );
        assert_eq!(one.calls(), 0, "no switch at the wall clock");
        let j = journal(&p.db, &outcome.run_id);
        let named = format!("wall_clock cap of {shown} (limits.wall_clock)");
        assert!(
            j.failure().body.words().contains(&named),
            "{}",
            j.failure().body.words()
        );
        assert!(
            !j.failure().body.words().contains("call limit"),
            "{}",
            j.failure().body.words()
        );
        assert_eq!(
            j.calls[0]
                .left_words
                .as_ref()
                .map(|w| am_store::person_words(w).to_string()),
            Some(format!("Link Zero was cut off at the step's {named}."))
        );
        let cut = cut_entries(&j);
        assert_eq!(cut.len(), 1, "{cut:#?}");
        assert!(cut[0].contains(&named), "{cut:#?}");
        no_bare_timeout(&cut[0]);
        assert_settled_once(&p.db, &outcome.run_id);
    }
}

/// A call that answers inside its limit, past 180 s, succeeds and writes no
/// cut entry.
#[tokio::test(start_paused = true)]
async fn a_local_call_past_three_minutes_succeeds() {
    let p = project();
    let zero = Scripted::new("local-ollama", vec![after(secs(420), ok("done"))]);
    let plan = limited(vec![step(&zero, vec![])], &[("local-ollama", 600)]);

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    assert!(cut_entries(&j).is_empty());
    assert_eq!(j.calls[0].left_words, None);
}
