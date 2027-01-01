//! Story 5.77: the forced order "the command looks, another Account is saved,
//! the command gets `user.lock`", with no hook in the source.
//!
//! The test takes `user.lock` first, as another process that saves does. The
//! command's first look takes no lock, so it passes; then the command opens
//! the lock file and waits. That moment is seen as a second open file of this
//! process with the lock file's inode. Only then is the other Account saved
//! and the lock released.
//!
//! Pulled in with `#[path]` beside `widening_confirm` and `account_desk`.

use std::future::Future;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use am_app::runtime::Places;
use am_store::user::UserStore;

use super::account_desk::person;
use super::widening_confirm::ConfirmAll as _;

/// The Account the other process saves.
pub const OTHER_ID: &str = "saved-meanwhile";

/// Far longer than the command waits for the lock: a hang fails, it never
/// decides a result.
const BOUND: Duration = Duration::from_secs(60);

/// How many open files of this process are the file at `path`, by inode: on
/// macOS `/dev/fd` gives another device number than the file's own. They are
/// not opened to ask: closing such a copy would drop SQLite's locks.
fn open_handles(path: &Path) -> usize {
    let inode = std::fs::metadata(path).unwrap().ino();
    std::fs::read_dir("/dev/fd")
        .unwrap()
        .flatten()
        // A file closed since the listing has no metadata.
        .filter_map(|e| std::fs::metadata(e.path()).ok())
        .filter(|m| m.ino() == inode)
        .count()
}

/// Runs `command` on its own thread and saves [`OTHER_ID`] after its first
/// look and before it gets `user.lock`. Gives what the command answered and
/// what `left` read right after the save, while the command still waited.
pub fn other_save_before_the_lock<T, F, S>(
    places: &Places,
    command: impl FnOnce() -> F + Send,
    left: impl FnOnce() -> S,
) -> (T, S)
where
    T: Send,
    F: Future<Output = T>,
{
    let guard = UserStore::locked(&places.user, Duration::from_secs(10)).unwrap();
    let writer =
        am_config::ConfigWriter::for_user_accounts(places.user.dir(), Arc::new(guard)).unwrap();
    // Whoever takes the lock settles a write that a crash cut off.
    writer.reconcile(person()).unwrap();
    let lock = places.user.user_lock();
    assert_eq!(open_handles(&lock), 1, "only this test has the lock open");

    std::thread::scope(|s| {
        // Moved in here: a failure below releases the lock, so the command ends.
        let writer = writer;
        let running = s.spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(command())
        });
        let started = Instant::now();
        while open_handles(&lock) < 2 {
            assert!(
                !running.is_finished(),
                "the command ended without waiting for user.lock"
            );
            assert!(started.elapsed() < BOUND, "the command never took the lock");
            std::thread::sleep(Duration::from_millis(2));
        }
        let file = am_config::accounts_file(places.user.dir());
        let edit = am_config::add_account_edit(
            &file,
            OTHER_ID,
            "anthropic",
            None,
            None,
            am_config::KeyState::Stored,
        );
        writer.apply_any(person(), edit).unwrap();
        let left = left();
        drop(writer);
        (running.join().unwrap(), left)
    })
}
