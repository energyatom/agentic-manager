//! Shared execution limits per Account (epic 3 story 8; AD-19, AD-40; owner
//! Q2, Q3): one registry per process, shared by every run through
//! [`crate::run::RunPlan::limits`], keyed by Account id. For each Account:
//!
//! - a concurrency limit: 1 for an Account on this Mac (a reserved local or
//!   keyless loopback Account: "three branches on one local server queue
//!   there"), 4 for any other;
//! - a token bucket of 60 requests a minute with a burst of 10 (none for an
//!   Account on this Mac), which a `Retry-After` pauses for every run;
//! - a circuit breaker: 5 transient failures in a row, from any runs, open
//!   it for 30 s; then one probe goes through, and its answer closes it (a
//!   transient failure opens it again).
//!
//! A turn waits on its Account here before it reserves (owner Q3), so no
//! money is held while it waits. The constants are code, not config
//! (Deferred: per-Account settings). Nothing is shared across processes
//! (AD-19, v1.x).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

/// The longest backoff between two tries (full jitter's cap).
const BACKOFF_CAP: Duration = Duration::from_secs(30);
/// The first backoff's ceiling, doubled per retry.
const BACKOFF_BASE: Duration = Duration::from_secs(1);
/// Calls at once on an Account on this Mac, and on any other.
const LOCAL_CONCURRENCY: usize = 1;
const OTHER_CONCURRENCY: usize = 4;
/// The token bucket: requests a minute, and the burst.
const BUCKET_PER_MINUTE: f64 = 60.0;
const BUCKET_BURST: f64 = 10.0;
/// Transient failures in a row that open the breaker, and how long it stays
/// open before its one probe.
const BREAKER_FAILURES: u32 = 5;
const BREAKER_OPEN: Duration = Duration::from_secs(30);

/// Where a backoff's wait is drawn from: full jitter, a wait in
/// `[0, ceiling]`. Tests pin it.
pub trait Jitter: Send + Sync {
    fn below(&self, ceiling: Duration) -> Duration;
}

/// The shipped jitter: drawn from a v4 UUID's random bytes (am-engine's own
/// dependency; no new crate).
struct Drawn;

impl Jitter for Drawn {
    fn below(&self, ceiling: Duration) -> Duration {
        let bytes = *uuid::Uuid::new_v4().as_bytes();
        let mut eight = [0u8; 8];
        eight.copy_from_slice(&bytes[..8]);
        let fraction = u64::from_le_bytes(eight) as f64 / u64::MAX as f64;
        ceiling.mul_f64(fraction.clamp(0.0, 1.0))
    }
}

/// What a try's answer tells the breaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The provider answered (a reply, a refusal, a non-transient error).
    Answered,
    /// A transient failure (network, 429, 5xx…).
    Transient,
    /// No answer within the per-call limit.
    TimedOut,
    /// Cancelled: tells nothing.
    Cancelled,
}

struct Account {
    permits: Arc<Semaphore>,
    state: Mutex<State>,
}

struct State {
    /// `None` on an Account on this Mac: no bucket.
    tokens: Option<f64>,
    refilled: Instant,
    paused_until: Option<Instant>,
    failures: u32,
    open_until: Option<Instant>,
    probing: bool,
}

/// The per-process registry (AD-19).
pub struct ExecLimits {
    jitter: Arc<dyn Jitter>,
    accounts: Mutex<HashMap<String, Arc<Account>>>,
    /// Held while a start checks the workflow's active run and writes its
    /// run (or queues it), so two starts in this process never both run.
    starting: Mutex<()>,
}

/// A call's place on its Account: held while the call is in flight.
pub(crate) struct Slot {
    _permit: OwnedSemaphorePermit,
}

impl ExecLimits {
    /// The registry with the drawn jitter.
    pub fn new() -> Arc<ExecLimits> {
        ExecLimits::with_jitter(Arc::new(Drawn))
    }

    /// The registry with `jitter` (tests pin it).
    pub fn with_jitter(jitter: Arc<dyn Jitter>) -> Arc<ExecLimits> {
        Arc::new(ExecLimits {
            jitter,
            accounts: Mutex::new(HashMap::new()),
            starting: Mutex::new(()),
        })
    }

    /// The process's start lock (AD-19: one active run per workflow).
    pub(crate) fn start_lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.starting.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn account(&self, id: &str, local: bool) -> Arc<Account> {
        let mut all = self.accounts.lock().unwrap_or_else(|p| p.into_inner());
        all.entry(id.to_string())
            .or_insert_with(|| {
                Arc::new(Account {
                    permits: Arc::new(Semaphore::new(if local {
                        LOCAL_CONCURRENCY
                    } else {
                        OTHER_CONCURRENCY
                    })),
                    state: Mutex::new(State {
                        tokens: (!local).then_some(BUCKET_BURST),
                        refilled: Instant::now(),
                        paused_until: None,
                        failures: 0,
                        open_until: None,
                        probing: false,
                    }),
                })
            })
            .clone()
    }

    /// The wait before retry `n` (1 for the first retry): full jitter under
    /// `min(30 s, 1 s × 2^(n-1))`.
    pub(crate) fn backoff(&self, n: u32) -> Duration {
        let ceiling = BACKOFF_BASE
            .checked_mul(1u32 << n.saturating_sub(1).min(16))
            .unwrap_or(BACKOFF_CAP)
            .min(BACKOFF_CAP);
        self.jitter.below(ceiling).min(ceiling)
    }

    /// Waits for a place on `account`: past any `Retry-After` pause, a
    /// token from its bucket and a free slot. The caller races it against
    /// its deadline and cancel; nothing is reserved while it waits.
    pub(crate) async fn acquire(&self, account: &str, local: bool) -> Slot {
        let acct = self.account(account, local);
        loop {
            if let Some(until) = self.wait_needed(&acct) {
                tokio::time::sleep_until(until).await;
                continue;
            }
            let permit = acct
                .permits
                .clone()
                .acquire_owned()
                .await
                .expect("the semaphore is never closed");
            // A pause or an empty bucket that came while it waited for its
            // slot: give the slot back and wait again.
            match self.take_token(&acct) {
                Ok(()) => return Slot { _permit: permit },
                Err(until) => {
                    drop(permit);
                    tokio::time::sleep_until(until).await;
                }
            }
        }
    }

    fn wait_needed(&self, acct: &Account) -> Option<Instant> {
        let state = acct.state.lock().unwrap_or_else(|p| p.into_inner());
        state.paused_until.filter(|until| *until > Instant::now())
    }

    /// Takes one request from the bucket, or says until when to wait.
    fn take_token(&self, acct: &Account) -> Result<(), Instant> {
        let mut state = acct.state.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if let Some(until) = state.paused_until.filter(|until| *until > now) {
            return Err(until);
        }
        let elapsed = now.duration_since(state.refilled).as_secs_f64();
        state.refilled = now;
        let Some(tokens) = state.tokens.as_mut() else {
            return Ok(());
        };
        *tokens = (*tokens + elapsed * BUCKET_PER_MINUTE / 60.0).min(BUCKET_BURST);
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            return Ok(());
        }
        let missing = 1.0 - *tokens;
        Err(now + Duration::from_secs_f64(missing * 60.0 / BUCKET_PER_MINUTE))
    }

    /// A `Retry-After`: `account` sends nothing, from any run, until `for`
    /// has passed.
    pub(crate) fn pause(&self, account: &str, local: bool, wait: Duration) {
        let acct = self.account(account, local);
        let mut state = acct.state.lock().unwrap_or_else(|p| p.into_inner());
        let until = Instant::now() + wait;
        state.paused_until = Some(state.paused_until.map_or(until, |u| u.max(until)));
    }

    /// Whether `account`'s breaker lets a try through now: `None` while it
    /// is open (or its one probe is in flight), else a [`Pass`] for the try,
    /// which is the probe when the breaker has been open for 30 s. A probe
    /// pass dropped without an answer frees the probe (review R3), so the
    /// next try after it may probe.
    pub(crate) fn admits(&self, account: &str, local: bool) -> Option<Pass> {
        let acct = self.account(account, local);
        let mut state = acct.state.lock().unwrap_or_else(|p| p.into_inner());
        let probe = match state.open_until {
            None => false,
            Some(until) if Instant::now() >= until && !state.probing => {
                state.probing = true;
                true
            }
            Some(_) => return None,
        };
        drop(state);
        Some(Pass {
            account: acct,
            probe,
        })
    }
}

/// A try the breaker let through (see [`ExecLimits::admits`]).
pub(crate) struct Pass {
    account: Arc<Account>,
    probe: bool,
}

impl Pass {
    /// What the try told the breaker. Only the probe's answer closes or
    /// re-opens an open breaker; a stale answer from a try let through
    /// before it opened changes nothing while it is open (review R3).
    pub(crate) fn record(mut self, answer: Answer) {
        let mut state = self.account.state.lock().unwrap_or_else(|p| p.into_inner());
        let probe = std::mem::take(&mut self.probe);
        if probe {
            state.probing = false;
        }
        let open = state.open_until.is_some();
        match answer {
            Answer::Answered if probe || !open => {
                state.failures = 0;
                state.open_until = None;
            }
            Answer::Transient if probe => {
                state.open_until = Some(Instant::now() + BREAKER_OPEN);
            }
            Answer::Transient if !open => {
                state.failures = state.failures.saturating_add(1);
                if state.failures >= BREAKER_FAILURES {
                    state.failures = 0;
                    state.open_until = Some(Instant::now() + BREAKER_OPEN);
                }
            }
            Answer::TimedOut if probe => {
                state.open_until = Some(Instant::now() + BREAKER_OPEN);
            }
            _ => {}
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        if self.probe {
            let mut state = self.account.state.lock().unwrap_or_else(|p| p.into_inner());
            state.probing = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Top;
    impl Jitter for Top {
        fn below(&self, ceiling: Duration) -> Duration {
            ceiling
        }
    }

    #[test]
    fn the_backoff_doubles_to_its_cap() {
        let l = ExecLimits::with_jitter(Arc::new(Top));
        let waits: Vec<u64> = (1..=7).map(|n| l.backoff(n).as_secs()).collect();
        assert_eq!(waits, vec![1, 2, 4, 8, 16, 30, 30]);
        assert!(ExecLimits::new().backoff(3) <= Duration::from_secs(4));
    }

    #[tokio::test(start_paused = true)]
    async fn a_cloud_bucket_allows_its_burst_then_one_a_second() {
        let l = ExecLimits::with_jitter(Arc::new(Top));
        let t0 = Instant::now();
        for _ in 0..10 {
            drop(l.acquire("cloud", false).await);
        }
        assert_eq!(Instant::now(), t0, "the burst of 10 waits for nothing");
        drop(l.acquire("cloud", false).await);
        assert!(Instant::now() - t0 >= Duration::from_millis(999));
    }
}
