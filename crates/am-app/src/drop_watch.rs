//! Story 4.32 (4.7b; AD-39, AD-30, AD-16): `agentic serve` watches each
//! Local Repository Source's drop folder and starts story 4.7's loads
//! itself.
//!
//! - The Sources come from the project's config as it was when the watch
//!   started (a changed config takes effect at the next start: AD-16, no
//!   silent reload). A config that does not load watches nothing, and says
//!   so once.
//! - Each drop folder (made owner-only when missing) is watched with notify,
//!   not recursively; every folder is also looked at on a periodic rescan,
//!   and once at the start, so a file dropped while the watch was stopped
//!   is loaded. Events are debounced; a file still being written is looked
//!   at again once it settles.
//! - A load starts only when a file is waiting (its content neither loaded
//!   nor failed for good, and not held). It is the app's load (`System`,
//!   origin `trigger`), so Stop everything holds it (also one that could not
//!   be saved, for as long as the scheduler holds: story 12.30) and the
//!   Source's daily limit counts it, through 4.7's load and its confinement
//!   unchanged: no link is followed, nothing outside the drop folder is read.
//! - Review round 1: a file over the Source's bytes a load is not waiting
//!   (the status counts it as too large). After a load that left nothing
//!   for a later one, no load starts until a new file waits; a file that
//!   failed for a cause outside it is tried again after 1 minute, then a
//!   wait that doubles up to 1 hour. A folder still settling is looked at
//!   again on its own, its wait doubling up to 1 minute.
//! - The watch prints one summary line per load (counts and the run id;
//!   never a file name, which is untrusted).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use am_engine::scheduler::UnsavedStop;
use notify::Watcher;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::extract::IsolatedCommand;
use crate::runtime::Places;

/// The periodic rescan of `agentic serve`'s watch.
pub const RESCAN: Duration = Duration::from_secs(60);
/// How long the watch waits after an event before it looks.
pub const DEBOUNCE: Duration = Duration::from_millis(500);

/// What the watch runs with.
pub struct WatchParts {
    pub places: Places,
    /// The project folder (its config is read once, at the start).
    pub root: PathBuf,
    pub layout: am_domain::RuntimeLayout,
    pub store: am_store::Store,
    /// The extract helper's command after the sandbox self-test, or why
    /// there is none (each file that needs parsing is then refused).
    pub extract: Result<IsolatedCommand, String>,
    pub rescan: Duration,
    pub debounce: Duration,
    /// The first wait before a file that failed for a cause outside it is
    /// tried again (it doubles up to an hour); `agentic serve` gives 60 s.
    pub retry: Duration,
    /// The scheduler's hold after a Stop everything that could not be saved
    /// (story 12.30): while it holds, the watch starts nothing either.
    pub unsaved_stop: UnsavedStop,
    /// Where the watch's lines go: `agentic serve` gives stdout through the
    /// redaction layer (AD-17).
    pub say: Say,
}

/// A line printer.
pub type Say = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

/// A running watch; [`DropWatch::stop`] ends it.
pub struct DropWatch {
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl DropWatch {
    /// Stops the watch: a load already running finishes first.
    pub async fn stop(self) {
        self.cancel.cancel();
        let _ = self.task.await;
    }
}

/// Starts the watch on the current Tokio runtime.
pub fn spawn(parts: WatchParts) -> DropWatch {
    let cancel = CancellationToken::new();
    let task = tokio::spawn(run(parts, cancel.clone()));
    DropWatch { cancel, task }
}

async fn run(parts: WatchParts, cancel: CancellationToken) {
    let snapshot = match crate::run::snapshot_of(&parts.places, &parts.root, &parts.root, "") {
        Ok(s) => s,
        Err(why) => {
            (parts.say)(&format!(
                "agentic: drop folders are not watched: the project's config does not load ({why})"
            ));
            return;
        }
    };
    let sources: Vec<am_config::Source> = snapshot
        .sources()
        .values()
        .filter(|s| s.source_type == am_connectors::LocalRepository::KIND)
        .cloned()
        .collect();
    if sources.is_empty() {
        return;
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<usize>();
    // Each folder, made owner-only, and the index of its Source.
    let mut folders: Vec<(PathBuf, usize)> = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        let connector = am_connectors::LocalRepository::new(&parts.layout, &source.id);
        match connector.drop_folder_made() {
            Ok(dir) => folders.push((dir, i)),
            Err(e) => (parts.say)(&format!(
                "agentic: the drop folder of Source `{}` is not watched: {e}",
                source.id
            )),
        }
    }
    let routes = folders.clone();
    let events = tx.clone();
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return;
        };
        if matches!(event.kind, notify::EventKind::Access(_)) {
            return;
        }
        for (dir, i) in &routes {
            if event.need_rescan() || event.paths.iter().any(|p| p.starts_with(dir)) {
                let _ = events.send(*i);
            }
        }
    });
    // Without the folder watch, the rescan still loads (at its interval).
    let _watcher = match watcher {
        Ok(mut w) => {
            for (dir, _) in &folders {
                if let Err(e) = w.watch(dir, notify::RecursiveMode::NonRecursive) {
                    (parts.say)(&format!(
                        "agentic: a drop folder is watched only by its rescan: {e}"
                    ));
                }
            }
            Some(w)
        }
        Err(e) => {
            (parts.say)(&format!(
                "agentic: drop folders are watched only by their rescan: {e}"
            ));
            None
        }
    };
    let watched: Vec<usize> = folders.iter().map(|(_, i)| *i).collect();
    let mut looks = Looks::default();
    let mut quiet: BTreeMap<usize, Quiet> = BTreeMap::new();
    let start = Instant::now();
    for i in &watched {
        looks.at(*i, start);
    }
    let mut rescan = start + parts.rescan;
    loop {
        let wake = looks.next().map_or(rescan, |d| d.min(rescan));
        tokio::select! {
            biased;
            () = cancel.cancelled() => break,
            got = rx.recv() => {
                let Some(i) = got else { break };
                looks.event(i, Instant::now() + parts.debounce);
            }
            () = tokio::time::sleep_until(wake) => {
                let now = Instant::now();
                if now >= rescan {
                    for i in &watched {
                        looks.at(*i, now);
                    }
                    rescan = now + parts.rescan;
                }
                for i in looks.take_due(now) {
                    if cancel.is_cancelled() {
                        break;
                    }
                    // Review round 1, item 4: a file still being written
                    // (or dated in the future) has its own folder looked
                    // at again, each wait longer, up to a minute.
                    let still = look(&parts, &snapshot, &sources[i], i, &mut quiet).await;
                    looks.settling(i, still, Instant::now());
                }
            }
        }
    }
}

/// The first wait before a folder still settling is looked at again (just
/// past `SETTLE`), and the longest.
pub(crate) const SETTLE_FIRST: Duration =
    Duration::from_millis(am_connectors::local_repository::SETTLE.as_millis() as u64 + 100);
pub(crate) const SETTLE_MAX: Duration = Duration::from_secs(60);
/// The first wait before a file that failed for a cause outside it is tried
/// again, and the longest (review round 1, item 3).
pub(crate) const RETRY_FIRST: Duration = Duration::from_secs(60);
pub(crate) const RETRY_MAX: Duration = Duration::from_secs(3_600);

/// When each watched folder is looked at next, and the wait of each folder
/// still settling.
#[derive(Debug, Default)]
struct Looks {
    due: BTreeMap<usize, Instant>,
    settle: BTreeMap<usize, Duration>,
}

impl Looks {
    /// Folder `i` is looked at by `when` (the earlier time wins).
    fn at(&mut self, i: usize, when: Instant) {
        let due = self.due.entry(i).or_insert(when);
        if when < *due {
            *due = when;
        }
    }

    /// An event in folder `i`: looked at `when` (debounced: a later event
    /// moves it on).
    fn event(&mut self, i: usize, when: Instant) {
        self.due.insert(i, when);
    }

    fn next(&self) -> Option<Instant> {
        self.due.values().min().copied()
    }

    /// The folders due at `now`, in order; no longer due.
    fn take_due(&mut self, now: Instant) -> Vec<usize> {
        let due: Vec<usize> = self
            .due
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(i, _)| *i)
            .collect();
        for i in &due {
            self.due.remove(i);
        }
        due
    }

    /// After a look at folder `i`: still settling, it is looked at again
    /// after its wait, which doubles up to [`SETTLE_MAX`]; settled, its
    /// wait starts over.
    fn settling(&mut self, i: usize, still: bool, now: Instant) {
        if !still {
            self.settle.remove(&i);
            return;
        }
        let wait = self.settle.get(&i).copied().unwrap_or(SETTLE_FIRST);
        self.at(i, now + wait);
        self.settle.insert(i, (wait * 2).min(SETTLE_MAX));
    }
}

/// A folder whose last load took every waiting file it could: those files
/// (sha256, sorted), and when one that failed for a cause outside it is
/// tried again.
#[derive(Debug, Clone)]
struct Quiet {
    files: Vec<String>,
    retry_at: Option<Instant>,
    wait: Duration,
}

/// Whether a load starts for the waiting `files`: always when the folder
/// was not quiet; else only for a file not waiting then, or once a retry
/// is due.
fn may_load(quiet: Option<&Quiet>, files: &[String], now: Instant) -> bool {
    match quiet {
        None => true,
        Some(q) => {
            !files.iter().all(|f| q.files.contains(f)) || q.retry_at.is_some_and(|t| now >= t)
        }
    }
}

/// The folder after a load of the waiting `files` that left nothing for a
/// later load: a retry (`retry`: a file failed for a cause outside it) is
/// due after a wait that doubles, while the files stay the same, up to
/// [`RETRY_MAX`], from `first`.
fn after_nothing(
    prev: Option<&Quiet>,
    files: &[String],
    retry: bool,
    now: Instant,
    first: Duration,
) -> Quiet {
    let wait = match prev {
        Some(p) if p.files == files => (p.wait * 2).min(RETRY_MAX.max(first)),
        _ => first,
    };
    Quiet {
        files: files.to_vec(),
        retry_at: retry.then(|| now + wait),
        wait,
    }
}

/// Looks at one Source's drop folder (`i`): loads when a file is waiting
/// and the folder is not quiet. `true` when a file there is still being
/// written.
async fn look(
    parts: &WatchParts,
    snapshot: &am_config::ConfigSnapshot,
    source: &am_config::Source,
    i: usize,
    quiet: &mut BTreeMap<usize, Quiet>,
) -> bool {
    let id = source.id.clone();
    let layout = parts.layout.clone();
    let store = parts.store.handle();
    let spec = crate::sources::spec_of(source);
    let max_bytes = spec.limits.max_bytes;
    let counted = tokio::task::spawn_blocking(move || {
        let settling = am_connectors::LocalRepository::new(&layout, &id).settling();
        let waiting = crate::sources::files_waiting(&layout, &store, &id, max_bytes);
        (waiting, settling)
    })
    .await;
    let Ok((waiting, settling)) = counted else {
        return false;
    };
    let settling = settling.unwrap_or(0) > 0;
    let waiting = match waiting {
        Ok(w) if w.files.is_empty() => {
            quiet.remove(&i);
            return settling;
        }
        Ok(w) => w,
        Err(e) => {
            (parts.say)(&format!(
                "agentic: the drop folder of Source `{}` could not be looked at: {e}",
                source.id
            ));
            return settling;
        }
    };
    // Review round 1, item 3: a quiet folder starts no load until a new
    // file waits or a retry is due.
    if !may_load(quiet.get(&i), &waiting.files, Instant::now()) {
        return settling;
    }
    // Taken before the look at the stop, so that one pressed from here on
    // ends the load (DR-538).
    let mark = match am_engine::sources::StopMark::now(&parts.store) {
        Ok(mark) => mark,
        Err(e) => {
            (parts.say)(&format!(
                "agentic: Source `{}` was not loaded: {e}",
                source.id
            ));
            return settling;
        }
    };
    // Stop everything holds the app's loads (the store refuses them too):
    // nothing is started, and nothing is printed each time it looks. Story
    // 12.30: a stop that could not be saved is known only to the scheduler.
    if parts.unsaved_stop.holds()
        || parts
            .store
            .reader()
            .and_then(|r| r.global_stop())
            .is_ok_and(|s| s.is_some())
    {
        return settling;
    }
    // Story 4.18a (AD-15, AD-16): the grant hold holds the watch's loads
    // too, against the snapshot it watches with: nothing is started while
    // that config widens beyond what a person approved on this Mac (the
    // serve startup line and `GET /api/v1/config/hold` say why).
    if crate::grant_hold::check_all(&parts.store, &parts.places, &parts.root, snapshot, "").is_err()
    {
        return settling;
    }
    // A load not started (no helper, the daily limit) is tried again
    // later, as a retry.
    let not_started = |quiet: &mut BTreeMap<usize, Quiet>| {
        let q = after_nothing(
            quiet.get(&i),
            &waiting.files,
            true,
            Instant::now(),
            parts.retry,
        );
        quiet.insert(i, q);
    };
    let deps = match crate::sources::deps_of(&parts.layout, &source.id, &parts.extract) {
        Ok(d) => d,
        Err(e) => {
            (parts.say)(&format!(
                "agentic: Source `{}` was not loaded: {e}",
                source.id
            ));
            not_started(quiet);
            return settling;
        }
    };
    let by = am_domain::Actor::System {
        component: "drop-watch".into(),
    };
    match am_engine::sources::run_load(&parts.store, by, &spec, &deps, mark).await {
        Ok(o) => {
            (parts.say)(&format!(
                "agentic: load {} of Source `{}` (drop folder) {}: {} loaded, {} skipped, {} failed, {} left for later",
                o.run_id, source.id, o.status, o.loaded, o.skipped, o.failed, o.left
            ));
            // Review round 2 (findings 1, 2): decided from what still
            // waits after the load, never from its counts (which include
            // what no load takes). A file never tried starts the next load
            // at once; otherwise the folder is quiet, with a retry time
            // when a file failed for a cause outside it. Story 5.55: so did
            // one the load could not read before its claim.
            let (layout, store, id) = (
                parts.layout.clone(),
                parts.store.handle(),
                source.id.clone(),
            );
            let after = tokio::task::spawn_blocking(move || {
                crate::sources::files_waiting(&layout, &store, &id, max_bytes)
            })
            .await;
            match after {
                Ok(Ok(a))
                    if a.files.is_empty() || a.untried.iter().any(|f| !o.unread.contains(f)) =>
                {
                    quiet.remove(&i);
                }
                Ok(Ok(a)) => {
                    let q = after_nothing(
                        quiet.get(&i),
                        &a.files,
                        a.retry || !a.untried.is_empty(),
                        Instant::now(),
                        parts.retry,
                    );
                    quiet.insert(i, q);
                }
                _ => not_started(quiet),
            }
        }
        Err(e) => {
            (parts.say)(&format!(
                "agentic: Source `{}` was not loaded: {e}",
                source.id
            ));
            not_started(quiet);
        }
    }
    settling
}

/// `agentic serve`'s watch of the project at `root`, with its intervals:
/// the extract helper's command is made (its sandbox self-test run) first,
/// then the watch starts; cancelling `stop` stops it, a running load
/// finishing first.
pub async fn serve_watch(
    places: Places,
    root: PathBuf,
    layout: am_domain::RuntimeLayout,
    store: am_store::Store,
    unsaved_stop: UnsavedStop,
    say: Say,
    stop: CancellationToken,
) {
    let extract = crate::web_sources::isolated(&places).await;
    if stop.is_cancelled() {
        return;
    }
    let watch = spawn(WatchParts {
        places,
        root,
        layout,
        store,
        extract,
        rescan: RESCAN,
        debounce: DEBOUNCE,
        retry: RETRY_FIRST,
        unsaved_stop,
        say,
    });
    stop.cancelled().await;
    watch.stop().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    /// Review round 1, item 4: a folder still settling (a file with a
    /// modified time in the future, or one that keeps moving) is looked at
    /// again on its own, each wait twice the last, up to the cap; once it
    /// settles the wait starts over.
    #[test]
    fn a_settling_folder_alone_is_looked_at_again_with_a_bounded_back_off() {
        let t0 = Instant::now();
        let mut looks = Looks::default();
        looks.at(0, t0);
        looks.at(1, t0);
        assert_eq!(looks.take_due(t0), vec![0, 1]);
        let mut now = t0;
        let mut waits = Vec::new();
        for _ in 0..12 {
            looks.settling(1, true, now);
            looks.settling(0, false, now);
            let next = looks.next().expect("folder 1 is due again");
            waits.push(next - now);
            now = next;
            assert_eq!(looks.take_due(now), vec![1], "only the settling folder");
        }
        assert_eq!(waits[0], SETTLE_FIRST);
        assert_eq!(waits[1], SETTLE_FIRST * 2);
        assert!(waits.iter().all(|w| *w <= SETTLE_MAX), "{waits:?}");
        assert_eq!(*waits.last().unwrap(), SETTLE_MAX);
        looks.settling(1, false, now);
        assert_eq!(looks.next(), None);
        looks.settling(1, true, now);
        assert_eq!(looks.next(), Some(now + SETTLE_FIRST), "starts over");
    }

    /// Review round 1, item 3: after a load that took nothing, the same
    /// waiting files start no load; a retryable failure is tried again
    /// after a wait that doubles up to the cap; a change starts one at once.
    #[test]
    fn a_quiet_folder_loads_again_only_when_it_changes_or_a_retry_is_due() {
        let t0 = Instant::now();
        let same = vec!["a".repeat(64)];
        assert!(may_load(None, &same, t0));
        let q = after_nothing(None, &same, false, t0, RETRY_FIRST);
        assert!(!may_load(Some(&q), &same, t0 + Duration::from_secs(86_400)));
        let other = vec!["b".repeat(64)];
        assert!(may_load(Some(&q), &other, t0), "the folder changed");

        let mut q = after_nothing(None, &same, true, t0, RETRY_FIRST);
        let mut now = t0;
        let mut waits = Vec::new();
        for _ in 0..10 {
            let due = q.retry_at.expect("a retry is due later");
            assert!(!may_load(Some(&q), &same, due - Duration::from_millis(1)));
            assert!(may_load(Some(&q), &same, due));
            waits.push(due - now);
            now = due;
            q = after_nothing(Some(&q), &same, true, now, RETRY_FIRST);
        }
        assert_eq!(waits[0], RETRY_FIRST);
        assert_eq!(waits[1], RETRY_FIRST * 2);
        assert_eq!(*waits.last().unwrap(), RETRY_MAX);
    }
}
