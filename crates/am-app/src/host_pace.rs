//! The wait between two requests to a host, held across the processes of
//! this app (story 12.2; AD-39, DR-534): one file per host in the app's
//! data folder, locked while a request is made (never while one is waited
//! for), with the time of the last request in it.
//!
//! The lock is the operating system's, so a process that ends lets go of
//! it. A time that cannot be read, or that lies in the future, counts as
//! now: the whole wait. A file that cannot be used is an error, and then no
//! request is made.

use std::fs::{File, TryLockError};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use am_connectors::{HostPace, HostTurn};
use am_domain::BoxFuture;
use am_domain::runtime::AppDataLayout;

/// How often a process looks whether another has let go of a host.
const LOOK: Duration = Duration::from_millis(50);
/// More than any time written here has.
const TEXT_MAX: u64 = 64;

/// The host files under this Mac's app data folder.
pub struct HostFiles {
    dir: PathBuf,
}

impl HostFiles {
    pub fn new(app_data: &Path) -> HostFiles {
        HostFiles {
            dir: AppDataLayout::new(app_data.to_path_buf()).host_pace_dir(),
        }
    }
}

struct Turn {
    /// Locked until it is closed.
    file: File,
    /// What the file held.
    before: String,
}

/// Since 1970, in nanoseconds: two times are never equal by rounding.
fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

/// How long ago the time in `text` was; `None` when it is none, or lies in
/// the future.
fn ago(text: &str) -> Option<Duration> {
    let ago = now().checked_sub(text.parse().ok()?)?;
    u64::try_from(ago).ok().map(Duration::from_nanos)
}

impl Turn {
    fn write(&mut self, text: &str) -> std::io::Result<()> {
        self.file.rewind()?;
        self.file.write_all(text.as_bytes())?;
        self.file.set_len(text.len() as u64)
    }
}

impl HostTurn for Turn {
    fn since_last(&self) -> Option<Duration> {
        // Empty: the file was made just now.
        if self.before.is_empty() {
            return None;
        }
        Some(ago(&self.before).unwrap_or_default())
    }

    fn asked(&mut self) -> Result<(), String> {
        self.write(&now().to_string())
            .map_err(|e| format!("its file cannot be written: {e}"))
    }

    fn ended(&mut self) {
        if let Err(e) = self.asked() {
            tracing::warn!("the end of a request to a host was not noted, its start stands: {e}");
        }
    }

    fn not_asked(&mut self) {
        let before = self.before.clone();
        if let Err(e) = self.write(&before) {
            // The time of a request that never left stands: a longer wait.
            tracing::warn!("a host's file could not be put back: {e}");
        }
    }
}

impl HostPace for HostFiles {
    fn turn(&self, host_sha256: String) -> BoxFuture<Result<Box<dyn HostTurn>, String>> {
        let dir = self.dir.clone();
        Box::pin(async move {
            crate::runtime::ensure_private_dir(&dir).map_err(|e| e.to_string())?;
            let mut file = crate::runtime::private_options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(dir.join(host_sha256))
                .map_err(|e| format!("its file cannot be opened: {e}"))?;
            loop {
                match file.try_lock() {
                    Ok(()) => break,
                    Err(TryLockError::WouldBlock) => tokio::time::sleep(LOOK).await,
                    Err(TryLockError::Error(e)) => {
                        return Err(format!("its file cannot be locked: {e}"));
                    }
                }
            }
            let mut bytes = Vec::new();
            Read::by_ref(&mut file)
                .take(TEXT_MAX)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("its file cannot be read: {e}"))?;
            let before = String::from_utf8_lossy(&bytes).into_owned();
            let mut turn = Turn { file, before };
            // Written over at once, so that the whole wait ends: read again
            // after it, the same words would ask for another.
            if !turn.before.is_empty() && ago(&turn.before).is_none() {
                turn.asked()?;
                turn.before = now().to_string();
            }
            Ok(Box::new(turn) as Box<dyn HostTurn>)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn turn(files: &HostFiles) -> Box<dyn HostTurn> {
        files.turn("ab".into()).await.unwrap()
    }

    #[tokio::test]
    async fn a_turn_ends_when_it_is_let_go_and_says_how_long_ago() {
        let dir = tempfile::tempdir().unwrap();
        let files = HostFiles::new(dir.path());
        let mut first = turn(&files).await;
        assert_eq!(first.since_last(), None, "never asked");
        first.asked().unwrap();
        let second = files.turn("ab".into());
        assert!(
            tokio::time::timeout(Duration::from_millis(200), second)
                .await
                .is_err(),
            "the host's turn is taken"
        );
        drop(first);
        let ago = turn(&files).await.since_last().unwrap();
        assert!(ago >= Duration::from_millis(200), "{ago:?}");
    }

    #[tokio::test]
    async fn a_request_that_never_left_leaves_the_time_before() {
        let dir = tempfile::tempdir().unwrap();
        let files = HostFiles::new(dir.path());
        let mut first = turn(&files).await;
        first.asked().unwrap();
        first.not_asked();
        drop(first);
        assert_eq!(turn(&files).await.since_last(), None);
    }

    #[tokio::test]
    async fn a_time_that_makes_no_sense_means_the_whole_wait() {
        let dir = tempfile::tempdir().unwrap();
        let files = HostFiles::new(dir.path());
        drop(turn(&files).await);
        let file = dir.path().join("host-pace/ab");
        let ahead = (now() + 3_600_000_000_000).to_string();
        for text in ["soon", "-1", ahead.as_str(), "\u{0}\u{0}"] {
            std::fs::write(&file, text).unwrap();
            let ago = turn(&files).await.since_last().unwrap();
            assert!(ago < Duration::from_millis(500), "{text}: {ago:?}");
            // The wait goes by: it is not asked for anew each time.
            tokio::time::sleep(Duration::from_millis(20)).await;
            let later = turn(&files).await.since_last().unwrap();
            assert!(later >= Duration::from_millis(20), "{text}: {later:?}");
        }
    }
}
