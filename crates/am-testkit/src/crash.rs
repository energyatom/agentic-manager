//! Kill -9 helpers for the crash-resume tests (epic 3 story 9, AD-8): a
//! child process re-executed from the current test binary, held at a named
//! point (a marker file written, then parked), and killed with SIGKILL
//! (`Child::kill`) once the marker exists. Kills at random times would be
//! flaky; a hold lands exactly after the transition the test names.
//!
//! Test tooling only: the `agentic` binary never depends on am-testkit.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A child process running one test of the current test binary.
pub struct CrashChild {
    child: Child,
    test: String,
    output: Arc<Mutex<Vec<u8>>>,
}

impl CrashChild {
    /// Re-executes the current test binary with `--exact <test> --nocapture
    /// --test-threads=1` and `env` added to this process's environment.
    pub fn spawn(test: &str, env: &[(&str, String)]) -> CrashChild {
        let exe = std::env::current_exe().expect("the current test binary");
        let mut cmd = Command::new(exe);
        cmd.args(["--exact", test, "--nocapture", "--test-threads=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("the child test process starts");
        let output = Arc::new(Mutex::new(Vec::new()));
        // Drain both pipes, so a chatty child never blocks on a full pipe.
        for mut pipe in [
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let output = output.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    output
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .extend_from_slice(&buf[..n]);
                }
            });
        }
        CrashChild {
            child,
            test: test.to_string(),
            output,
        }
    }

    /// What the child has printed so far, stdout and stderr together.
    pub fn output(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap_or_else(|p| p.into_inner())).into_owned()
    }

    /// Waits for `marker` (panics when the child exits first or `within`
    /// passes), then kills the child with SIGKILL and reaps it.
    pub fn kill_when(&mut self, marker: &Path, within: Duration) {
        let started = Instant::now();
        loop {
            if marker.exists() {
                break;
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                // The marker may have been written just before it exited.
                if marker.exists() {
                    break;
                }
                panic!(
                    "the child `{}` ended ({status}) before its hold point {}:\n{}",
                    self.test,
                    marker.display(),
                    self.output()
                );
            }
            if started.elapsed() > within {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!(
                    "the child `{}` never reached its hold point {} within {within:?}:\n{}",
                    self.test,
                    marker.display(),
                    self.output()
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Story 3.11: the child's process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Story 3.11: waits up to `within` for the child to exit and gives its
    /// status; `None` when it is still running then (it is left running).
    pub fn wait_exit(&mut self, within: Duration) -> Option<std::process::ExitStatus> {
        let started = Instant::now();
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status);
            }
            if started.elapsed() > within {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Story 3.11: whether the child is still running.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Waits for the child to exit and panics unless it succeeded within
    /// `within`.
    pub fn wait_success(mut self, within: Duration) {
        let started = Instant::now();
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                assert!(
                    status.success(),
                    "the child `{}` failed ({status}):\n{}",
                    self.test,
                    self.output()
                );
                return;
            }
            if started.elapsed() > within {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!(
                    "the child `{}` did not end within {within:?}:\n{}",
                    self.test,
                    self.output()
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Holds at the `n`-th journal commit (a commit probe's count, from 1).
pub struct HoldAfterCommit {
    n: u64,
    marker: PathBuf,
}

impl HoldAfterCommit {
    pub fn new(n: u64, marker: PathBuf) -> HoldAfterCommit {
        HoldAfterCommit { n, marker }
    }

    /// At the `n`-th commit, holds here for ever ([`hold_here`]).
    pub fn on_commit(&self, k: u64) {
        if k == self.n {
            hold_here(&self.marker);
        }
    }
}

/// Writes `marker`, then parks this thread for ever: the parent kills the
/// process here.
pub fn hold_here(marker: &Path) -> ! {
    std::fs::write(marker, b"held").expect("the hold's marker is written");
    loop {
        std::thread::park();
    }
}
