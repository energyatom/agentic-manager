//! Story 4.7 (4.7a) trust test (AD-13, AD-30; story 4.16's isolation
//! check): every extractor a load uses is built from the isolated command
//! through `checked_for(<drop folder>)`. A drop folder under the helper's
//! own folder (which the App Sandbox lets the helper read) is refused with
//! the Doctor sentence, and so is a load whose isolated command could not
//! be made (the self-test failed): each file that needs parsing stays in
//! the drop folder with a Failure item in those words, nothing parsed. A
//! file stored as a file record needs no parser and still loads. The API
//! is pinned in `connectors_cleanup.rs`.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use am_app::extract::PAUSED;
use drop_rig::Env;

/// The extract child copied into `<dir>/helper/`, and a home inside that
/// folder: the project's runtime folder, drop folders included, lies under
/// the helper's folder.
fn env_under_the_helper() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let helper_dir = dir.path().join("helper");
    std::fs::create_dir_all(&helper_dir).unwrap();
    let helper = helper_dir.join("agentic-extract");
    std::fs::write(&helper, std::fs::read(drop_rig::child()).unwrap()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let home = helper_dir.join("home");
    let helper = helper.canonicalize().unwrap();
    Env::confirmed_with_home(dir, home, helper)
}

#[tokio::test]
async fn a_drop_folder_under_the_helpers_folder_is_refused_with_the_doctor_sentence() {
    let env = env_under_the_helper();
    env.put("drops", "notes.txt", b"must not be parsed\n");
    env.put("drops", "picture.png", &drop_rig::png("under"));
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    let records = env.records("drops");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(
        records[0].file_name, "picture.png",
        "a file record needs no parser"
    );
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["notes.txt"]);
    let items = env.items(&ran.run_id());
    assert_eq!(items.len(), 1, "{items:?}");
    let words = items[0].body.words();
    assert!(words.contains("notes.txt"), "{words}");
    assert!(words.contains(PAUSED), "{words}");
    let claims = env.reader().processed_files("drops").unwrap();
    let notes = claims.iter().find(|c| c.file_name == "notes.txt").unwrap();
    assert_eq!(notes.state, "failed");
}

#[tokio::test]
async fn a_failed_self_test_leaves_each_file_to_parse_with_the_doctor_sentence() {
    let env = Env::confirmed();
    env.put("drops", "notes.txt", b"must not be parsed\n");
    let ran = env
        .load_with(
            "drops",
            Err(format!("{PAUSED} (the self-test failed)")),
            am_testkit::FakeTerminal::new(),
        )
        .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(env.records("drops").is_empty());
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["notes.txt"]);
    let items = env.items(&ran.run_id());
    assert!(items[0].body.words().contains(PAUSED), "{items:?}");
    // Review round 1: the cause was outside the file, so once the parser
    // is isolated again the next load loads it.
    let again = env.load("drops").await;
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(env.records("drops").len(), 1);
    assert!(env.names(&env.drop_dir("drops")).is_empty());
}

#[tokio::test]
async fn a_drop_folder_outside_the_helpers_folder_is_parsed() {
    let env = Env::confirmed();
    env.put("drops", "notes.txt", b"parsed in the child\n");
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.records("drops").len(), 1);
}

/// The tests' extract command, run as `/bin/sh -c script` (tied to the
/// real helper's identity, which `checked_for` checks).
fn shell_child(env: &Env, script: &str) -> am_app::extract::IsolatedCommand {
    am_app::extract::IsolatedCommand::for_tests(
        "/bin/sh".into(),
        vec!["-c".into(), script.into()],
        env.helper.clone(),
    )
    .unwrap()
}

/// Owner, 2026-12-14 (PR 184, question 2): a parser that was killed before
/// it began on the file (it never read its input) is a start failure: the
/// file is not blamed, and the next load reads it. One killed after it
/// began on the file (it read the input and said so) is the file's: that
/// content is not parsed again as it is.
#[tokio::test]
async fn a_parser_killed_before_it_began_is_retried_and_one_killed_after_is_not() {
    let env = Env::confirmed();
    env.put("drops", "early.txt", b"killed before the parser began\n");
    let ran = env
        .load_with(
            "drops",
            Ok(shell_child(&env, "kill -KILL $$")),
            am_testkit::FakeTerminal::new(),
        )
        .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    let items = env.items(&ran.run_id());
    let words = items[0].body.words();
    assert!(words.contains("before it began"), "{words}");
    let again = env.load("drops").await;
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(env.records("drops").len(), 1);

    env.put("drops", "late.txt", b"killed after the parser began\n");
    let killed = env
        .load_with(
            "drops",
            Ok(shell_child(
                &env,
                "cat >/dev/null; printf '\\006'; kill -KILL $$",
            )),
            am_testkit::FakeTerminal::new(),
        )
        .await;
    assert_eq!(killed.code, 1, "{}", killed.all());
    let later = env.load("drops").await;
    assert_eq!(later.code, 0, "{}", later.all());
    assert!(later.out.contains("failed before"), "{}", later.all());
    assert_eq!(env.records("drops").len(), 1);
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["late.txt"]);
}

/// Owner, 2026-12-14 (PR 184, Q-A): a parser that fails to start is
/// retried, but after the third start failure on the same content the file
/// is no longer retried (it stays in the drop folder) and a Notice names
/// it: "parser failed to start 3 times".
#[tokio::test]
async fn a_parser_that_fails_to_start_three_times_is_not_retried_again() {
    let env = Env::confirmed();
    env.put("drops", "stubborn.txt", b"the parser never starts on me\n");
    for n in 1..=3 {
        let ran = env
            .load_with(
                "drops",
                Ok(shell_child(&env, "kill -KILL $$")),
                am_testkit::FakeTerminal::new(),
            )
            .await;
        assert_eq!(ran.code, 1, "start failure {n}: {}", ran.all());
        let raised = env
            .reader()
            .open_notices()
            .unwrap()
            .into_iter()
            .filter(|x| x.kind == "load_parser_not_started")
            .collect::<Vec<_>>();
        assert_eq!(raised.len(), usize::from(n == 3), "after {n}: {raised:?}");
    }
    let notices = env.reader().open_notices().unwrap();
    let notice = notices
        .iter()
        .find(|x| x.kind == "load_parser_not_started")
        .unwrap();
    let am_domain::UntrustedContent::Text(detail) = notice.detail.content() else {
        panic!("{notice:?}");
    };
    assert!(detail.contains("stubborn.txt"), "{detail}");
    assert!(
        detail.contains("parser failed to start 3 times"),
        "{detail}"
    );
    // PR 184 verify check: the reason and the file name only in the
    // untrusted detail; the body's words true in every case.
    let shown = format!("{} {}", notice.title, notice.body);
    assert!(!shown.contains("parser failed to start 3 times"), "{shown}");
    assert!(!shown.contains("stubborn.txt"), "{shown}");
    assert_eq!(notice.body, HELD_BODY);
    // The real parser would read it now, but the content is not retried.
    let later = env.load("drops").await;
    assert_eq!(later.code, 0, "{}", later.all());
    assert!(
        later.out.contains("parser failed to start 3 times"),
        "{}",
        later.all()
    );
    assert!(env.records("drops").is_empty());
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["stubborn.txt"]);
    // PR 184 review: the owner takes the file out and drops it again (the
    // same content, a new file), and the next load reads it.
    std::fs::remove_file(env.drop_dir("drops").join("stubborn.txt")).unwrap();
    env.put("drops", "stubborn.txt", b"the parser never starts on me\n");
    let redropped = env.load("drops").await;
    assert_eq!(redropped.code, 0, "{}", redropped.all());
    assert_eq!(env.records("drops").len(), 1, "{}", redropped.all());
}

/// The open `load_parser_not_started` notices.
fn held_notices(env: &Env) -> Vec<am_store::NoticeRow> {
    env.reader()
        .open_notices()
        .unwrap()
        .into_iter()
        .filter(|x| x.kind == "load_parser_not_started")
        .collect()
}

/// A child that counts its starts in `count` and is killed before its mark.
fn counted_kill(env: &Env, count: &std::path::Path) -> am_app::extract::IsolatedCommand {
    shell_child(
        env,
        &format!("echo x >> '{}'; kill -KILL $$", count.display()),
    )
}

fn starts(count: &std::path::Path) -> usize {
    std::fs::read_to_string(count).map_or(0, |s| s.lines().count())
}

/// PR 184 final review (finding 1): the count is per file, not per
/// content. Two files with the same bytes each get three tries, each is
/// held with its own notice, and later loads start the parser zero times
/// and raise nothing.
#[tokio::test]
async fn two_files_with_the_same_bytes_are_each_held_after_three_tries() {
    let env = Env::confirmed();
    let count = env.dir.path().join("starts");
    env.put("drops", "a.txt", b"one content in two files\n");
    env.put("drops", "b.txt", b"one content in two files\n");
    for _ in 0..5 {
        let ran = env
            .load_with(
                "drops",
                Ok(counted_kill(&env, &count)),
                am_testkit::FakeTerminal::new(),
            )
            .await;
        assert!(!ran.err.contains("refused"), "{}", ran.all());
    }
    assert_eq!(starts(&count), 6, "three starts for each file, then none");
    let notices = held_notices(&env);
    assert_eq!(notices.len(), 2, "{notices:?}");
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["a.txt", "b.txt"]);
    assert!(env.records("drops").is_empty());
}

/// PR 184 final review (finding 3): moving a held file out of the folder
/// and back (same volume: the same file) does not release it; a copy of it
/// put in the folder is another file, with its own three tries, its own
/// hold and its own notice.
#[tokio::test]
async fn a_moved_back_file_stays_held_and_a_copy_gets_its_own_tries() {
    let env = Env::confirmed();
    let count = env.dir.path().join("starts");
    let path = env.put("drops", "held.txt", b"held, then moved and copied\n");
    for _ in 0..3 {
        env.load_with(
            "drops",
            Ok(counted_kill(&env, &count)),
            am_testkit::FakeTerminal::new(),
        )
        .await;
    }
    assert_eq!(starts(&count), 3);
    let aside = env.dir.path().join("aside.txt");
    std::fs::rename(&path, &aside).unwrap();
    std::fs::rename(&aside, &path).unwrap();
    let moved = env.load("drops").await;
    assert_eq!(moved.code, 0, "{}", moved.all());
    assert!(
        moved.out.contains("parser failed to start 3 times"),
        "{}",
        moved.all()
    );
    assert!(env.records("drops").is_empty(), "the same file stays held");
    // A copy: a new file with the same bytes (the held one removed).
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    env.put("drops", "held.txt", &bytes);
    for _ in 0..4 {
        let ran = env
            .load_with(
                "drops",
                Ok(counted_kill(&env, &count)),
                am_testkit::FakeTerminal::new(),
            )
            .await;
        assert!(!ran.err.contains("refused"), "{}", ran.all());
        assert!(!ran.out.contains("could not be recorded"), "{}", ran.all());
    }
    assert_eq!(starts(&count), 6, "the copy had its own three tries");
    assert_eq!(held_notices(&env).len(), 2);
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["held.txt"]);
}

/// PR 184 final review (finding 5): a file whose mtime is outside what the
/// store keeps (before 1677; a hostile file can set one, and a future one
/// is never taken: "still being written") is held like any other, and
/// later loads skip it without a refused claim.
#[tokio::test]
async fn a_file_with_an_mtime_past_the_store_range_is_held_and_skipped_cleanly() {
    let env = Env::confirmed();
    let count = env.dir.path().join("starts");
    let path = env.put("drops", "future.txt", b"from the far future\n");
    let far = std::time::UNIX_EPOCH - std::time::Duration::from_secs(400 * 365 * 24 * 3600);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(far)
        .unwrap();
    for _ in 0..5 {
        let ran = env
            .load_with(
                "drops",
                Ok(counted_kill(&env, &count)),
                am_testkit::FakeTerminal::new(),
            )
            .await;
        assert!(!ran.err.contains("refused"), "{}", ran.all());
        assert!(!ran.out.contains("refused"), "{}", ran.all());
    }
    assert_eq!(starts(&count), 3);
    assert_eq!(held_notices(&env).len(), 1);
}

/// PR 184 review: a parser that could not be started at all (its program
/// missing: a fault of the Mac, never of the file) is retried on every
/// load and never counted towards the three start failures (restored
/// after the per-file count; a `launched: false` failure adds no count).
#[tokio::test]
async fn a_parser_that_cannot_be_spawned_is_never_counted() {
    let env = Env::confirmed();
    env.put(
        "drops",
        "waiting.txt",
        b"the parser cannot even be launched\n",
    );
    let missing = am_app::extract::IsolatedCommand::for_tests(
        env.helper.join("no-such-program"),
        Vec::new(),
        env.helper.clone(),
    )
    .unwrap();
    for n in 1..=4 {
        let ran = env
            .load_with(
                "drops",
                Ok(missing.clone()),
                am_testkit::FakeTerminal::new(),
            )
            .await;
        assert_eq!(ran.code, 1, "spawn failure {n}: {}", ran.all());
    }
    assert!(
        !env.reader()
            .open_notices()
            .unwrap()
            .iter()
            .any(|x| x.kind == "load_parser_not_started")
    );
    let later = env.load("drops").await;
    assert_eq!(later.code, 0, "{}", later.all());
    assert_eq!(env.records("drops").len(), 1, "{}", later.all());
}

/// The notice body for a held file (PR 184 verify check, finding 3).
const HELD_BODY: &str = "The parser could not start on this file three times, so no load tries this file again. While its content has neither loaded nor failed for good, a copy of the file put in the drop folder is tried. Moving or renaming this file on the same disk does not make it a new file. The file is left in the drop folder; if the same content is later loaded from another file, this file is handled as a copy of loaded content (moved to the archive folder when the Source archives, otherwise left). Check the Doctor first. The detail names the file and the reason.";
