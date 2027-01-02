//! Stop everything holds across restarts (epic 4 story 4; R6; AD-8,
//! AD-15, AD-20 as amended 2026-12-12, owner verbatim: "a manual start runs
//! only that run and never clears the global stop; releasing Stop
//! everything needs its own explicit command"; the name `agentic stop
//! --release` is the owner's, 2026-12-12).
//!
//! - [`release`]: `agentic stop --release [--project <folder>]`, a person's
//!   CLI-class decision, checked in order: an interactive terminal (nothing
//!   read, the project not opened), no enabled child that runs as the owner
//!   (a config with an error fails closed), the project not held by
//!   `agentic serve` (whose release is the app's, like a schedule resume),
//!   the flag set, then the person types `release`; then the engine's
//!   `release_stop` as the owner: the flag cleared, no schedule resumed,
//!   each fire that fell due during the hold skipped and logged.
//! - [`held_line`]: `agentic status`'s first line while the flag holds, or
//!   while the project's server holds after a stop that could not be saved
//!   ([`unsaved_hold`], story 12.32).

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use am_domain::{Clock, ProjectIdentity, Terminal};

use crate::cli::{EXIT_ERRORS, EXIT_OK};
use crate::runtime::Places;

/// The usage line of `agentic stop --release`.
const RELEASE_USAGE: &str = "usage: agentic stop --release [--project <folder>]";

/// The word the person types to release.
const CONFIRM: &str = "release";

/// What `agentic stop --release` runs with.
pub struct ReleaseContext {
    pub places: Places,
    pub identity: Arc<dyn ProjectIdentity>,
    pub terminal: Box<dyn Terminal>,
    pub clock: Arc<dyn Clock>,
}

/// `agentic status`'s line while Stop everything holds, else `None` (also
/// when the store cannot be read: `status` says that itself). `unsaved`: the
/// project's server holds after a stop that could not be saved (story 12.32),
/// and whether the queued runs can still start after a restart (story 12.42).
pub(crate) fn held_line(places: &Places, project: &Path, unsaved: Unsaved) -> Option<String> {
    let flag = crate::lineage::database(places, project)
        .ok()
        .and_then(|db| am_store::Reader::open(&db).ok()?.global_stop().ok()?);
    let starts = "nothing starts on its own, and a run you start yourself runs only that run";
    let queued = match unsaved.can_start() {
        Some(words) => format!(". {words}"),
        None => String::new(),
    };
    match (flag, unsaved.holds) {
        (Some(flag), false) => Some(format!(
            "agentic: everything is stopped (Stop everything since {}): {starts}. To release it, run `agentic stop --release`",
            flag.set_at
        )),
        (Some(flag), true) => Some(format!(
            "agentic: everything is stopped (Stop everything since {}): {starts}. `agentic stop --release` releases this stop; {UNSAVED_TOO}{queued}",
            flag.set_at
        )),
        (None, true) => Some(format!(
            "agentic: everything is stopped, but the stop could not be saved: it is in force now and will not hold after a restart. Until then {starts}. Only a restart of `agentic serve` ends it{queued}"
        )),
        (None, false) => None,
    }
}

/// Story 12.32: what is said beside a saved stop while an earlier one that
/// could not be saved holds too.
pub(crate) const UNSAVED_TOO: &str = "an earlier stop could not be saved and holds too, and only a restart of `agentic serve` ends that one";

/// Story 12.40: why no paid probe is sent while a stop that could not be
/// saved holds.
pub(crate) const UNSAVED_HOLDS: &str = "Stop everything is in force now, but it could not be saved, so it will not hold after a restart; to end it, restart `agentic serve`";

/// How long the project's server is waited for, a step.
const SERVER_ANSWERS: std::time::Duration = std::time::Duration::from_secs(3);

/// Story 12.42: what is said when this process closed the project after a
/// stop that could not be saved, with the queued runs still not cancelled.
const QUEUED_LEFT: &str = "Stop everything could not be saved, and the runs already in the queue could not be cancelled: they can start after a restart. To keep them from starting, run `agentic stop` before the next start of `agentic serve`";

/// Story 12.65: the same of an interrupted run whose hand-off waits for an AI
/// review.
const INTERRUPTED_LEFT: &str = "Stop everything could not be saved, and an interrupted run, whose hand-off waits for an AI review, could not be cancelled: `agentic resume` can still start it again. To cancel it, run `agentic stop`";

/// What is said, once the project is closed, of a stop that could not be
/// saved and that still owes a cancel.
pub(crate) fn left(unsaved: &am_store::UnsavedStop) -> Option<&'static str> {
    if unsaved.owes_queued() {
        Some(QUEUED_LEFT)
    } else if unsaved.owes_cancel() {
        Some(INTERRUPTED_LEFT)
    } else {
        None
    }
}

/// What the project's server says of a stop that could not be saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Unsaved {
    /// It holds.
    pub holds: bool,
    /// Story 12.42: there are queued runs (or, story 12.65, interrupted ones
    /// that it stops), and it still owes them their cancel.
    owes_cancel: bool,
    queued: bool,
    interrupted: bool,
}

impl Unsaved {
    /// What can still start, in words, while it owes a cancel.
    pub(crate) fn can_start(&self) -> Option<String> {
        let words: Vec<&str> = [
            (self.queued, am_store::QUEUED_CAN_START),
            (self.interrupted, am_store::INTERRUPTED_CAN_START),
        ]
        .into_iter()
        .filter_map(|(any, words)| (self.owes_cancel && any).then_some(words))
        .collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

/// Story 12.32 (DR-586): whether the server that holds the project of
/// `layout`, if one does, holds after a stop that could not be saved. Only
/// that process knows, so it is asked over loopback; `Err` says why it could
/// not be.
pub(crate) fn unsaved_hold(
    places: &Places,
    layout: &am_domain::RuntimeLayout,
) -> Result<Unsaved, String> {
    if !am_store::lock_is_held(layout) {
        return Ok(Unsaved::default());
    }
    let Some(pid) = am_store::lock_holder(layout)
        .filter(|h| h.role.as_deref() == Some("serve"))
        .map(|h| h.pid)
    else {
        return Ok(Unsaved::default());
    };
    crate::open_cli::get(places, pid, "/api/v1/stop", SERVER_ANSWERS)
        .map(|state| Unsaved {
            holds: state["heldUntilRestart"] == true,
            owes_cancel: state["queuedCancelOwed"] == true,
            queued: state["queuedRuns"].as_u64() != Some(0),
            interrupted: state["interruptedRuns"].as_u64().is_some_and(|n| n > 0),
        })
        .map_err(|why| {
            format!(
                "`agentic serve` (process {pid}) could not be asked whether a stop that could not be saved holds: {why}"
            )
        })
}

/// `agentic stop --release [--project <folder>]`, called through
/// [`crate::cli::release`], which wraps `out` and `err` in the redaction
/// layer (AD-17). Returns 0 (released), 1 (a refusal, in words, nothing
/// written) or 2 (usage).
pub(crate) fn release_redacted(
    args: &[String],
    mut ctx: ReleaseContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let project = match crate::run::parse(args) {
        Ok((positional, project)) if positional.is_empty() => project,
        Ok(_) => {
            return crate::run::usage(
                err,
                RELEASE_USAGE,
                "`agentic stop --release` takes no argument but --project",
            );
        }
        Err(why) => return crate::run::usage(err, RELEASE_USAGE, &why),
    };
    match released(&project, &mut ctx, out) {
        Ok(words) => {
            let _ = writeln!(out, "agentic: {words}");
            EXIT_OK
        }
        Err(words) => {
            let _ = writeln!(err, "agentic: {words}");
            EXIT_ERRORS
        }
    }
}

fn released(
    project: &Path,
    ctx: &mut ReleaseContext,
    out: &mut dyn Write,
) -> Result<String, String> {
    if !ctx.terminal.interactive() {
        return Err(
            "`agentic stop --release` runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because releasing Stop everything is your decision alone. Nothing was read and the project was not opened; run the command yourself in a terminal".into(),
        );
    }
    if !project.is_dir() {
        return Err(format!(
            "the project folder {} does not exist. Nothing was released",
            project.display()
        ));
    }
    let found = am_config::owner_children(project);
    if !found.enabled.is_empty() {
        return Err(format!(
            "`agentic stop --release` changes nothing from the command line while {}: a program that runs as you could type here. Release it in the app instead, or remove or disable that first. Nothing was released",
            found.enabled.join("; ")
        ));
    }
    if !found.broken.is_empty() {
        return Err(format!(
            "{} {}, so `agentic stop --release` cannot tell whether the project enables a program that runs as you, and changes nothing from the command line. Nothing was released; run {} to see each error with its fix",
            found.broken.join(", "),
            if found.broken.len() == 1 {
                "has an error"
            } else {
                "have errors"
            },
            am_domain::shell::agentic("validate", "", project, "")
        ));
    }
    let held = || {
        crate::runtime::find_runtime(&ctx.places, project)
            .ok()
            .is_some_and(|layout| am_store::lock_is_held(&layout))
    };
    let serve_words = || {
        format!(
            "the project {} is open in another process (`agentic serve` holds it while it runs), so `agentic stop --release` refuses: stop `agentic serve` first, or release it in the app while it serves. Nothing was released",
            project.display()
        )
    };
    if held() {
        return Err(serve_words());
    }
    let req = crate::runtime::OpenRequest {
        root: project.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened = match crate::runtime::open_project(
        &ctx.places,
        ctx.identity.as_ref(),
        &req,
        &mut crate::run::NoQuestion,
    ) {
        Ok(opened) => opened,
        Err(_) if held() => return Err(serve_words()),
        Err(e) => {
            return Err(format!(
                "cannot open the project {}: {e}. Nothing was released",
                project.display()
            ));
        }
    };
    let flag = opened
        .store
        .reader()
        .and_then(|r| r.global_stop())
        .map_err(|e| format!("the stop flag cannot be read: {e}. Nothing was released"))?;
    let Some(flag) = flag else {
        return Err(format!(
            "Stop everything is not set in {}, so there is nothing to release. Nothing was written",
            project.display()
        ));
    };
    let _ = writeln!(
        out,
        "agentic: Stop everything holds {} (since {}). Releasing it lets schedules you resumed, queued runs and hand-off runs start on their own again; it resumes no paused schedule (each resumes on its own with `agentic schedules resume <id>`), and a fire missed during the stop is skipped, not caught up.",
        project.display(),
        flag.set_at
    );
    ctx.terminal.discard_typed_ahead();
    ctx.terminal
        .show(&format!("Type `{CONFIRM}` to release Stop everything: "));
    let typed = ctx
        .terminal
        .read_line(None)
        .map_err(|e| format!("nothing was typed ({e}). Nothing was released"))?;
    if typed.trim() != CONFIRM {
        return Err(format!(
            "you did not type `{CONFIRM}`, so Stop everything still holds. Nothing was released"
        ));
    }
    let owner = am_domain::Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    };
    let skipped = am_engine::scheduler::release_stop(&opened.store, owner, ctx.clock.now())
        .map_err(|e| format!("{e}"))?;
    let fires = match skipped {
        0 => "no fire was missed".to_string(),
        1 => "1 fire missed during the stop was skipped and logged, not caught up".to_string(),
        n => format!("{n} fires missed during the stop were skipped and logged, not caught up"),
    };
    Ok(format!(
        "Stop everything released: {fires}; no schedule was resumed (`agentic schedules list` shows each one)"
    ))
}
