//! Story 4.32 (4.7b) trust test (owner, 2026-12-14, PR 184): `agentic
//! sources load <id> --retry-held` retries the files held after the parser
//! failed to start on them three times.
//!
//! - It runs only in an interactive terminal: piped, it is refused and
//!   nothing is released.
//! - It is never accepted over the API: `POST
//!   /api/v1/sources/{id}/retry-held` is refused with the CLI token and with
//!   a browser session alike, naming the terminal command, and releases
//!   nothing.
//! - On a terminal, it releases each held file as the person (audited) and
//!   loads: a released file gets three more starts, then is held again.
//!   Story 4.7's count is kept as it was (3, never reset or deleted): a
//!   release is its own write that the claim honours.
//!
//! No network beyond 127.0.0.1, no model. Written before the flag exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

#[path = "support/server.rs"]
mod server;

use std::path::Path;
use std::sync::Arc;

use am_app::extract::IsolatedCommand;
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use drop_rig::{Env, Ran};
use server::{Rig, TOKEN_HEADER, any_envelope};

const SOURCE: &str = "drops";
const NAME: &str = "stubborn.txt";
const BYTES: &[u8] = b"the parser never starts on me\n";

/// A child that counts its starts in `count` and is killed before it
/// begins on the file (a start failure).
fn counted_kill(env: &Env, count: &Path) -> IsolatedCommand {
    IsolatedCommand::for_tests(
        "/bin/sh".into(),
        vec![
            "-c".into(),
            format!("echo x >> '{}'; kill -KILL $$", count.display()).into(),
        ],
        env.helper.clone(),
    )
    .unwrap()
}

fn starts(count: &Path) -> usize {
    std::fs::read_to_string(count).map_or(0, |s| s.lines().count())
}

/// `agentic sources load drops [--retry-held]` with `extract` on `term`.
async fn load(env: &Env, retry: bool, extract: IsolatedCommand, term: FakeTerminal) -> Ran {
    let mut argv: Vec<String> = vec!["load".into(), SOURCE.into()];
    if retry {
        argv.push("--retry-held".into());
    }
    argv.push("--project".into());
    argv.push(env.root.to_string_lossy().into_owned());
    let ctx = am_app::sources::SourcesContext {
        places: env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new(drop_rig::HOST)),
        terminal: Box::new(term),
        extract: Ok(extract),
        egress: drop_rig::no_network(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::sources::sources(&argv, ctx, &mut out, &mut err).await;
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// The file held: three start failures.
async fn held(env: &Env, count: &Path) {
    env.put(SOURCE, NAME, BYTES);
    for _ in 0..3 {
        let ran = load(env, false, counted_kill(env, count), FakeTerminal::new()).await;
        assert_eq!(ran.code, 1, "{}", ran.all());
    }
    assert_eq!(starts(count), 3);
    let again = load(env, false, counted_kill(env, count), FakeTerminal::new()).await;
    assert!(
        again.out.contains("failed to start 3 times"),
        "{}",
        again.all()
    );
    assert_eq!(starts(count), 3, "a held file is not started");
}

/// Story 4.7's count of the file, read raw.
fn base_count(env: &Env) -> i64 {
    let db = rusqlite::Connection::open(env.layout.state_db()).unwrap();
    db.query_row(
        "SELECT failures FROM start_failures WHERE source_id = ?1",
        [SOURCE],
        |r| r.get(0),
    )
    .unwrap()
}

fn audited(env: &Env, action: &str) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    env.reader().export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|e| e["action"] == action)
        .collect()
}

#[tokio::test]
async fn retry_held_is_refused_unless_on_an_interactive_terminal() {
    let env = Env::confirmed();
    let count = env.dir.path().join("starts");
    held(&env, &count).await;
    let ran = load(
        &env,
        true,
        counted_kill(&env, &count),
        FakeTerminal::piped(),
    )
    .await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(ran.err.contains("interactive terminal"), "{}", ran.all());
    assert_eq!(starts(&count), 3, "nothing was started");
    assert!(audited(&env, "load.held_released").is_empty());
    assert_eq!(env.reader().held_files(SOURCE).unwrap().len(), 1);
}

#[tokio::test]
async fn retry_held_is_never_accepted_over_the_api() {
    let rig = Rig::with_project().await;
    let path = format!("/api/v1/sources/{SOURCE}/retry-held");
    let by_token = rig
        .send("POST", &path, &[(TOKEN_HEADER, rig.token())], "{}")
        .await;
    assert!((400..500).contains(&by_token.status), "{}", by_token.text());
    any_envelope(&by_token, by_token.status);
    assert!(
        by_token.body.contains("agentic sources load"),
        "{}",
        by_token.body
    );
    assert!(by_token.body.contains("--retry-held"), "{}", by_token.body);
    let s = rig.sign_in().await;
    let mut h = s.auth();
    h.push(("Origin", rig.origin()));
    let by_session = rig.send("POST", &path, &h, "{}").await;
    assert!(
        (400..500).contains(&by_session.status),
        "{}",
        by_session.text()
    );
    assert!(
        by_session.body.contains("--retry-held"),
        "{}",
        by_session.body
    );
}

#[tokio::test]
async fn a_released_file_gets_three_more_starts_and_the_count_is_kept() {
    let env = Env::confirmed();
    let count = env.dir.path().join("starts");
    held(&env, &count).await;

    let ran = load(&env, true, counted_kill(&env, &count), FakeTerminal::new()).await;
    assert!(ran.out.contains("released"), "{}", ran.all());
    assert_eq!(starts(&count), 4, "the release's load starts it once");
    let released = audited(&env, "load.held_released");
    assert_eq!(released.len(), 1, "{released:?}");
    assert_eq!(released[0]["actor"]["kind"], "human", "{}", released[0]);
    // The 4.7 count is untouched: still 3, never reset or deleted.
    assert_eq!(base_count(&env), 3);

    for _ in 0..2 {
        load(&env, false, counted_kill(&env, &count), FakeTerminal::new()).await;
    }
    assert_eq!(starts(&count), 6, "three more starts");
    let after = load(&env, false, counted_kill(&env, &count), FakeTerminal::new()).await;
    assert!(after.out.contains("failed to start"), "{}", after.all());
    assert_eq!(starts(&count), 6, "held again after the three");
    assert_eq!(base_count(&env), 3);

    // Released again, with a parser that starts: the file loads.
    let ok = load(
        &env,
        true,
        drop_rig::isolated(&env.helper),
        FakeTerminal::new(),
    )
    .await;
    assert_eq!(ok.code, 0, "{}", ok.all());
    assert_eq!(env.records(SOURCE).len(), 1, "{}", ok.all());
    assert_eq!(audited(&env, "load.held_released").len(), 2);
}

/// With nothing held, `--retry-held` releases nothing and says so (and
/// still loads).
#[tokio::test]
async fn retry_held_with_nothing_held_says_so() {
    let env = Env::confirmed();
    env.put(SOURCE, "fine.txt", b"fine\n");
    let ran = load(
        &env,
        true,
        drop_rig::isolated(&env.helper),
        FakeTerminal::new(),
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.out.contains("no held file"), "{}", ran.all());
    assert!(audited(&env, "load.held_released").is_empty());
}
