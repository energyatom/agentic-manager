//! Story 4.7 (4.7a) trust test (AD-39, AD-30): loads are incremental by
//! content. A copy with the same content is skipped and logged; a symlink,
//! a hard link and a file still being written are not claimed; the archive
//! folder is never scanned; every record and every `records/` copy is
//! still present after later loads. The API is pinned in
//! `connectors_cleanup.rs`.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use drop_rig::{Env, five};

/// A copy with the same content, in the same load or a later one, is
/// skipped and logged; only the first is claimed.
#[tokio::test]
async fn a_copy_with_the_same_content_is_skipped_and_logged() {
    let env = Env::confirmed();
    env.put("kept", "first.txt", b"same words\n");
    env.put("kept", "second.txt", b"same words\n");
    let ran = env.load("kept").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.records("kept").len(), 1);
    assert!(ran.out.contains("skipped"), "{}", ran.all());
    assert_eq!(env.reader().processed_files("kept").unwrap().len(), 1);

    env.put("kept", "third.txt", b"same words\n");
    let again = env.load("kept").await;
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(env.records("kept").len(), 1);
    assert!(again.out.contains("third.txt"), "{}", again.all());
    assert!(again.out.contains("skipped"), "{}", again.all());
}

/// Owner, 2026-12-14 (PR 184, question 1): under `archive` (the default),
/// a copy whose content was loaded already is moved to the archive too,
/// with no second record; the first file is archived as usual.
#[tokio::test]
async fn under_archive_a_copy_of_loaded_content_is_archived_too() {
    let env = Env::confirmed();
    env.put("drops", "first.txt", b"same words\n");
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    env.put("drops", "second.txt", b"same words\n");
    let again = env.load("drops").await;
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(env.records("drops").len(), 1);
    assert!(again.out.contains("second.txt"), "{}", again.all());
    assert!(
        env.names(&env.drop_dir("drops")).is_empty(),
        "{}",
        again.all()
    );
    assert_eq!(
        env.names(&env.archive_dir("drops")),
        vec!["first.txt", "second.txt"]
    );
}

/// A symlink, a hard link and a file still being written are not claimed:
/// they stay where they are and the load says why.
#[tokio::test]
async fn links_and_files_being_written_are_not_claimed() {
    let env = Env::confirmed();
    env.put("drops", "plain.txt", b"plain\n");
    let outside = env.dir.path().join("outside.txt");
    std::fs::write(&outside, b"outside the folder\n").unwrap();
    drop_rig::settle(&outside);
    std::os::unix::fs::symlink(&outside, env.drop_dir("drops").join("link.txt")).unwrap();
    let other = env.dir.path().join("other.txt");
    std::fs::write(&other, b"two names\n").unwrap();
    drop_rig::settle(&other);
    std::fs::hard_link(&other, env.drop_dir("drops").join("hard.txt")).unwrap();
    // Written just now, and written again until the load is over: still
    // being written as far as a load can tell, however long it takes to
    // look (a busy machine can take longer than the app's 2 s rule).
    let fresh = env.drop_dir("drops").join("fresh.txt");
    std::fs::write(&fresh, b"half").unwrap();
    let writer = drop_rig::KeepWriting::start(fresh);

    let ran = env.load("drops").await;
    writer.stop();
    assert_eq!(ran.code, 0, "{}", ran.all());
    let records = env.records("drops");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].file_name, "plain.txt");
    assert_eq!(
        env.names(&env.drop_dir("drops")),
        vec!["fresh.txt", "hard.txt", "link.txt"]
    );
    for name in ["fresh.txt", "hard.txt", "link.txt"] {
        assert!(ran.out.contains(name), "{name}: {}", ran.all());
    }
    assert_eq!(env.reader().processed_files("drops").unwrap().len(), 1);
    assert!(outside.is_file() && other.is_file());
}

/// The archive folder is never scanned: a file there is never loaded.
#[tokio::test]
async fn the_archive_folder_is_never_scanned() {
    let env = Env::confirmed();
    drop_rig::private_dir(&env.archive_dir("drops"));
    let archived = env.archive_dir("drops").join("old.txt");
    std::fs::write(&archived, b"already archived\n").unwrap();
    drop_rig::settle(&archived);
    env.put("drops", "new.txt", b"new\n");
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let records = env.records("drops");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].file_name, "new.txt");
    assert!(archived.is_file());
}

/// Every record and every `records/` copy is still present after later
/// loads: nothing loaded is retired.
#[tokio::test]
async fn records_and_copies_stay_after_later_loads() {
    let env = Env::confirmed();
    for (name, bytes) in five("one") {
        env.put("drops", &name, &bytes);
    }
    assert_eq!(env.load("drops").await.code, 0);
    let first = env.records("drops");
    assert_eq!(first.len(), 5);
    for (name, bytes) in five("two") {
        env.put("drops", &name, &bytes);
    }
    assert_eq!(env.load("drops").await.code, 0);
    assert_eq!(env.load("drops").await.code, 0);
    let later = env.records("drops");
    assert_eq!(later.len(), 10);
    for r in &first {
        assert!(later.iter().any(|l| l.id == r.id), "{r:?} is kept");
        if r.kind == "file" {
            assert!(env.layout.records_of("drops").join(&r.sha256).is_file());
        }
    }
}
