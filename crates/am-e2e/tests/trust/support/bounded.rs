//! Story 3.12: a time bound that load cannot break. The RULE-12 tests that
//! prove the redactor is linear on hostile input (a quadratic scan of a
//! megabyte took about 18 minutes in review) used fixed wall-clock bounds of
//! 2 and 5 s, with 7 to 30 times headroom on a quiet Mac; under two
//! concurrent `just check` runs they failed (2026-12-03). Here the hostile
//! input is timed against a benign input of the same size through the same
//! code, best of three each, interleaved, so load slows both alike. A
//! quadratic scan is thousands of times slower than its benign twin; a
//! linear one is within a small factor. A hang guard still stops the test.
//!
//! The Opus part's review of this change (2026-12-03): a ratio alone would
//! pass a regression that makes the benign twin slow too (a scan that is
//! quadratic in the input's size whatever it holds), so the hostile time
//! also has an absolute ceiling, [`CEILING`]: 30 s for one run, 40 to 500
//! times the measured 0.06 to 0.72 s, and still about 36 times below the
//! review's 18-minute quadratic megabyte. Both must hold.
#![allow(dead_code)]

use std::time::{Duration, Instant};

/// How much slower than its benign twin the hostile input may be.
pub const RATIO: u32 = 50;
/// The benign time is counted as at least this, so a very fast twin does
/// not make the bound tighter than the timer and scheduler can show.
pub const FLOOR: Duration = Duration::from_millis(20);
/// The most the best hostile run may take, whatever its twin took.
pub const CEILING: Duration = Duration::from_secs(30);
/// The work never runs longer than this (a hang, not a slow run).
pub const HANG_GUARD: Duration = Duration::from_secs(120);

/// Runs `hostile` and `benign` three times each, interleaved, on their own
/// thread; panics when the best hostile time is more than [`RATIO`] times
/// the best benign time (at least [`FLOOR`]) or more than [`CEILING`], or
/// when the whole run is not done within [`HANG_GUARD`]. Returns the last
/// hostile result.
pub fn linear_against<T: Send + 'static>(
    what: &str,
    hostile: impl Fn() -> T + Send + 'static,
    benign: impl Fn() + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut best_hostile, mut best_benign) = (Duration::MAX, Duration::MAX);
        let mut last = None;
        for _ in 0..3 {
            let t = Instant::now();
            benign();
            best_benign = best_benign.min(t.elapsed());
            let t = Instant::now();
            let out = hostile();
            best_hostile = best_hostile.min(t.elapsed());
            last = Some(out);
        }
        let _ = tx.send((last, best_hostile, best_benign));
    });
    let (last, hostile, benign) = rx
        .recv_timeout(HANG_GUARD)
        .unwrap_or_else(|_| panic!("{what}: not done within {HANG_GUARD:?}"));
    assert!(
        hostile <= CEILING,
        "{what}: {hostile:?}, more than the {CEILING:?} ceiling: not linear"
    );
    let bound = benign.max(FLOOR) * RATIO;
    assert!(
        hostile <= bound,
        "{what}: {hostile:?}, more than {RATIO} times its benign twin ({benign:?}): not linear"
    );
    last.expect("three runs")
}
