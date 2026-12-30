//! The stop of a run held by this process, and the ask that reaches it
//! (epic 3 story 11; AD-20 as amended 2026-12-02, AD-47; owner answer Q1:
//! "a graceful stop signal only, never a force-kill").
//!
//! - [`Watcher`] (plan D8): `agentic run` and `agentic resume` install one
//!   at their start. SIGINT, SIGTERM, SIGHUP or SIGQUIT (the set 3.4's gate
//!   already answers) cancels the run's token, after recording how the stop
//!   was asked for (`agentic stop` for SIGTERM, `interrupt` otherwise), and
//!   the engine commits the stop at its next safe point.
//! - [`ask_holder`] (plan D9): `agentic stop`'s one graceful signal, SIGTERM
//!   sent once with `/bin/kill`, never SIGKILL and never again. The caller
//!   chose the process by the project's lock.
//!
//! Review round 1 (2026-12-02):
//! - R2: once its watcher listens, the holder marks its lock record with
//!   its command and `stoppable` ([`Watcher::mark`]); `agentic stop` asks no
//!   other holder.
//! - R4: [`started_by`] reads the holder's real start time (`ps -o
//!   lstart=`) right before the signal.
//! - R5 (AD-47): listening, the start-time check and the signal are macOS
//!   only; elsewhere nothing is installed (so nothing is marked stoppable)
//!   and the ask says "not supported on this platform yet".
//!
//! DR-250 (owner, 2026-12-13): a further Ctrl-C while stopping only prints
//! that the stop is under way ([`say_on_repeat`], `agentic serve`'s too).

use am_engine::stop::{StopAsk, StopBy};
use tokio_util::sync::CancellationToken;

/// DR-250: what a further Ctrl-C prints while stopping (owner's words).
#[cfg(target_os = "macos")]
const STILL_STOPPING: &str = "agentic: Stopping safely, please wait…\n";

/// DR-250: after a first stop signal, prints [`STILL_STOPPING`] to stderr for
/// every Ctrl-C that follows, and does nothing else. It never panics (stderr
/// may be closed, after SIGHUP) and never waits for a reader: the write is on
/// a thread of its own, its failure ignored.
#[cfg(target_os = "macos")]
pub async fn say_on_repeat(mut int: tokio::signal::unix::Signal) {
    while int.recv().await.is_some() {
        let _ = std::thread::Builder::new().spawn(|| {
            use std::io::Write;
            let _ = std::io::stderr().write_all(STILL_STOPPING.as_bytes());
        });
    }
}

/// The project this process holds, once marked (the stop request is read
/// from its runtime folder).
type Held = std::sync::Arc<std::sync::Mutex<Option<am_domain::RuntimeLayout>>>;

/// A run's stop watcher: its token and the ask the engine records.
///
/// Owner answer of 2026-12-02 (verbatim): "Only a signal sent by agentic
/// stop ends a run for good and is recorded as my stop. Any other signal,
/// including Ctrl-C, SIGHUP and plain SIGTERM, leaves the run interrupted
/// and resumable, as in 3.9". A SIGTERM is asked as `agentic stop` only
/// when `agentic stop`'s request for this process, its start time and the
/// run it drives is taken ([`am_store::take_stop_request`]); every other
/// signal is asked as an interrupt, which the engine answers by leaving
/// the run interrupted.
pub(crate) struct Watcher {
    token: CancellationToken,
    ask: StopAsk,
    held: Held,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Watcher {
    /// Installs the watcher for the four signals; must run inside a tokio
    /// runtime. When one cannot be listened for, none is (the token is then
    /// never cancelled by a signal, and the default action applies).
    pub(crate) fn install() -> Watcher {
        let token = CancellationToken::new();
        let ask = StopAsk::new();
        let held: Held = Default::default();
        let task = listen(token.clone(), ask.clone(), held.clone());
        Watcher {
            token,
            ask,
            held,
            task,
        }
    }

    /// The token the run (and the queued runs after it) is driven with.
    pub(crate) fn token(&self) -> CancellationToken {
        self.token.clone()
    }

    /// The ask the engine reads when it commits the stop.
    pub(crate) fn ask(&self) -> StopAsk {
        self.ask.clone()
    }

    /// How the stop was asked for, once it was.
    pub(crate) fn asked(&self) -> Option<StopBy> {
        self.ask.asked()
    }

    /// Whether the watcher listens (a signal is then a graceful stop).
    pub(crate) fn listening(&self) -> bool {
        self.task.is_some()
    }

    /// Review R2: marks the lock record of the project this process holds
    /// with `role` and stoppable, once the watcher listens; a watcher that
    /// does not listen marks nothing, so `agentic stop` never asks this
    /// process. Best effort: a record that cannot be marked only means the
    /// process is not asked (it is never signalled unmarked).
    pub(crate) fn mark(&self, layout: &am_domain::RuntimeLayout, role: am_store::HolderRole) {
        if self.listening() {
            *self.held.lock().unwrap_or_else(|p| p.into_inner()) = Some(layout.clone());
            let _ = am_store::mark_holder(layout, role);
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// Story 12.31 (DR-550): what a load or a test in a terminal is while it
/// holds the project: named in the lock record, and asked by `agentic stop`
/// as a run is. Only SIGTERM is listened for, so Ctrl-C ends the process as
/// it always did.
///
/// Must run inside a tokio runtime, and after the load's stop mark was taken:
/// a stop that comes sooner would be older than the mark. It listens until
/// the process ends, because once a process has listened for SIGTERM the
/// system no longer ends it on one. Best effort, as [`Watcher::mark`].
pub(crate) fn watch_a_load(
    layout: &am_domain::RuntimeLayout,
    role: am_store::HolderRole,
    source: &str,
) {
    let listens = listen_for_a_load(layout.clone());
    let _ = am_store::mark_source_holder(layout, role, source, listens);
}

/// `agentic stop`'s request ends the load or the test as Stop everything
/// does. Any other SIGTERM ends the process, as it would with nothing
/// listening. Whether it listens.
#[cfg(target_os = "macos")]
fn listen_for_a_load(layout: am_domain::RuntimeLayout) -> bool {
    use tokio::signal::unix::{SignalKind, signal};
    let Ok(mut term) = signal(SignalKind::terminate()) else {
        return false;
    };
    tokio::spawn(async move {
        let pid = std::process::id();
        while term.recv().await.is_some() {
            let asked = am_store::lock_holder(&layout)
                .filter(|h| h.pid == pid)
                .and_then(|h| am_store::take_serve_stop_request(&layout, pid, &h.started_at));
            if asked.is_none() {
                // 128 + SIGTERM, as a shell reports it.
                std::process::exit(143);
            }
            am_engine::sources::stop_loads();
        }
    });
    true
}

#[cfg(not(target_os = "macos"))]
fn listen_for_a_load(_layout: am_domain::RuntimeLayout) -> bool {
    false
}

/// `agentic stop`'s request for this process and the run it drives, if it
/// is there: taken (used up), its nonce returned (review round 2, N1).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn owners_stop(held: &Held, ask: &StopAsk) -> Option<String> {
    let layout = held.lock().unwrap_or_else(|p| p.into_inner()).clone()?;
    let run = ask.driving()?;
    let pid = std::process::id();
    let record = am_store::lock_holder(&layout).filter(|h| h.pid == pid)?;
    am_store::take_stop_request(&layout, pid, &record.started_at, &run)
}

#[cfg(target_os = "macos")]
fn listen(
    token: CancellationToken,
    ask: StopAsk,
    held: Held,
) -> Option<tokio::task::JoinHandle<()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut term), Ok(mut int), Ok(mut hup), Ok(mut quit)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
        signal(SignalKind::quit()),
    ) else {
        return None;
    };
    Some(tokio::spawn(async move {
        let nonce = tokio::select! {
            _ = term.recv() => owners_stop(&held, &ask),
            _ = int.recv() => None,
            _ = hup.recv() => None,
            _ = quit.recv() => None,
        };
        match nonce {
            Some(nonce) => ask.ask_with_nonce(nonce),
            None => ask.ask(StopBy::Interrupt),
        }
        token.cancel();
        say_on_repeat(int).await;
    }))
}

#[cfg(not(target_os = "macos"))]
fn listen(
    _token: CancellationToken,
    _ask: StopAsk,
    _held: Held,
) -> Option<tokio::task::JoinHandle<()>> {
    None
}

/// Review R4: whether `pid` may be signalled at all: never pid 0 or 1,
/// never one that does not fit an i32, never this process.
pub(crate) fn signallable(pid: u32) -> Result<(), String> {
    if pid <= 1 || i32::try_from(pid).is_err() {
        return Err(format!("process {pid} is never asked to stop"));
    }
    if pid == std::process::id() {
        return Err("this process holds the project itself, so it is not signalled".into());
    }
    Ok(())
}

/// Review round 2, N3: `ps -o lstart=`'s local wall-clock time (for
/// example `Wed Dec  2 04:46:22 2026`) as an instant in `tz`. A wall time
/// that happens twice (the autumn clock change) is the later instant, so a
/// genuine holder is never judged started after its record by an hour; one
/// that never happens (the spring gap) is `None`.
pub fn lstart_instant(text: &str, tz: &jiff::tz::TimeZone) -> Option<jiff::Timestamp> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let dt = jiff::fmt::strtime::parse("%a %b %d %H:%M:%S %Y", &text)
        .ok()?
        .to_datetime()
        .ok()?;
    let ambiguous = tz.to_ambiguous_timestamp(dt);
    if matches!(ambiguous.offset(), jiff::tz::AmbiguousOffset::Gap { .. }) {
        return None;
    }
    ambiguous.later().ok()
}

/// Review R4: the real start time of `pid` (`/bin/ps -o lstart=`, read in
/// the C locale and this Mac's time zone), checked against the start time
/// its lock record holds: a process that started after the record was
/// written is not the one that wrote it (a reused pid, or a forged
/// record). `Err` in words, also when the start time cannot be read.
#[cfg(target_os = "macos")]
pub(crate) fn started_by(pid: u32, recorded: &str) -> Result<(), String> {
    let recorded: jiff::Timestamp = recorded.parse().map_err(|_| {
        format!("its lock record's start time `{recorded}` is not a time, so process {pid} is not signalled")
    })?;
    let out = std::process::Command::new("/bin/ps")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("the start time of process {pid} cannot be read: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !out.status.success() || text.is_empty() {
        return Err(format!(
            "the start time of process {pid} cannot be read (it may have ended)"
        ));
    }
    let started = lstart_instant(&text, &jiff::tz::TimeZone::system()).ok_or_else(|| {
        format!("the start time of process {pid} (`{text}`) cannot be read as a time")
    })?;
    if started > recorded {
        return Err(format!(
            "process {pid} started after its lock record was written (at {recorded}), so it is not the process that holds the project"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn started_by(_pid: u32, _recorded: &str) -> Result<(), String> {
    Err("asking a process to stop is not supported on this platform yet".into())
}

/// Sends the process `pid` one SIGTERM (owner Q1: graceful only, never a
/// force-kill, never escalated). `Err` in words when it could not be sent.
#[cfg(target_os = "macos")]
pub(crate) fn ask_holder(pid: u32) -> Result<(), String> {
    signallable(pid)?;
    let status = std::process::Command::new("/bin/kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("the stop signal could not be sent: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "the stop signal could not be sent to process {pid} (`kill` exited {status})"
        ))
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn ask_holder(_pid: u32) -> Result<(), String> {
    Err("asking a process to stop is not supported on this platform yet".into())
}
