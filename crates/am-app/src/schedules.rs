//! The project's schedules for the scheduler loop (epic 4 story 1; AD-18):
//! each `schedule:` trigger of each workflow in the checked config, as its
//! workflow, its index in the workflow's `triggers:` list, its cron, its
//! zone (the company's unless the trigger names one) and its catch-up
//! policy; and each Source's, as trigger 0 of its loads' workflow. A
//! project with no valid snapshot gives [`ScheduleConfig::Invalid`] (the loop pauses every schedule, removes none). Only am-config reads the
//! files (AGENTS.md).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use am_config::Trigger;
use am_engine::scheduler::{
    CatchUp, ConfigProblem, ConfigSource, EventSpec, ScheduleConfig, ScheduleSpec,
};

/// The schedules of the project at `root`, read now. Q8 addendum: a config
/// that does not load gives its error findings, file by file (a failure to
/// load at all is one problem naming the project).
pub fn schedule_config(root: &Path) -> ScheduleConfig {
    let loaded = match am_config::load(root) {
        Ok(loaded) => loaded,
        Err(e) => {
            return ScheduleConfig::Invalid(vec![ConfigProblem {
                file: root.display().to_string(),
                message: e.to_string(),
            }]);
        }
    };
    let Some(snapshot) = loaded.snapshot else {
        let problems = loaded
            .findings
            .iter()
            .filter(|f| f.severity == am_config::Severity::Error)
            .map(|f| ConfigProblem {
                file: f.file.clone(),
                message: f.message.clone(),
            })
            .collect();
        return ScheduleConfig::Invalid(problems);
    };
    let zone = snapshot.company().timezone.clone();
    let mut specs = Vec::new();
    let mut events = Vec::new();
    for (id, workflow) in snapshot.workflows() {
        for (index, trigger) in workflow.triggers.iter().enumerate() {
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            match trigger {
                Trigger::Schedule {
                    cron,
                    timezone,
                    catch_up,
                } => specs.push(ScheduleSpec {
                    workflow: id.clone(),
                    index,
                    cron: cron.clone(),
                    timezone: timezone.clone().unwrap_or_else(|| zone.clone()),
                    catch_up: CatchUp::parse(catch_up),
                }),
                Trigger::Event { on, only_if } => events.push(EventSpec {
                    workflow: id.clone(),
                    index,
                    on: on.clone(),
                    only_if: only_if.clone(),
                    cross_team: crosses(snapshot.workflows(), &workflow.team, on),
                }),
            }
        }
    }
    // Story 12.26 (AD-18, AD-39): a Source's one schedule. The config
    // refuses an event on a Source.
    for (id, source) in snapshot.sources() {
        if let Some(Trigger::Schedule {
            cron,
            timezone,
            catch_up,
        }) = &source.trigger
        {
            specs.push(ScheduleSpec {
                workflow: am_domain::source_workflow(id),
                index: 0,
                cron: cron.clone(),
                timezone: timezone.clone().unwrap_or_else(|| zone.clone()),
                catch_up: CatchUp::parse(catch_up),
            });
        }
    }
    let max_chain_depth = snapshot.company().max_chain_depth;
    // A config with no event trigger and the default depth reads as before.
    if events.is_empty() && max_chain_depth == am_engine::scheduler::DEFAULT_MAX_CHAIN_DEPTH {
        return ScheduleConfig::Valid(specs);
    }
    ScheduleConfig::Triggers {
        schedules: specs,
        events,
        max_chain_depth,
    }
}

/// Story 4.15 (AD-15, AD-44): whether the event `on` comes from another
/// team than `team`: a workflow's or step's source by its workflow's team;
/// a document's by the team of every workflow that versions it. A source
/// that cannot be placed counts as another team's (the safe side).
fn crosses(
    workflows: &std::collections::BTreeMap<String, am_config::Workflow>,
    team: &str,
    on: &str,
) -> bool {
    let teams: Vec<&str> = match on.split_once(':') {
        Some(("workflow_completed", wf)) => workflows
            .get(wf)
            .map(|w| w.team.as_str())
            .into_iter()
            .collect(),
        Some(("step_completed", at)) => at
            .split_once('/')
            .and_then(|(wf, _)| workflows.get(wf))
            .map(|w| w.team.as_str())
            .into_iter()
            .collect(),
        Some(("document_updated", doc)) => workflows
            .values()
            .filter(|w| w.steps.iter().any(|s| s.document.as_deref() == Some(doc)))
            .map(|w| w.team.as_str())
            .collect(),
        _ => Vec::new(),
    };
    teams.is_empty() || teams.iter().any(|t| *t != team)
}

/// [`schedule_config`] of `root` for the loop's ticks (which call it off
/// the async worker): loaded again only when a config file or folder the
/// loader reads changed since the last load (a path, size or modification
/// time), else the last result.
pub fn config_source(root: PathBuf) -> ConfigSource {
    let last: Mutex<Option<(u64, ScheduleConfig)>> = Mutex::new(None);
    Arc::new(move || {
        let print = fingerprint(&root);
        let mut last = last.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((seen, config)) = last.as_ref()
            && *seen == print
        {
            return config.clone();
        }
        let config = schedule_config(&root);
        *last = Some((print, config.clone()));
        config
    })
}

/// The path, size and modification time of every config file and folder
/// the loader reads under `root` (am-config's list; hidden names skipped),
/// hashed; nothing is read.
fn fingerprint(root: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut entries = Vec::new();
    let mut dirs = Vec::new();
    for name in am_config::config_entries() {
        let path = root.join(name);
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_dir() => dirs.push(path),
            Ok(meta) => entries.push((path, meta.len(), meta.modified().ok())),
            Err(_) => {}
        }
    }
    while let Some(dir) = dirs.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                dirs.push(entry.path());
            } else {
                entries.push((entry.path(), meta.len(), meta.modified().ok()));
            }
        }
    }
    entries.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut h);
    h.finish()
}
