//! Story 1.13: moving a legacy in-project runtime folder (`<project>/.agentic/`)
//! into the runtime folder (AD-32). One test per legacy row of the story's
//! I/O matrix at the store level: the database copied with `VACUUM INTO`,
//! every other file stream-copied and checked by sha256, the old folder kept
//! as `legacy-agentic-<date>/` (renamed, or copied and verified on a cloud
//! root), the journal that a crashed move resumes from, an unverified copy
//! refused with the old folder untouched, a held legacy lock refused, and a
//! file whose clone is refused still copied by stream. The resolver's order
//! around it (the mint, the id write, the report) is am-app's
//! `tests/runtime_open.rs`.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use am_domain::runtime::{LEGACY_COPY_PREFIX, LEGACY_DIR, legacy_dir};
use am_domain::{Actor, RuntimeLayout};
use am_store::legacy::{self, DECISION_ARG, Decision, FailPoint, LegacyMove, Phase};
use am_store::{SCHEMA_VERSION, StoreError, WriteCommand};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A project (`p/`) with a legacy folder as story 1.6 left it, and a fresh
/// runtime folder (`base/rt/`, 0700) the resolver made for it.
struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    layout: RuntimeLayout,
}

fn fixture(with_db: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir(&root).unwrap();
    write(&root.join("company.yaml"), b"schema_version: 1\n");
    let old = legacy_dir(&root);
    std::fs::DirBuilder::new().mode(0o700).create(&old).unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o700)).unwrap();
    write(&old.join(".gitignore"), b"*\n");
    write(
        &old.join("lock"),
        b"pid: 1\nhost: old\ncommand: agentic\nstarted: x\n",
    );
    write(
        &old.join("knowledge/seat-one/guide.md"),
        b"# Guide\nthe reference text\n",
    );
    write(&old.join("knowledge/seat-one/terms.txt"), b"terms");
    if with_db {
        let db = old.join("state.db");
        am_store::testing::database_at_version(&db, SCHEMA_VERSION - 1).unwrap();
        am_store::testing::insert_fixture_trigger(&db, "legacy-row").unwrap();
    }
    let base = dir.path().join("base");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&base)
        .unwrap();
    let layout = RuntimeLayout::at(base.join("rt"));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(layout.dir())
        .unwrap();
    std::fs::set_permissions(layout.dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
    Fixture {
        _dir: dir,
        root,
        layout,
    }
}

fn request(f: &Fixture, copy_always: bool) -> LegacyMove {
    LegacyMove {
        project_root: f.root.clone(),
        layout: f.layout.clone(),
        project_id: "0196a6e2-0000-7000-8000-000000000001".into(),
        id_minted: true,
        copy_always,
    }
}

/// Every file under `dir` as (relative path, sha256 of its bytes), sorted.
fn tree(dir: &Path) -> Vec<(String, String)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                walk(base, &p, out);
            } else {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
                let bytes = std::fs::read(&p).unwrap();
                out.push((rel, hex::encode(Sha256::digest(&bytes))));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Every folder and file mode under `dir` (itself included).
fn modes(dir: &Path) -> Vec<(PathBuf, u32)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, u32)>) {
        out.push((dir.to_path_buf(), mode(dir)));
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                walk(&e.path(), out);
            } else {
                out.push((e.path(), mode(&e.path())));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out
}

fn assert_owner_only(dir: &Path) {
    for (p, m) in modes(dir) {
        let want = if p.is_dir() { 0o700 } else { 0o600 };
        assert_eq!(m, want, "{}", p.display());
    }
}

fn trigger_rows(db: &Path) -> i64 {
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    c.query_row(
        "SELECT count(*) FROM triggers WHERE id = 'legacy-row'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

fn today() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%d").to_string()
}

#[test]
fn a_legacy_folder_with_a_database_moves_out_and_is_kept() {
    let f = fixture(true);
    let before = tree(&legacy_dir(&f.root));
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();

    // The store is the VACUUM INTO copy, with the rows.
    assert!(moved.had_database);
    assert_eq!(trigger_rows(&f.layout.state_db()), 1);
    // Every other file is copied and checked; lock, .gitignore and the
    // database's side files are not.
    assert_eq!(
        std::fs::read(f.layout.knowledge("seat-one").join("guide.md")).unwrap(),
        b"# Guide\nthe reference text\n"
    );
    assert!(!f.layout.dir().join(".gitignore").exists());
    assert!(!f.layout.lock().exists());
    // The old folder left the project as `legacy-agentic-<today>/`, intact.
    assert!(!legacy_dir(&f.root).exists());
    assert_eq!(moved.kept, f.layout.legacy_copy(&today(), 1));
    assert_eq!(tree(&moved.kept), before);
    assert_owner_only(&moved.kept);
    assert_owner_only(&f.layout.knowledge_dir());
    assert_eq!(mode(&f.layout.state_db()), 0o600);
    // The journal waits for the id write, then ends.
    let j = legacy::read_journal(&f.layout).unwrap().unwrap();
    assert!(j.unfinished());
    assert_eq!(j.phase, Phase::Moving);
    assert_eq!(j.project_id, "0196a6e2-0000-7000-8000-000000000001");
    legacy::mark(&f.layout, Phase::IdWritten).unwrap();
    legacy::mark(&f.layout, Phase::Done).unwrap();
    assert!(
        !legacy::read_journal(&f.layout)
            .unwrap()
            .unwrap()
            .unfinished()
    );
}

#[test]
fn a_legacy_folder_with_only_reference_files_moves_the_same_way() {
    let f = fixture(false);
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert!(!moved.had_database);
    assert!(
        !f.layout.state_db().exists(),
        "the store is made fresh later"
    );
    assert!(f.layout.knowledge("seat-one").join("terms.txt").is_file());
    assert!(!legacy_dir(&f.root).exists());
    assert!(moved.kept.join("knowledge/seat-one/terms.txt").is_file());
}

/// Story 5.47: a project folder can come from someone else, so a file in its
/// old folder never becomes the key of the audit log's keyed hashes.
#[test]
fn an_audit_key_in_the_old_folder_is_not_taken() {
    let f = fixture(false);
    let name = f.layout.audit_target_key();
    let name = name.file_name().unwrap();
    write(&legacy_dir(&f.root).join(name), &[7; 32]);
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert!(!f.layout.audit_target_key().exists());
    assert!(moved.kept.join(name).is_file(), "kept with the old folder");
}

/// Verify-only review: a Mac's disk takes `AUDIT-TARGET.KEY` for
/// `audit-target.key`, so a name the runtime folder keeps for itself is not
/// taken in other letters either, on any disk.
#[test]
fn a_reserved_name_in_other_letters_is_not_taken() {
    for name in [
        "AUDIT-TARGET.KEY",
        "audit-target.\u{212a}ey", // The Kelvin sign, a K to the disk.
        "ROOT",
        "Legacy-Move.Journal",
        "Legacy-Agentic-2026-01-01/a.txt",
    ] {
        let f = fixture(false);
        write(&legacy_dir(&f.root).join(name), &[7; 32]);
        let moved = legacy::move_legacy(&request(&f, false)).unwrap();
        assert!(!f.layout.audit_target_key().exists(), "{name}");
        assert!(moved.kept.join(name).is_file(), "{name} is kept");
        let first = name.split('/').next().unwrap();
        let taken = std::fs::read_dir(f.layout.dir())
            .unwrap()
            .any(|e| e.unwrap().file_name() == first);
        assert!(!taken, "{name} is in the runtime folder");
    }
}

// ------------------------------------------- names in other letters (5.54)

/// Whether the disk under `dir` keeps `STATE.DB` and `state.db` apart (a
/// Mac's usual disk does not, Linux does).
fn tells_letters_apart(dir: &Path) -> bool {
    let probe = dir.join("probe");
    std::fs::write(&probe, "").unwrap();
    let apart = !dir.join("PROBE").exists();
    std::fs::remove_file(probe).unwrap();
    apart
}

/// The names at the top of `dir`, spelled as the disk has them.
fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

/// Story 5.54 (data loss): the old folder's database is the store whatever
/// letters its name has, and its file is never copied to where `state.db` is.
#[test]
fn a_database_in_other_letters_becomes_the_store() {
    // The long s is an s to a Mac's disk, and sorts after `state.db`.
    for name in ["STATE.DB", "State.Db", "\u{17f}tate.db"] {
        let f = fixture(true);
        let old = legacy_dir(&f.root);
        std::fs::rename(old.join("state.db"), old.join(name)).unwrap();
        let before = tree(&old);
        assert!(before.iter().any(|(path, _)| path == name), "{before:?}");
        let moved = legacy::move_legacy(&request(&f, false)).unwrap();
        assert!(moved.had_database, "{name}");
        let there = names(f.layout.dir());
        assert!(there.contains(&"state.db".to_string()), "{name}: {there:?}");
        assert!(!there.contains(&name.to_string()), "{name}: {there:?}");
        assert_eq!(trigger_rows(&f.layout.state_db()), 1, "{name}");
        let guide = f.layout.knowledge("seat-one").join("guide.md");
        assert!(guide.is_file(), "{name}: the other files are copied");
        assert_eq!(tree(&moved.kept), before, "{name} is kept as it was");
    }
}

#[test]
fn the_lock_and_the_side_files_in_other_letters_stay_behind() {
    for (usual, name) in [
        (".gitignore", ".GITIGNORE"),
        ("lock", "LOCK"),
        ("lock", "loc\u{212a}"),
        ("state.db-wal", "STATE.DB-WAL"),
        ("state.db-shm", "State.Db-Shm"),
        ("state.db-journal", "state.db-journal"),
        ("state.db-journal", "STATE.DB-Journal"),
    ] {
        let f = fixture(false);
        let old = legacy_dir(&f.root);
        if old.join(usual).exists() {
            std::fs::remove_file(old.join(usual)).unwrap();
        }
        write(&old.join(name), b"of the old folder");
        let before = tree(&old);
        let moved = legacy::move_legacy(&request(&f, false)).unwrap();
        let there = names(f.layout.dir());
        assert!(!there.contains(&name.to_string()), "{name}: {there:?}");
        assert_eq!(tree(&moved.kept), before, "{name} is kept");
    }
}

/// Only on a disk that keeps the names apart, so not on a usual Mac.
#[test]
fn beside_the_database_its_name_in_other_letters_is_kept_and_not_copied() {
    let f = fixture(true);
    let old = legacy_dir(&f.root);
    if !tells_letters_apart(&old) {
        return;
    }
    write(&old.join("STATE.DB"), b"not the database");
    let before = tree(&old);
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert_eq!(trigger_rows(&f.layout.state_db()), 1);
    let there = names(f.layout.dir());
    assert!(!there.contains(&"STATE.DB".to_string()), "{there:?}");
    assert_eq!(tree(&moved.kept), before);

    // Two, and neither is `state.db`: the app does not choose.
    let f = fixture(true);
    let old = legacy_dir(&f.root);
    std::fs::rename(old.join("state.db"), old.join("STATE.DB")).unwrap();
    write(&old.join("State.db"), b"another");
    let before = tree(&old);
    let err = legacy::move_legacy(&request(&f, false)).unwrap_err();
    let said = err.to_string();
    assert!(
        said.contains("STATE.DB") && said.contains("State.db"),
        "{said}"
    );
    assert_eq!(tree(&old), before, "the old folder untouched");
    assert!(!f.layout.state_db().exists());
}

/// A file the runtime folder already has is not written over, nor removed as
/// if an earlier copy had made it, however often the move is tried.
#[test]
fn a_file_already_in_the_runtime_folder_is_never_copied_over() {
    let f = fixture(true);
    let own = f.layout.knowledge("seat-one").join("guide.md");
    write(&own, b"the runtime folder's own");
    let before = tree(&legacy_dir(&f.root));
    for _ in 0..2 {
        let err = legacy::move_legacy(&request(&f, false)).unwrap_err();
        assert!(err.to_string().contains("guide.md"), "{err}");
        assert_eq!(std::fs::read(&own).unwrap(), b"the runtime folder's own");
        assert_eq!(tree(&legacy_dir(&f.root)), before);
    }
    std::fs::rename(&own, f.root.join("guide.md")).unwrap();
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert_eq!(trigger_rows(&f.layout.state_db()), 1);
    assert_eq!(tree(&moved.kept), before);
}

/// A store of another project's life, put (back) into the runtime folder.
fn put_live_store(f: &Fixture) -> Vec<u8> {
    let db = f.layout.state_db();
    assert!(!db.exists(), "nothing of the refused move is left");
    am_store::testing::database_at_version(&db, SCHEMA_VERSION).unwrap();
    am_store::testing::insert_fixture_trigger(&db, "live").unwrap();
    std::fs::read(&db).unwrap()
}

/// Review of #396, M1 (data loss): the person moves the live `state.db`
/// aside, the move is refused for another file, and they put it back.
#[test]
fn a_store_put_back_after_a_refused_move_is_not_removed() {
    let f = fixture(true);
    let own = f.layout.knowledge("seat-one").join("guide.md");
    write(&own, b"the runtime folder's own");
    legacy::move_legacy(&request(&f, false)).unwrap_err();
    let live = put_live_store(&f);
    for _ in 0..2 {
        let said = legacy::move_legacy(&request(&f, false))
            .unwrap_err()
            .to_string();
        assert!(
            said.contains("state.db") && said.contains(LEGACY_DIR),
            "{said}"
        );
        assert_eq!(std::fs::read(f.layout.state_db()).unwrap(), live);
        let _ = std::fs::remove_file(&own);
    }
    assert!(legacy_dir(&f.root).join("state.db").exists());
    // A folder that is dropped, not moved, leaves it too.
    let f = fixture(true);
    write(&f.layout.knowledge("seat-one").join("guide.md"), b"own");
    assert!(legacy::fill(&request(&f, false), decision("one")).is_err());
    let live = put_live_store(&f);
    let elsewhere = f.root.with_file_name("elsewhere");
    assert!(legacy::discard_abandoned(&f.layout, &elsewhere).unwrap());
    assert_eq!(std::fs::read(f.layout.state_db()).unwrap(), live);
}

/// The journal forgets the copies it had removed before it refuses, so what
/// is put at their names later is not taken for them.
#[test]
fn a_refused_move_forgets_the_copies_it_removed() {
    let f = fixture(true);
    let guide = f.layout.knowledge("seat-one").join("guide.md");
    // Refused by the check before a second copy.
    legacy::testing::fail_at(Some(FailPoint::AfterCopy));
    legacy::move_legacy(&request(&f, false)).unwrap_err();
    legacy::testing::fail_at(None);
    write(&legacy_dir(&f.root).join("records/new.txt"), b"new");
    let own = f.layout.dir().join("records/new.txt");
    write(&own, b"own");
    legacy::move_legacy(&request(&f, false)).unwrap_err();
    let live = put_live_store(&f);
    write(&guide, b"put back");
    legacy::move_legacy(&request(&f, false)).unwrap_err();
    assert_eq!(std::fs::read(f.layout.state_db()).unwrap(), live);
    assert_eq!(std::fs::read(&guide).unwrap(), b"put back");
    // Refused in the middle of the copy.
    let f = fixture(true);
    legacy::testing::fail_at(Some(FailPoint::CorruptCopy));
    legacy::move_legacy(&request(&f, false)).unwrap_err();
    legacy::testing::fail_at(None);
    let live = put_live_store(&f);
    legacy::move_legacy(&request(&f, false)).unwrap_err();
    assert_eq!(std::fs::read(f.layout.state_db()).unwrap(), live);
}

/// Round 2 of the review, R2: a file of the runtime folder where the old
/// folder has a folder is found before anything is copied, and a clean-up
/// goes past it.
#[test]
fn a_file_where_the_old_folder_has_a_folder_refuses_the_move_whole() {
    for after_a_copy in [false, true] {
        let f = fixture(true);
        let own = f.layout.knowledge_dir();
        if after_a_copy {
            legacy::testing::fail_at(Some(FailPoint::AfterCopy));
            legacy::move_legacy(&request(&f, false)).unwrap_err();
            legacy::testing::fail_at(None);
            std::fs::remove_dir_all(&own).unwrap();
        }
        write(&own, b"a file");
        let said = legacy::move_legacy(&request(&f, false))
            .unwrap_err()
            .to_string();
        let want = format!("{} is already there", own.display());
        assert!(said.contains(&want), "{said}");
        let live = put_live_store(&f);
        legacy::move_legacy(&request(&f, false)).unwrap_err();
        assert_eq!(std::fs::read(f.layout.state_db()).unwrap(), live);
        assert_eq!(std::fs::read(&own).unwrap(), b"a file");
    }
}

/// An old folder without a database: the store that was made after its copy
/// for a decision that has no entry does not stop the next try, and is kept.
#[test]
fn a_store_made_after_a_fill_without_a_database_is_set_aside() {
    let f = fixture(false);
    drop(legacy::fill(&request(&f, false), decision("one")).unwrap());
    enter(&f, "another");
    drop(legacy::fill(&request(&f, false), decision("two")).unwrap());
    assert!(!f.layout.state_db().exists());
    assert!(f.layout.legacy_copy(&today(), 1).join("state.db").is_file());
    assert!(f.layout.knowledge("seat-one").join("guide.md").is_file());
}

/// Review of #396, M2: a rollback journal is never put beside the new store,
/// and one that SQLite still has to roll back refuses the move.
#[test]
fn a_database_cut_short_in_a_write_is_refused() {
    for name in ["state.db-journal", "STATE.DB-JOURNAL"] {
        let f = fixture(true);
        let journal = legacy_dir(&f.root).join(name);
        write(&journal, &[0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7]);
        let before = tree(&legacy_dir(&f.root));
        let said = legacy::move_legacy(&request(&f, false))
            .unwrap_err()
            .to_string();
        assert!(said.contains(name), "{said}");
        assert_eq!(tree(&legacy_dir(&f.root)), before);
        assert!(!f.layout.state_db().exists());
        // One that is finished with has its header zeroed.
        write(&journal, &[0; 512]);
        legacy::move_legacy(&request(&f, false)).unwrap();
        assert_eq!(trigger_rows(&f.layout.state_db()), 1);
        assert!(!names(f.layout.dir()).contains(&name.to_string()));
    }
}

/// Review of #396, M3: SQLite finds a database's log by its exact name, so
/// where the disk keeps the names apart it would be read without its last
/// rows. A disk that takes a pair for one name finds the log, and the pair
/// is passed over here.
#[test]
fn a_log_that_is_not_the_databases_own_name_is_refused() {
    for (db, log) in [
        ("STATE.DB", "state.db-wal"),
        ("state.db", "STATE.DB-WAL"),
        ("state.db", "\u{fb06}ate.db-wal"), // The ligature st.
    ] {
        let f = fixture(true);
        let old = legacy_dir(&f.root);
        std::fs::rename(old.join("state.db"), old.join(db)).unwrap();
        write(&old.join(log), b"rows");
        if old.join(format!("{db}-wal")).exists() {
            continue;
        }
        let before = tree(&old);
        let said = legacy::move_legacy(&request(&f, false))
            .unwrap_err()
            .to_string();
        assert!(said.contains(db) && said.contains(log), "{said}");
        assert_eq!(tree(&old), before);
        assert!(!f.layout.state_db().exists());
        // An empty one holds no rows.
        write(&old.join(log), b"");
        legacy::move_legacy(&request(&f, false)).unwrap();
        assert_eq!(trigger_rows(&f.layout.state_db()), 1);
    }
}

/// Review of #396, L1: the Finder's own file, in both folders, is no reason
/// to refuse; the runtime folder's stays.
#[test]
fn the_finders_file_does_not_stop_the_move() {
    let f = fixture(true);
    let own = f.layout.knowledge_dir().join(".DS_Store");
    write(&own, b"own");
    write(&legacy_dir(&f.root).join("knowledge/.DS_Store"), b"old");
    let before = tree(&legacy_dir(&f.root));
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert_eq!(std::fs::read(&own).unwrap(), b"own");
    assert_eq!(tree(&moved.kept), before);
}

/// A copy set aside has its database under the store's own name.
#[test]
fn a_database_in_other_letters_is_set_aside_with_its_copy() {
    let f = fixture(true);
    let old = legacy_dir(&f.root);
    std::fs::rename(old.join("state.db"), old.join("STATE.DB")).unwrap();
    legacy::testing::fail_at(Some(FailPoint::AfterCopy));
    assert!(legacy::move_legacy(&request(&f, false)).is_err());
    legacy::testing::fail_at(None);
    let other = f.root.with_file_name("other");
    write(&legacy_dir(&other).join("knowledge/x.md"), b"of the other");
    let mut m = request(&f, false);
    m.project_root = other;
    legacy::fill(&m, decision("one")).unwrap();
    let aside = f.layout.legacy_copy(&today(), 1);
    assert!(names(&aside).contains(&"state.db".to_string()));
    assert_eq!(trigger_rows(&aside.join("state.db")), 1);
    assert!(!f.layout.state_db().exists());
}

/// Where the kept folder's disk takes two of the old folder's names for one,
/// the second copy lands on the first: the old folder must then stay. Two
/// names of one file stand in for such a disk.
#[test]
fn the_old_folder_stays_when_two_of_its_files_are_one_in_the_kept_folder() {
    let f = fixture(true);
    let before = tree(&legacy_dir(&f.root));
    drop(legacy::fill(&request(&f, true), decision("one")).unwrap());
    enter(&f, "one");
    legacy::settle(&f.layout).unwrap();
    let j = legacy::read_journal(&f.layout).unwrap().unwrap();
    let kept = f.layout.dir().join(j.kept.unwrap());
    let seat = kept.join("knowledge/seat-one");
    write(&seat.join("guide.md"), b"");
    std::fs::hard_link(seat.join("guide.md"), seat.join("terms.txt")).unwrap();
    let err = legacy::move_legacy(&request(&f, true)).unwrap_err();
    assert!(err.to_string().contains("guide.md"), "{err}");
    assert_eq!(tree(&legacy_dir(&f.root)), before, "nothing is removed");
    std::fs::remove_file(seat.join("terms.txt")).unwrap();
    let moved = legacy::move_legacy(&request(&f, true)).unwrap();
    assert_eq!(tree(&moved.kept), before);
    assert!(!legacy_dir(&f.root).exists());
}

#[test]
fn a_taken_name_gets_the_next_number() {
    let f = fixture(false);
    let taken = f.layout.legacy_copy(&today(), 1);
    std::fs::create_dir(&taken).unwrap();
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert_eq!(moved.kept, f.layout.legacy_copy(&today(), 2));
    assert_eq!(std::fs::read_dir(&taken).unwrap().count(), 0, "untouched");
    let name = moved
        .kept
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(name.starts_with(LEGACY_COPY_PREFIX), "{name}");
}

#[test]
fn on_a_cloud_root_the_old_folder_is_copied_verified_then_removed() {
    let f = fixture(true);
    let before = tree(&legacy_dir(&f.root));
    let moved = legacy::move_legacy(&request(&f, true)).unwrap();
    assert!(legacy::testing::copied_kept_folder(), "the copy path ran");
    assert!(!legacy_dir(&f.root).exists());
    let after = tree(&moved.kept);
    assert_eq!(after, before);
    assert_owner_only(&moved.kept);
}

#[test]
fn a_crash_after_the_copy_resumes_from_the_journal() {
    let f = fixture(true);
    legacy::testing::fail_at(Some(FailPoint::AfterCopy));
    let err = legacy::move_legacy(&request(&f, false)).unwrap_err();
    assert!(err.to_string().contains("simulated crash"), "{err}");
    assert!(
        legacy_dir(&f.root).exists(),
        "the old folder is still there"
    );
    assert_eq!(
        legacy::read_journal(&f.layout).unwrap().unwrap().phase,
        Phase::Copied
    );
    legacy::testing::fail_at(None);
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert_eq!(trigger_rows(&f.layout.state_db()), 1);
    assert!(!legacy_dir(&f.root).exists());
    assert!(moved.kept.join("state.db").is_file());
}

#[test]
fn a_crash_after_the_rename_resumes_without_moving_twice() {
    let f = fixture(true);
    legacy::testing::fail_at(Some(FailPoint::AfterRename));
    legacy::move_legacy(&request(&f, false)).unwrap_err();
    assert!(!legacy_dir(&f.root).exists());
    let j = legacy::read_journal(&f.layout).unwrap().unwrap();
    assert_eq!(j.phase, Phase::Moving);
    let kept_name = j.kept.clone().unwrap();
    legacy::testing::fail_at(None);
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert_eq!(moved.kept, f.layout.dir().join(kept_name));
    assert_eq!(trigger_rows(&f.layout.state_db()), 1);
}

#[test]
fn an_unverified_copy_leaves_the_old_folder_untouched_and_refuses() {
    let f = fixture(true);
    let before = tree(&legacy_dir(&f.root));
    legacy::testing::fail_at(Some(FailPoint::CorruptCopy));
    let err = legacy::move_legacy(&request(&f, false)).unwrap_err();
    assert!(
        matches!(err, StoreError::LegacyUnverified { .. }),
        "{err:?}"
    );
    let msg = err.to_string();
    assert!(msg.contains("did not match"), "{msg}");
    assert!(msg.contains("left where it is"), "{msg}");
    assert_eq!(
        tree(&legacy_dir(&f.root)),
        before,
        "the old folder untouched"
    );
}

// ------------------------------------------------ a decision (story 5.42)

fn decision(id: &str) -> Decision {
    Decision {
        id: id.into(),
        root: "the folder decided for\n".into(),
    }
}

/// The decision's audit entry, as the resolver writes it.
fn enter(f: &Fixture, id: &str) {
    let (store, _) = am_store::open_runtime(&f.layout, "Test Mac".into()).unwrap();
    store
        .writer()
        .exec(
            Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
            WriteCommand::Audit {
                action: "project.moved".into(),
                target: "p".into(),
                outcome: "moved".into(),
                hash: None,
                args: BTreeMap::from([(DECISION_ARG.to_string(), id.to_string())]),
            },
        )
        .unwrap();
}

#[test]
fn a_fill_for_a_decision_leaves_the_old_folder_and_counts_only_with_its_entry() {
    let f = fixture(true);
    let before = tree(&legacy_dir(&f.root));
    legacy::fill(&request(&f, false), decision("one")).unwrap();
    assert_eq!(tree(&legacy_dir(&f.root)), before, "the old folder stays");
    assert_eq!(trigger_rows(&f.layout.state_db()), 1);
    assert_eq!(legacy::decided(&f.layout).unwrap(), None, "no entry yet");
    enter(&f, "another");
    assert_eq!(legacy::decided(&f.layout).unwrap(), None, "not its entry");
    enter(&f, "one");
    assert_eq!(
        legacy::decided(&f.layout).unwrap(),
        Some(decision("one").root)
    );
    // The entry counts, whatever version the app has when it is looked for.
    for version in [SCHEMA_VERSION - 1, SCHEMA_VERSION] {
        let c = Connection::open(f.layout.state_db()).unwrap();
        c.pragma_update(None, "user_version", version).unwrap();
        drop(c);
        assert!(legacy::decided(&f.layout).unwrap().is_some(), "{version}");
    }
    legacy::settle(&f.layout).unwrap();
    assert_eq!(legacy::decided(&f.layout).unwrap(), None, "settled");
    let moved = legacy::move_legacy(&request(&f, false)).unwrap();
    assert_eq!(tree(&moved.kept), before);
}

/// Without its entry the filled store is nobody's: the next move copies the
/// old folder again, and no page of the abandoned store survives.
#[test]
fn a_fill_whose_decision_has_no_entry_is_made_again() {
    let f = fixture(true);
    legacy::fill(&request(&f, false), decision("one")).unwrap();
    am_store::testing::insert_fixture_trigger(&f.layout.state_db(), "abandoned").unwrap();
    let side = |s: &str| f.layout.dir().join(format!("state.db-{s}"));
    std::fs::write(side("wal"), "left by a crash").unwrap();
    std::fs::write(side("shm"), "left by a crash").unwrap();
    legacy::move_legacy(&request(&f, false)).unwrap();
    assert!(!side("wal").exists() && !side("shm").exists());
    let c = Connection::open(f.layout.state_db()).unwrap();
    let rows: Vec<String> = c
        .prepare("SELECT id FROM triggers ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows, ["legacy-row"]);
}

/// Review round 1: only a copy that a decision began for another folder is
/// dropped, also one cut short. An ordinary move's copy may be the only one
/// left, and a store that holds the entry is the project's.
#[test]
fn only_an_abandoned_decisions_copy_is_dropped() {
    let elsewhere = |f: &Fixture| f.root.with_file_name("elsewhere");
    let stopped = |f: &Fixture, by_decision: bool| {
        legacy::testing::fail_at(Some(legacy::FailPoint::AfterCopy));
        if by_decision {
            assert!(legacy::fill(&request(f, false), decision("one")).is_err());
        } else {
            assert!(legacy::move_legacy(&request(f, false)).is_err());
        }
        legacy::testing::fail_at(None);
    };

    let f = fixture(true);
    stopped(&f, false);
    assert!(!legacy::discard_abandoned(&f.layout, &elsewhere(&f)).unwrap());
    assert!(f.layout.state_db().exists());

    let f = fixture(true);
    stopped(&f, true);
    assert!(!legacy::discard_abandoned(&f.layout, &f.root).unwrap());
    assert!(legacy::discard_abandoned(&f.layout, &elsewhere(&f)).unwrap());
    assert!(!f.layout.state_db().exists());
    assert!(!f.layout.legacy_journal().exists());
    assert!(legacy_dir(&f.root).join("state.db").exists());

    let f = fixture(true);
    legacy::fill(&request(&f, false), decision("one")).unwrap();
    enter(&f, "one");
    assert!(!legacy::discard_abandoned(&f.layout, &elsewhere(&f)).unwrap());
    assert!(f.layout.state_db().exists());
}

/// Review round 2: a decision's copy cut short is dropped too.
#[test]
fn a_decisions_copy_cut_short_is_dropped() {
    let f = fixture(true);
    legacy::testing::fail_at(Some(FailPoint::CorruptCopy));
    assert!(legacy::fill(&request(&f, false), decision("one")).is_err());
    legacy::testing::fail_at(None);
    let j = legacy::read_journal(&f.layout).unwrap().unwrap();
    assert_eq!(j.phase, Phase::Copying);
    assert_eq!(legacy::decided(&f.layout).unwrap(), None);
    let elsewhere = f.root.with_file_name("elsewhere");
    assert!(legacy::discard_abandoned(&f.layout, &elsewhere).unwrap());
    assert!(!f.layout.knowledge("seat-one").join("guide.md").exists());
}

/// Review round 2: a finished copy of another folder, whose disk may never
/// come back, is set aside and not deleted.
#[test]
fn an_ordinary_copy_of_another_folder_is_set_aside() {
    let f = fixture(true);
    legacy::testing::fail_at(Some(FailPoint::AfterCopy));
    assert!(legacy::move_legacy(&request(&f, false)).is_err());
    legacy::testing::fail_at(None);
    let other = f.root.with_file_name("other");
    write(&legacy_dir(&other).join("knowledge/x.md"), b"of the other");
    let mut m = request(&f, false);
    m.project_root = other;
    for id in ["one", "two"] {
        legacy::fill(&m, decision(id)).unwrap();
        let kept: Vec<PathBuf> = std::fs::read_dir(f.layout.dir())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                let name = p.file_name().unwrap().to_string_lossy();
                name.starts_with(LEGACY_COPY_PREFIX)
            })
            .collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(mode(&kept[0]), 0o700);
        assert!(kept[0].join("state.db").is_file());
        assert!(kept[0].join("knowledge/seat-one/guide.md").is_file());
        assert!(!f.layout.knowledge("seat-one").join("guide.md").exists());
        assert!(!f.layout.state_db().exists());
    }
}

/// Review round 2: an old folder that changed after a stop once the entry
/// stood still leaves, with its bytes as they are, on the copy path too.
#[test]
fn an_old_folder_changed_after_the_entry_still_moves_out_by_copy() {
    let f = fixture(true);
    drop(legacy::fill(&request(&f, true), decision("one")).unwrap());
    enter(&f, "one");
    legacy::settle(&f.layout).unwrap();
    let guide = "knowledge/seat-one/guide.md";
    write(&legacy_dir(&f.root).join(guide), b"changed since");
    let moved = legacy::move_legacy(&request(&f, true)).unwrap();
    assert!(!legacy_dir(&f.root).exists());
    assert_eq!(
        std::fs::read(moved.kept.join(guide)).unwrap(),
        b"changed since"
    );
}

/// Review round 1: no older binary gets into the old folder between its
/// copy and its move out.
#[test]
fn the_old_folders_lock_is_held_from_the_copy_to_the_move_out() {
    let f = fixture(true);
    let old = legacy_dir(&f.root);
    let lock = old.join("lock");
    if !lock.exists() {
        std::fs::write(&lock, "").unwrap();
    }
    let filled = legacy::fill(&request(&f, false), decision("one")).unwrap();
    assert!(matches!(
        legacy::check_lock(&old),
        Err(StoreError::LegacyLocked { .. })
    ));
    enter(&f, "one");
    legacy::settle(&f.layout).unwrap();
    legacy::move_filled(&request(&f, false), filled).unwrap();
    assert!(!old.exists());
}

/// With its entry the filled store is the project's, also when nothing
/// settled the decision (its root record is gone): it is never copied over.
#[test]
fn a_store_that_holds_the_entry_is_never_filled_again() {
    for by_fill in [true, false] {
        let f = fixture(true);
        legacy::fill(&request(&f, false), decision("one")).unwrap();
        enter(&f, "one");
        if by_fill {
            legacy::fill(&request(&f, false), decision("two")).unwrap();
        } else {
            legacy::move_legacy(&request(&f, false)).unwrap();
        }
        let args = am_store::Reader::open(&f.layout.state_db())
            .unwrap()
            .audit_args("project.moved", "p")
            .unwrap();
        assert_eq!(args.len(), 1, "the entry is still there");
        assert_eq!(args[0][DECISION_ARG], "one");
    }
}

#[test]
fn a_file_whose_clone_is_refused_is_still_copied_by_stream_and_verified() {
    let f = fixture(false);
    let armed = legacy_dir(&f.root).join("knowledge/seat-one/guide.md");
    am_store::testing::refuse_clone_of(&armed);
    let moved = legacy::move_legacy(&request(&f, true)).unwrap();
    // Nothing in the store can clone (clippy bans `std::fs::copy`); the
    // armed file reached the stream copy and was verified.
    assert!(am_store::testing::stream_copies_of_refused() >= 1);
    assert_eq!(
        std::fs::read(f.layout.knowledge("seat-one").join("guide.md")).unwrap(),
        b"# Guide\nthe reference text\n"
    );
    assert!(moved.kept.join("knowledge/seat-one/guide.md").is_file());
}

#[test]
fn a_held_legacy_lock_is_refused_and_the_lock_file_is_not_rewritten() {
    let f = fixture(true);
    let lock_path = legacy_dir(&f.root).join("lock");
    let before = std::fs::read(&lock_path).unwrap();
    let held = std::fs::File::open(&lock_path).unwrap();
    held.try_lock().unwrap();
    let err = legacy::check_lock(&legacy_dir(&f.root)).unwrap_err();
    assert!(matches!(err, StoreError::LegacyLocked { .. }), "{err:?}");
    assert!(err.to_string().contains("still open"), "{err}");
    let err = legacy::move_legacy(&request(&f, false)).unwrap_err();
    assert!(matches!(err, StoreError::LegacyLocked { .. }), "{err:?}");
    assert_eq!(std::fs::read(&lock_path).unwrap(), before);
    assert!(legacy_dir(&f.root).join("state.db").exists());
    drop(held);
    legacy::check_lock(&legacy_dir(&f.root)).unwrap();
    assert_eq!(std::fs::read(&lock_path).unwrap(), before);
}
