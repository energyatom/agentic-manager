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
                let store = UserStore::locked(&layout, Duration::from_secs(10)).unwrap();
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
            match UserReader::open(&layout) {
                Ok(_) => {}
                Err(e) => panic!("round {round}: reader refused: {e}"),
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
    for round in 0..ROUNDS {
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
                panic!("round {round}: project check refused: {e}");
            }
            if finished {
                break;
            }
        }
        writer.join().unwrap();
    }
}
