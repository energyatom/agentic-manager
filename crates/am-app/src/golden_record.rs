//! Story 4.13 (AD-33 as amended; owner, 2026-12-27): the record
//! `agentic golden-local --record` leaves of a run on a real local model, so
//! `just release-check` can tell whether the commit about to be tagged was
//! tried. It is one owner-only JSON file per commit,
//! [`am_domain::AppDataLayout::golden_record`], and holds exactly: `sha`,
//! `clean`, `template` (its path in this repository), `workflow`, `model`,
//! `run_id`, `result` (`pass` or `fail`) and `repairs` (per step). It never
//! holds a key, a prompt, an answer or a path of this Mac.
//! `fixtures/golden-local/record.json` is the example both sides' tests read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use am_store::{CallPurpose, Reader};

use crate::runtime::Places;

/// The commit golden-local runs from, and whether every tracked file is as
/// committed there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceState {
    pub sha: String,
    pub clean: bool,
}

/// Reads the [`SourceState`], or says why it cannot.
pub type SourceReader = Arc<dyn Fn() -> Result<SourceState, String> + Send + Sync>;

/// The state, when asked, of the repository folder this binary was built in;
/// `just golden-local` builds it from there just before.
pub fn built_from() -> SourceReader {
    Arc::new(|| repo_state(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")))
}

/// The state of the git repository at `root`; untracked files do not count.
pub fn repo_state(root: &Path) -> Result<SourceState, String> {
    let git = |args: &[&str]| -> Result<String, String> {
        let mut command = Command::new("git");
        command
            .args(["-c", "core.fsmonitor=false"])
            .args(args)
            .current_dir(root);
        // The repository is the one at `root`, whatever a hook exported.
        for name in ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE"] {
            command.env_remove(name);
        }
        let out = command
            .output()
            .map_err(|e| format!("git cannot be started: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "`git {}` failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let sha = git(&["rev-parse", "--verify", "HEAD"])?;
    let changed = git(&["status", "--porcelain", "--untracked-files=no"])?;
    Ok(SourceState {
        sha,
        clean: changed.is_empty(),
    })
}

/// What the record says of one finished golden-local.
pub(crate) struct Outcome<'a> {
    /// The state when golden-local started.
    pub start: &'a SourceState,
    /// The state when it ended, if it could be read.
    pub end: Option<SourceState>,
    pub model: &'a str,
    /// The template folder, resolved ([`in_repository`] shortens it).
    pub template: &'a Path,
    pub workflow: &'a str,
    pub run_id: &'a str,
    pub passed: bool,
}

/// Takes an older record of the commit `sha` away as a new run starts, so
/// no pass outlives a later run that ended without a record (a crash).
pub(crate) fn forget(places: &Places, sha: &str) -> Result<(), String> {
    let path = places.user.golden_record(sha);
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Every step (a branch, a review) of the run whose last attempt did not
/// succeed, or with an attempt whose answer was still not valid after its
/// repair. A run can still succeed past one: the owner goes on with the
/// finished branches of a fan-out, or an unclear review returns the work and
/// a later one approves.
pub(crate) fn unfinished(state_db: &Path, run_id: &str) -> Result<Vec<String>, String> {
    let read = || -> Result<Vec<String>, am_store::StoreError> {
        let reader = Reader::open(state_db)?;
        let unclear: Vec<String> = reader
            .verdicts_of_run(run_id)?
            .into_iter()
            .filter(|v| v.verdict == "unclear")
            .filter_map(|v| v.review_step_run_id)
            .collect();
        let mut last = BTreeMap::new();
        let mut invalid = Vec::new();
        // In attempt order, so each step's last attempt stays.
        for step in reader.steps(run_id)? {
            let name = name(&step);
            let repaired = |calls: Vec<am_store::CallRow>| {
                calls.iter().any(|c| c.purpose == CallPurpose::Repair)
            };
            if unclear.contains(&step.id)
                || (step.status == "failed" && repaired(reader.calls_for_step(&step.id)?))
            {
                invalid.push(format!("{name} (no valid answer after its repair)"));
            }
            last.insert(name, step.status);
        }
        invalid.extend(
            last.into_iter()
                .filter(|(_, status)| status != "succeeded")
                .map(|(name, status)| format!("{name} ({status})")),
        );
        Ok(invalid)
    };
    read().map_err(|e| format!("the run's steps cannot be read: {e}"))
}

/// A step by its key; a branch is `<step>/<branch>`, a review `<step>.review`.
fn name(step: &am_store::StepRow) -> String {
    match &step.branch_key {
        Some(branch) => format!("{}/{branch}", step.step_key),
        None => step.step_key.clone(),
    }
}

/// `template` by its path in this repository, so the record names no folder
/// of this Mac.
fn in_repository(template: &Path) -> Result<String, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .ok()
        .and_then(|repo| Some(template.strip_prefix(repo).ok()?.to_str()?.to_string()))
        .ok_or_else(|| "the template is not in this repository".to_string())
}

/// Writes the record of `outcome`, replacing an older one of that commit;
/// the repairs are read from the run's journal at `state_db`.
pub(crate) fn write(
    places: &Places,
    state_db: &Path,
    outcome: &Outcome<'_>,
) -> Result<PathBuf, String> {
    let repairs = repairs(state_db, outcome.run_id)
        .map_err(|e| format!("the run's repairs cannot be read: {e}"))?;
    let record = serde_json::json!({
        "sha": outcome.start.sha,
        "template": in_repository(outcome.template)?,
        "workflow": outcome.workflow,
        "clean": outcome.start.clean && outcome.end.as_ref() == Some(outcome.start),
        "model": outcome.model,
        "run_id": outcome.run_id,
        "result": if outcome.passed { "pass" } else { "fail" },
        "repairs": repairs,
    });
    let path = places.user.golden_record(&outcome.start.sha);
    let write = || -> Result<(), crate::runtime::Refusal> {
        crate::runtime::ensure_private_dir(places.user.dir())?;
        crate::runtime::ensure_private_dir(&places.user.golden_records())?;
        crate::runtime::replace_file(&path, format!("{record:#}\n").as_bytes())
    };
    write().map_err(|why| why.to_string())?;
    Ok(path)
}

/// The repairs of every step of the run that called a model, over all its
/// attempts.
fn repairs(state_db: &Path, run_id: &str) -> Result<BTreeMap<String, u32>, am_store::StoreError> {
    let reader = Reader::open(state_db)?;
    let mut out = BTreeMap::new();
    for step in reader.steps(run_id)? {
        let calls = reader.calls_for_step(&step.id)?;
        if calls.is_empty() {
            continue;
        }
        // An attempt has at most one repair (AD-36); its retries and
        // fallbacks are more calls of that one.
        let repaired = calls.iter().any(|c| c.purpose == CallPurpose::Repair);
        *out.entry(name(&step)).or_insert(0) += u32::from(repaired);
    }
    Ok(out)
}
