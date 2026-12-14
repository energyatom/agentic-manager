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
//!   origin `trigger`), so Stop everything holds it and the Source's daily
//!   limit counts it, through 4.7's load and its confinement unchanged:
//!   no link is followed, nothing outside the drop folder is read.
//! - The watch prints one summary line per load (counts and the run id;
//!   never a file name, which is untrusted).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use notify::Watcher;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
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
    if let Err(e) = am_engine::sources::end_interrupted_loads(&parts.store) {
        (parts.say)(&format!("agentic: drop folders are not watched: {e}"));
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
    let mut pending: BTreeSet<usize> = watched.iter().copied().collect();
    let mut due = Some(tokio::time::Instant::now());
    let mut rescan = tokio::time::Instant::now() + parts.rescan;
    loop {
        let wake = due.map_or(rescan, |d| d.min(rescan));
        tokio::select! {
            biased;
            () = cancel.cancelled() => break,
            got = rx.recv() => {
                let Some(i) = got else { break };
                pending.insert(i);
                due = Some(tokio::time::Instant::now() + parts.debounce);
            }
            () = tokio::time::sleep_until(wake) => {
                let now = tokio::time::Instant::now();
                if now >= rescan {
                    pending.extend(watched.iter().copied());
                    rescan = now + parts.rescan;
                    due = Some(now);
                }
                if due.is_some_and(|d| now >= d) {
                    due = None;
                    let mut settle_again = false;
                    for i in std::mem::take(&mut pending) {
                        if cancel.is_cancelled() {
                            break;
                        }
                        settle_again |= look(&parts, &sources[i]).await;
                    }
                    if settle_again {
                        // A file still being written: every folder is
                        // looked at again once it settles.
                        pending.extend(watched.iter().copied());
                        due = Some(
                            tokio::time::Instant::now()
                                + am_connectors::local_repository::SETTLE
                                + Duration::from_millis(100),
                        );
                    }
                }
            }
        }
    }
}

/// Looks at one Source's drop folder: loads when a file is waiting.
/// `true` when a file there is still being written.
async fn look(parts: &WatchParts, source: &am_config::Source) -> bool {
    let id = source.id.clone();
    let layout = parts.layout.clone();
    let store = parts.store.handle();
    let counted = tokio::task::spawn_blocking(move || {
        let settling = am_connectors::LocalRepository::new(&layout, &id).settling();
        let waiting = crate::sources::files_waiting(&layout, &store, &id);
        (waiting, settling)
    })
    .await;
    let Ok((waiting, settling)) = counted else {
        return false;
    };
    let settling = settling.unwrap_or(0) > 0;
    match waiting {
        Ok(0) => return settling,
        Ok(_) => {}
        Err(e) => {
            (parts.say)(&format!(
                "agentic: the drop folder of Source `{}` could not be looked at: {e}",
                source.id
            ));
            return settling;
        }
    }
    // Stop everything holds the app's loads (the store refuses them too):
    // nothing is started, and nothing is printed each time it looks.
    if parts
        .store
        .reader()
        .and_then(|r| r.global_stop())
        .is_ok_and(|s| s.is_some())
    {
        return settling;
    }
    let spec = crate::sources::spec_of(source);
    let deps = match crate::sources::deps_of(&parts.layout, &source.id, &parts.extract) {
        Ok(d) => d,
        Err(e) => {
            (parts.say)(&format!(
                "agentic: Source `{}` was not loaded: {e}",
                source.id
            ));
            return settling;
        }
    };
    let by = am_domain::Actor::System {
        component: "drop-watch".into(),
    };
    match am_engine::sources::run_load(&parts.store, by, &spec, &deps).await {
        Ok(o) => (parts.say)(&format!(
            "agentic: load {} of Source `{}` (drop folder) {}: {} loaded, {} skipped, {} failed, {} left for later",
            o.run_id, source.id, o.status, o.loaded, o.skipped, o.failed, o.left
        )),
        Err(e) => (parts.say)(&format!(
            "agentic: Source `{}` was not loaded: {e}",
            source.id
        )),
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
    say: Say,
    stop: CancellationToken,
) {
    let extract = match std::env::current_exe() {
        Ok(exe) => crate::extract::isolated_command(&exe, &places.app_data).await,
        Err(e) => Err(format!(
            "{} (cannot find the running agentic binary: {e})",
            crate::extract::PAUSED
        )),
    };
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
        say,
    });
    stop.cancelled().await;
    watch.stop().await;
}
