//! Fix: a reader that opens `user.db` while another process commits its
//! first migration sees an empty or new store, or the migrated one; it never
//! reports "not a database this app made". `UserReader::open` takes no lock,
//! so this races for real. The project store's `check_database` is run the
//! same way (it reads the same two pragmas, but treats id 0 as new).
//!
//! The exact interleaving is pinned in `user.rs`'s unit test
//! (`a_first_migration_between_the_reads_is_not_a_foreign_file`); these
//! tests sweep real interleavings.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use am_domain::runtime::AppDataLayout;
use am_store::user::{UserReader, UserStore};

const ROUNDS: usize = 150;
/// The project store's sweep is shorter (story 3.12): each round runs every
/// project migration with full sync (about 85 ms alone, 130 ms against the
/// reader loop, so 150 rounds took 20 s on a quiet Mac and many times that
/// under a loaded run, near nextest's 300 s stop). The exact interleaving
/// is pinned by `a_first_migration_between_the_project_checks_reads_is_accepted`.
const PROJECT_ROUNDS: usize = 50;
/// No round may spin longer than this: a writer that fails or stalls makes the
/// round fail instead of hanging the run (a CI job once ran 45 minutes).
const ROUND_DEADLINE: Duration = Duration::from_secs(30);

/// Sets the flag when dropped, so the reader loop ends even if the writer
/// thread panics; `join().unwrap()` then reports the writer's own failure.
struct DoneOnDrop(Arc<AtomicBool>);

impl Drop for DoneOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn app_data() -> (tempfile::TempDir, AppDataLayout) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("agentic-manager");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    (tmp, AppDataLayout::new(dir))
}

#[test]
fn a_reader_opening_during_the_first_migration_never_calls_it_foreign() {
    for round in 0..ROUNDS {
        let (_tmp, layout) = app_data();
        // The file exists but is new, as a first write makes it.
        std::fs::File::create(layout.user_db()).unwrap();
        let go = Arc::new(Barrier::new(2));
        let done = Arc::new(AtomicBool::new(false));
        let writer = {
            let (layout, go, done) = (layout.clone(), go.clone(), done.clone());
            std::thread::spawn(move || {
                let _done = DoneOnDrop(done);
                go.wait();
                let open_started = Instant::now();
                let store =
                    UserStore::locked(&layout, Duration::from_secs(10)).unwrap_or_else(|e| {
                        panic!("writer failed after {:?}: {e:?}", open_started.elapsed())
                    });
                drop(store);
            })
        };
        go.wait();
        // Open as fast as possible until the writer is done, then once more.
        let started = Instant::now();
        loop {
            assert!(
                started.elapsed() < ROUND_DEADLINE,
                "round {round}: timed out"
            );
            let finished = done.load(Ordering::SeqCst);
            let open_started = Instant::now();
            match UserReader::open(&layout) {
                Ok(_) => {}
                Err(e) => panic!(
                    "round {round}: reader refused after {:?}: {e} :: {e:?}",
                    open_started.elapsed()
                ),
            }
            if finished {
                break;
            }
        }
        writer.join().unwrap();
        assert!(UserReader::open(&layout).unwrap().is_created());
    }
}

#[test]
fn the_project_store_check_is_not_fooled_by_a_first_migration() {
    for round in 0..PROJECT_ROUNDS {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.db");
        std::fs::File::create(&path).unwrap();
        let go = Arc::new(Barrier::new(2));
        let done = Arc::new(AtomicBool::new(false));
        let writer = {
            let (path, go, done) = (path.clone(), go.clone(), done.clone());
            std::thread::spawn(move || {
                let _done = DoneOnDrop(done);
                go.wait();
                let store = am_store::Store::open(&path).unwrap();
                drop(store);
            })
        };
        go.wait();
        let started = Instant::now();
        loop {
            assert!(
                started.elapsed() < ROUND_DEADLINE,
                "round {round}: timed out"
            );
            let finished = done.load(Ordering::SeqCst);
            if let Err(e) = am_store::check_database(&path) {
                panic!("round {round}: project check refused: {e} :: {e:?}");
            }
            if finished {
                break;
            }
        }
        writer.join().unwrap();
    }
}

/// Failure bound only: the test fails, never passes, when a step below does
/// not happen within it. No assertion measures how long anything took.
const SIGNAL_BOUND: Duration = Duration::from_secs(120);

/// Deterministic form of the race: a reader holds a read transaction while
/// the first migration starts, and lets go only when the test says so. The
/// migration waits for it instead of failing at once with "database is
/// locked", and does not finish while the reader holds on.
///
/// No sleep and no deadline decide the outcome. The test knows the migrating
/// open is blocked on the reader because a probe connection (no busy wait)
/// is refused a new read lock: SQLite takes its PENDING lock, which turns new
/// readers away, only while the journal-mode switch waits for the existing
/// reader to finish. The reader is released after that, and the open's
/// result is awaited on a channel.
#[test]
fn a_first_migration_waits_for_a_reader_that_lets_go() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("state.db");
    std::fs::File::create(&path).unwrap();
    let reader = rusqlite::Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM sqlite_master;")
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let opener = {
        let path = path.clone();
        std::thread::spawn(move || {
            let r = am_store::Store::open(&path).map(drop);
            let _ = tx.send(r);
        })
    };
    // Wait, on the lock state itself, until the open is blocked on the reader.
    let probe = rusqlite::Connection::open(&path).unwrap();
    probe.busy_timeout(Duration::ZERO).unwrap();
    let started = Instant::now();
    loop {
        assert!(
            started.elapsed() < SIGNAL_BOUND,
            "the migrating open never blocked on the reader"
        );
        if let Ok(r) = rx.try_recv() {
            panic!("the first migration ran while a reader held the file: {r:?}");
        }
        if probe
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })
            .is_err()
        {
            break;
        }
        std::thread::yield_now();
    }
    drop(probe);
    // Blocked: it has not finished, and cannot until the reader lets go.
    assert!(
        rx.try_recv().is_err(),
        "the first migration ran while a reader held the file"
    );
    reader.execute_batch("COMMIT").unwrap();
    rx.recv_timeout(SIGNAL_BOUND)
        .expect("the first migration finished once the reader let go")
        .expect("the first migration waits for the reader");
    opener.join().unwrap();
}

/// The same in WAL mode: another connection holds the write lock across the
/// first migration's start and commits; the migration waits and then runs.
#[test]
fn a_first_migration_waits_for_a_writer_in_wal_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("state.db");
    let other = rusqlite::Connection::open(&path).unwrap();
    other.pragma_update(None, "journal_mode", "WAL").unwrap();
    other.execute_batch("BEGIN IMMEDIATE;").unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        other.execute_batch("COMMIT").unwrap();
        other
    });
    am_store::Store::open(&path).expect("the first migration waits for the writer");
    drop(release.join().unwrap());
}

/// Story 3.12 (DR-094): the project store's `check_database` given the user
/// store's interleaving. A first migration (it stamps the id and the
/// version and creates the tables in one transaction) commits between the
/// check's `application_id` and `user_version` reads, on a new file opened
/// `immutable` (no `-wal` yet) and on one already in WAL mode. Either side of
/// the migration, the check passes: it accepts id 0, so the only mixed state
/// it can read (id 0 with the new version) is a store it must accept.
#[test]
fn a_first_migration_between_the_project_checks_reads_is_accepted() {
    for wal in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.db");
        if wal {
            let new = rusqlite::Connection::open(&path).unwrap();
            new.pragma_update(None, "journal_mode", "WAL").unwrap();
            drop(new);
        } else {
            std::fs::File::create(&path).unwrap();
        }
        let migrated = AtomicBool::new(false);
        let first_migration = || {
            drop(am_store::Store::open(&path).unwrap());
            migrated.store(true, Ordering::SeqCst);
        };
        let r = am_store::testing::check_database_with(&path, &first_migration);
        assert!(migrated.load(Ordering::SeqCst), "the seam ran (wal: {wal})");
        assert!(r.is_ok(), "mid-check migration refused (wal: {wal}): {r:?}");
        // After it, the check sees the migrated store and passes.
        am_store::check_database(&path).unwrap();
        let reader = am_store::Reader::open(&path).unwrap();
        drop(reader);
    }
}
