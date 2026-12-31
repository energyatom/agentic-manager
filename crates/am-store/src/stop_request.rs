//! The stop request (story 3.11, owner answer of 2026-12-02, verbatim:
//! "Only a signal sent by agentic stop ends a run for good and is recorded
//! as my stop. ... The stop marker is owner-only, tied to the run and
//! process, and single-use."):
//!
//! - [`write_stop_request`]: `agentic stop` writes it before its SIGTERM,
//!   at [`RuntimeLayout::stop_request`] (the project's runtime folder),
//!   created new and owner-only (0600), never through a link (whatever is
//!   at the place, a link or an old request, is removed first), naming the
//!   target pid, the holder's start time (its lock record's), the run ids
//!   and a nonce.
//! - [`take_stop_request`]: the holder, on SIGTERM. The request is consumed
//!   first (renamed away, atomically: only one taker), then accepted only
//!   when it is a regular file (not a link), owner-only, owned by the user
//!   who owns the project's lock file, written within the last 60 s, and
//!   names this pid, this start time and a run this process drives; it is
//!   removed either way. Anything else is no stop request: the signal is
//!   then an interrupt.

use std::path::PathBuf;

use am_domain::RuntimeLayout;

use crate::StoreError;

/// How old a stop request may be when it is taken.
const FRESH_S: u64 = 60;

/// What a stop request names (plan, owner answer of 2026-12-02).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopRequest {
    /// The process asked to stop.
    pub pid: u32,
    /// Its lock record's start time.
    pub started_at: String,
    /// The runs it was asked to stop.
    pub runs: Vec<String>,
    /// A fresh value per request.
    pub nonce: String,
}

impl StopRequest {
    fn to_text(&self) -> String {
        format!(
            "pid: {}\nstarted: {}\nruns: {}\nnonce: {}\n",
            self.pid,
            self.started_at,
            self.runs.join(","),
            self.nonce
        )
    }

    fn parse(text: &str) -> Option<StopRequest> {
        let field = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix(": "))
                .map(str::to_string)
        };
        let runs: Vec<String> = field("runs")?
            .split(',')
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .collect();
        let nonce = field("nonce")?;
        if nonce.is_empty() {
            return None;
        }
        Some(StopRequest {
            pid: field("pid")?.parse().ok()?,
            started_at: field("started")?,
            runs,
            nonce,
        })
    }
}

/// Writes `req` for its pid, owner-only and never through a link; its path.
#[cfg(unix)]
pub fn write_stop_request(
    layout: &RuntimeLayout,
    req: &StopRequest,
) -> Result<PathBuf, StoreError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let path = layout.stop_request(req.pid);
    let io = |what: &str, e| StoreError::io(format!("cannot {what} {}", path.display()), e);
    match std::fs::symlink_metadata(&path) {
        Ok(_) => std::fs::remove_file(&path).map_err(|e| io("replace", e))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io("read", e)),
    }
    // `create_new` refuses anything at the place, a link included.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| io("create", e))?;
    file.write_all(req.to_text().as_bytes())
        .map_err(|e| io("write", e))?;
    file.sync_all().map_err(|e| io("write", e))?;
    Ok(path)
}

#[cfg(not(unix))]
pub fn write_stop_request(
    _layout: &RuntimeLayout,
    _req: &StopRequest,
) -> Result<PathBuf, StoreError> {
    Err(StoreError::Unsupported)
}

/// Takes the stop request for `pid` at most once: its nonce only when it
/// is the owner's request for this process (`started_at`) and `run`
/// (review round 2, N1: the nonce is audited with the stop). It is
/// consumed before it is read, and removed either way.
#[cfg(unix)]
pub fn take_stop_request(
    layout: &RuntimeLayout,
    pid: u32,
    started_at: &str,
    run: &str,
) -> Option<String> {
    take_if(layout, pid, started_at, &|runs| {
        runs.iter().any(|r| r == run)
    })
}

/// Story 4.1 (AD-20): the serve holder's take. `agentic stop` against
/// `agentic serve` asks it to stop every run it drives and to start nothing
/// more until it restarts, so the request is taken whatever runs it names;
/// every other check is [`take_stop_request`]'s. Story 12.31: a load or a
/// test in a terminal takes it the same way, as a test has no run to name.
#[cfg(unix)]
pub fn take_serve_stop_request(
    layout: &RuntimeLayout,
    pid: u32,
    started_at: &str,
) -> Option<String> {
    take_if(layout, pid, started_at, &|_| true)
}

#[cfg(not(unix))]
pub fn take_serve_stop_request(
    _layout: &RuntimeLayout,
    _pid: u32,
    _started_at: &str,
) -> Option<String> {
    None
}

#[cfg(unix)]
fn take_if(
    layout: &RuntimeLayout,
    pid: u32,
    started_at: &str,
    names: &dyn Fn(&[String]) -> bool,
) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let path = layout.stop_request(pid);
    let taken = layout
        .dir()
        .join(format!("stop-{pid}.taken-{}", std::process::id()));
    // Consumed first: a rename is atomic, so only one taker gets it.
    if std::fs::rename(&path, &taken).is_err() {
        return None;
    }
    let accepted = (|| {
        let meta = std::fs::symlink_metadata(&taken).ok()?;
        if !meta.file_type().is_file() || meta.mode() & 0o077 != 0 {
            return None;
        }
        let owner = std::fs::metadata(layout.lock()).ok()?.uid();
        if meta.uid() != owner {
            return None;
        }
        let age = meta.modified().ok()?.elapsed().ok()?;
        if age.as_secs() > FRESH_S {
            return None;
        }
        let req = StopRequest::parse(&std::fs::read_to_string(&taken).ok()?)?;
        (req.pid == pid && req.started_at == started_at && names(&req.runs)).then_some(req.nonce)
    })();
    let _ = std::fs::remove_file(&taken);
    accepted
}

#[cfg(not(unix))]
pub fn take_stop_request(
    _layout: &RuntimeLayout,
    _pid: u32,
    _started_at: &str,
    _run: &str,
) -> Option<String> {
    None
}
