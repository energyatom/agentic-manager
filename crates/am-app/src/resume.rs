//! `agentic resume [--project <folder>]` (epic 3 story 9; AD-8, AD-9,
//! AD-15, AD-16, AD-19; owner answers 2026-12-01: Q3 option 1, Q6 option 1).
//!
//! On an interactive terminal only (going on with a run spends again, and
//! only the owner decides that, as starting one): it opens the project (its
//! lock; a lock a killed process left is free again) and resumes each
//! interrupted run in the foreground, oldest first, on a plan built from the
//! snapshot the run pinned and checked as `agentic gate` checks it, plus the
//! Accounts file the run pinned ([`am_engine::resume::resume_run`]). For
//! each it prints the resume's record (`Resumed after restart · lost 1
//! in-flight call (<amount>)`, or `· nothing lost`) and `run <id>
//! <status>`. Then each workflow with queued runs and no active run starts
//! its oldest (DR-238), as `agentic run` does once a run ends. A run that
//! only waits at an open gate is not resumed. Exit codes as `agentic run`'s:
//! 0, 1 for a run that failed or was held (in words on `err`), 2 for bad
//! usage.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use am_engine::run::RunError;
use am_store::RunRow;

use crate::cli::{EXIT_ERRORS, EXIT_OK};
use crate::gate::{Going, Planning, moved_destination, other_accounts_file, pinned_plan};
use crate::run::{NoQuestion, RunContext, parse, report_outcome, start_queued_after, usage};
use crate::runtime::{OpenRequest, Opened};

const RESUME_USAGE: &str =
    "usage: agentic resume [--project <folder>]  (--project defaults to the current folder)";

/// What a held run keeps.
const KEPT: &str = "Nothing was written, and the run stays interrupted";

/// `agentic resume [--project <folder>]` on writers the caller already
/// wrapped in the redaction layer ([`crate::cli::resume`] does, AD-17):
/// `args` are the words after `resume`; see the module docs.
pub(crate) async fn resume_redacted(
    args: &[String],
    ctx: RunContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let project = match parse(args) {
        Ok((positional, project)) if positional.is_empty() => project,
        Ok(_) => return usage(err, RESUME_USAGE, "resume takes no argument but --project"),
        Err(why) => return usage(err, RESUME_USAGE, &why),
    };
    match session(&project, &ctx, out, err).await {
        Ok(code) => code,
        Err(words) => {
            let _ = writeln!(err, "agentic: {words}");
            EXIT_ERRORS
        }
    }
}

async fn session(
    project: &Path,
    ctx: &RunContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, String> {
    if !ctx.terminal.interactive() {
        return Err(
            "`agentic resume` runs only in an interactive terminal: stdin and stdout must both be a terminal, not a pipe, a file or another program, because going on with a run may spend again and only you decide that. Nothing was resumed and the project was not opened; run the command yourself in a terminal".into(),
        );
    }
    if !project.is_dir() {
        return Err(format!(
            "the project folder {} does not exist. Nothing was resumed",
            project.display()
        ));
    }
    let req = OpenRequest {
        root: project.to_path_buf(),
        confirm_move: false,
        take_over: false,
    };
    let opened =
        crate::runtime::open_project(&ctx.places, ctx.identity.as_ref(), &req, &mut NoQuestion)
            .map_err(|e| {
                format!(
                    "cannot open the project {}: {e}. Nothing was resumed",
                    project.display()
                )
            })?;
    // Story 3.11 (D8; review R2): SIGINT, SIGTERM, SIGHUP or SIGQUIT stops
    // the run being resumed at its next safe point, and nothing more
    // starts. Installed as soon as the project is held, then the lock
    // record is marked `resume`, stoppable.
    let watcher = crate::stop_watch::Watcher::install();
    watcher.mark(&opened.layout, am_store::HolderRole::Resume);
    for line in &opened.lines {
        let _ = writeln!(out, "agentic: project {}: {line}", project.display());
    }
    let root = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    // Story 3.16 (owner Q3): a person's hand-off review past its due time
    // is expired lazily, failing its run with a Failure item.
    let now = am_store::ts(ctx.clock.now());
    for item in am_engine::review::expire_overdue(&opened.store, &now).map_err(|e| e.to_string())? {
        let _ = writeln!(
            out,
            "agentic: review item {item} expired: its review timed out, so its run failed"
        );
    }
    // Story 3.15 (D8): a hand-off a dead process committed but did not
    // deliver is delivered now, once (its run is queued below).
    am_engine::handoff::deliver_pending(&opened.store).map_err(|e| e.to_string())?;
    let reader = opened.store.reader().map_err(|e| e.to_string())?;
    let interrupted = reader.interrupted_runs().map_err(|e| e.to_string())?;
    let queued: BTreeSet<String> = reader
        .runs()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|r| r.status == "queued")
        .map(|r| r.workflow)
        .collect();
    drop(reader);
    if interrupted.is_empty() && queued.is_empty() {
        let _ = writeln!(
            out,
            "agentic: nothing to resume in {}: no run was interrupted and none is queued; a run that waits on a person stays as it is (decide it with `agentic gate`)",
            project.display()
        );
        return Ok(EXIT_OK);
    }
    let mut code = EXIT_OK;
    let mut workflows: BTreeSet<String> = queued;
    for run in &interrupted {
        if watcher.token().is_cancelled() {
            break;
        }
        workflows.insert(run.workflow.clone());
        let resumed = am_engine::stop::asked_through(
            watcher.ask(),
            resume_one(&opened, &root, project, ctx, run, &watcher, out, err),
        )
        .await;
        match resumed {
            Ok(c) => code = code.max(c),
            Err(words) => {
                let _ = writeln!(err, "agentic: run {}: {words}", run.id);
                code = EXIT_ERRORS;
            }
        }
    }
    // Story 3.15 (D8): the hand-offs the resumed runs committed, delivered
    // and queued, start with the rest.
    if !watcher.token().is_cancelled() {
        am_engine::handoff::deliver_pending(&opened.store).map_err(|e| e.to_string())?;
        if let Ok(reader) = opened.store.reader()
            && let Ok(runs) = reader.runs()
        {
            workflows.extend(
                runs.into_iter()
                    .filter(|r| r.status == "queued")
                    .map(|r| r.workflow),
            );
        }
    }
    // Story 4.4 (default (2), pending owner): while Stop everything holds,
    // `agentic resume` goes on only with interrupted runs and starts no
    // queued run (a store that cannot be read holds too).
    let held = opened
        .store
        .reader()
        .and_then(|r| r.global_stop())
        .map_or(true, |flag| flag.is_some());
    if held {
        let queued: Vec<String> = opened
            .store
            .reader()
            .and_then(|r| r.runs())
            .map(|runs| {
                runs.into_iter()
                    .filter(|r| r.status == "queued")
                    .map(|r| r.id)
                    .collect()
            })
            .unwrap_or_default();
        for id in queued.iter().rev() {
            let _ = writeln!(
                out,
                "agentic: run {id} stays queued: Stop everything holds, so `agentic resume` starts no queued run until `agentic stop --release`"
            );
        }
        workflows.clear();
    }
    // DR-238: the runs the dead process would have started.
    let raw_stream =
        crate::providers::raw_stream_for(&ctx.raw_stream, &opened.project_id, &opened.layout);
    for workflow in &workflows {
        let after = am_engine::stop::asked_through(
            watcher.ask(),
            start_queued_after(
                &opened.store,
                &ctx.places,
                &root,
                project,
                &ctx.providers,
                &ctx.clock,
                &ctx.limits,
                &raw_stream,
                workflow,
                &watcher.token(),
                out,
            ),
        )
        .await;
        for next in after {
            match next {
                Ok(outcome) => {
                    code = code.max(report_outcome(&outcome, None, out, err));
                    // Story 3.11 review R10: a queued run it started and
                    // that was stopped says so.
                    if outcome.status == crate::run::CANCELLED {
                        crate::run::stopped_words(
                            &outcome.run_id,
                            watcher.asked().unwrap_or(am_engine::stop::StopBy::Token),
                            err,
                        );
                        code = code.max(EXIT_ERRORS);
                    }
                }
                Err(why) => {
                    let _ = writeln!(err, "agentic: {why}");
                    if why.starts_with("interrupted: ") {
                        code = EXIT_ERRORS;
                    }
                }
            }
        }
    }
    // Story 3.11 review R10: a stop that came between runs (so stopped
    // none at a safe point) still ends the command 1, in words.
    if watcher.token().is_cancelled() && code == EXIT_OK {
        let _ = writeln!(
            err,
            "agentic: stopped ({}); nothing more was resumed or started",
            watcher
                .asked()
                .unwrap_or(am_engine::stop::StopBy::Token)
                .as_str()
        );
        code = EXIT_ERRORS;
    }
    Ok(code)
}

/// Resumes the interrupted run `run`: its pinned plan, checked (config,
/// Accounts file, destinations), then the engine's resume; prints its
/// record and outcome and gives the outcome's exit code. Story 3.11: driven
/// with `watcher`'s token, so a signal stops it at its next safe point.
#[allow(clippy::too_many_arguments)]
async fn resume_one(
    opened: &Opened,
    root: &Path,
    project: &Path,
    ctx: &RunContext,
    run: &RunRow,
    watcher: &crate::stop_watch::Watcher,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, String> {
    let planning = Planning {
        places: &ctx.places,
        providers: &ctx.providers,
        clock: &ctx.clock,
        limits: &ctx.limits,
        raw_stream: &ctx.raw_stream,
    };
    let plan = pinned_plan(
        &planning,
        opened,
        root,
        project,
        run,
        &Going {
            kept: KEPT,
            owner_child: "Disable it, then run `agentic resume` again",
            way_out: "put the files back as they were when the run started, or `agentic stop` cancels the run",
        },
    )
    .await?;
    // AD-15 *Key use* (DR-092): only on the Accounts file the run pinned,
    // and only to the destinations it journaled.
    let journaled = opened
        .store
        .reader()
        .and_then(|r| r.run_destinations(&run.id))
        .map_err(|e| format!("{e}. {KEPT}"))?;
    if let Some(why) = other_accounts_file(run, &journaled, &plan, KEPT) {
        return Err(why);
    }
    if (run.accounts_sha256.is_some() || !journaled.is_empty())
        && let Some(moved) = moved_destination(&journaled, &plan.destinations)
    {
        return Err(format!(
            "the Account `{moved}` moved since the run started; nothing was sent. The run goes on only to the destinations it started with (AD-15 *Key use*). {KEPT}; `agentic stop` cancels it"
        ));
    }
    let resumed = am_engine::resume::resume_run(
        &opened.store,
        &run.id,
        &plan,
        watcher.token(),
        crate::runtime::owner(),
    )
    .await;
    match resumed {
        Ok(resumed) => {
            let record = opened
                .store
                .reader()
                .and_then(|r| r.resumes(&run.id))
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|r| r.id == resumed.resume_id);
            if let Some(record) = record {
                let _ = writeln!(out, "{}", crate::spend::resume_line(&record));
            }
            let code = report_outcome(&resumed.outcome, None, out, err);
            // Story 3.11 (D14): a run stopped at a safe point says so.
            if resumed.outcome.status == crate::run::CANCELLED {
                crate::run::stopped_words(
                    &run.id,
                    watcher.asked().unwrap_or(am_engine::stop::StopBy::Token),
                    err,
                );
            }
            Ok(code)
        }
        // Owner answer 2026-12-02: a signal that is not `agentic stop`'s
        // leaves the run interrupted; nothing was written.
        Err(RunError::Interrupted { run_id }) => {
            Err(format!("interrupted: {}", crate::run::kept_words(&run_id)))
        }
        Err(RunError::Stopped {
            run_id,
            status,
            reason,
            source,
        }) => {
            let _ = writeln!(out, "run {run_id} {status}");
            if let Some(reason) = &reason {
                let _ = writeln!(err, "agentic: run {run_id}: {reason}");
            }
            let _ = writeln!(
                err,
                "agentic: run {run_id}: the store refused a command while the run was journaled: {source}. The run is recorded as {status}; `agentic status` shows it"
            );
            Ok(if status == "succeeded" {
                EXIT_OK
            } else {
                EXIT_ERRORS
            })
        }
        Err(e) => Err(e.to_string()),
    }
}
