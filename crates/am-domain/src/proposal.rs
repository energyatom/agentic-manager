//! One Proposal shape (epic 4 story 10, part 1; AD-10, AD-15, AD-28).
//!
//! A Proposal is a seat's typed suggestion of a config change: patches to
//! project files, an effect summary, the things it cites and an optional
//! estimate. Its class is fixed when it is made, from the creating
//! attempt's committed taint ([`ProposalClass::of_attempt`]), never from
//! what it cites: a `tainted_origin` Proposal is never applied, and never
//! re-proposed. This module holds the types and their limits
//! ([`ProposalArgs::check`]); the store parses a model's JSON arguments
//! into them (am-domain keeps JSON as text, AD-4).

use crate::Taint;

/// The most patches one Proposal carries.
pub const MAX_PATCHES: usize = 20;
/// The longest patch `file` (bytes).
pub const MAX_FILE_BYTES: usize = 256;
/// The most segments of one op's `path`.
pub const MAX_PATH_SEGMENTS: usize = 32;
/// The longest effect summary (characters, not bytes).
pub const MAX_SUMMARY_CHARS: usize = 2000;
/// The most sources one Proposal cites.
pub const MAX_SOURCES: usize = 50;
/// Story 4.33a (DR-369; owner, 2026-12-15): the most ops in one patch.
pub const MAX_OPS_PER_PATCH: usize = 50;
/// The most ops in one Proposal, over all its patches.
pub const MAX_OPS: usize = 200;
/// The largest value of one `set` op (bytes of its JSON text).
pub const MAX_VALUE_BYTES: usize = 65_536;
/// The largest size of all patches together (bytes of their files, path
/// segments and values).
pub const MAX_PATCHES_BYTES: usize = 262_144;
/// The longest path segment (bytes).
pub const MAX_SEGMENT_BYTES: usize = 256;

/// A Proposal's class (AD-10): fixed at creation from the creating
/// attempt's committed taint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProposalClass {
    /// Made by an attempt that read untrusted content: never applied.
    TaintedOrigin,
    /// Made by a clean attempt: a person may apply it.
    Ordinary,
}

impl ProposalClass {
    /// The class as the journal spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            ProposalClass::TaintedOrigin => "tainted_origin",
            ProposalClass::Ordinary => "ordinary",
        }
    }

    /// The class spelled exactly `s`, if it is one.
    pub fn parse(s: &str) -> Option<ProposalClass> {
        [ProposalClass::TaintedOrigin, ProposalClass::Ordinary]
            .into_iter()
            .find(|c| c.as_str() == s)
    }

    /// The class of a Proposal made by an attempt of `taint`.
    pub fn of_attempt(taint: Taint) -> ProposalClass {
        if taint.is_tainted() {
            ProposalClass::TaintedOrigin
        } else {
            ProposalClass::Ordinary
        }
    }

    /// The class of a re-proposal of `predecessor` made by `creator`: the
    /// stricter of the two. A `tainted_origin` Proposal is never
    /// re-proposed.
    pub fn for_reproposal(
        predecessor: ProposalClass,
        creator: ProposalClass,
    ) -> Result<ProposalClass, String> {
        match (predecessor, creator) {
            (ProposalClass::TaintedOrigin, _) => Err(
                "a Proposal made by a step that read untrusted content is never re-proposed; start your own edit from it instead"
                    .to_string(),
            ),
            (ProposalClass::Ordinary, c) => Ok(c),
        }
    }
}

/// One operation of a config patch: set the value at `path` (the value as
/// compact JSON text) or remove it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchOp {
    Set {
        path: Vec<String>,
        value_json: String,
    },
    Remove {
        path: Vec<String>,
    },
}

impl PatchOp {
    /// The path the op names.
    pub fn path(&self) -> &[String] {
        match self {
            PatchOp::Set { path, .. } | PatchOp::Remove { path } => path,
        }
    }
}

/// The ops of one project file, named by its project-relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPatch {
    pub file: String,
    pub ops: Vec<PatchOp>,
}

/// What a Proposal cites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Row,
    Run,
    Document,
}

impl SourceKind {
    /// The kind as the journal spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Row => "row",
            SourceKind::Run => "run",
            SourceKind::Document => "document",
        }
    }

    /// The kind spelled exactly `s`, if it is one.
    pub fn parse(s: &str) -> Option<SourceKind> {
        [SourceKind::Row, SourceKind::Run, SourceKind::Document]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

/// One thing a Proposal cites, by kind and id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRef {
    pub kind: SourceKind,
    pub id: String,
}

/// A `propose_change` call's arguments, typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalArgs {
    pub patches: Vec<ConfigPatch>,
    pub summary: String,
    pub sources: Vec<SourceRef>,
    pub estimate_micro: Option<i64>,
}

impl ProposalArgs {
    /// The limits a Proposal's arguments keep, refused in words.
    pub fn check(&self) -> Result<(), String> {
        if self.patches.is_empty() || self.patches.len() > MAX_PATCHES {
            return Err(format!(
                "a Proposal carries 1 to {MAX_PATCHES} patches, and this one carries {}",
                self.patches.len()
            ));
        }
        let (mut ops, mut bytes) = (0usize, 0usize);
        for (i, patch) in self.patches.iter().enumerate() {
            check_file(&patch.file).map_err(|why| format!("patch {}: {why}", i + 1))?;
            if patch.ops.is_empty() {
                return Err(format!("patch {} has no ops", i + 1));
            }
            if patch.ops.len() > MAX_OPS_PER_PATCH {
                return Err(format!(
                    "patch {} carries {} ops, and a patch carries at most {MAX_OPS_PER_PATCH}",
                    i + 1,
                    patch.ops.len()
                ));
            }
            ops += patch.ops.len();
            bytes += patch.file.len();
            for (j, op) in patch.ops.iter().enumerate() {
                check_path(op.path())
                    .map_err(|why| format!("patch {}, op {}: {why}", i + 1, j + 1))?;
                bytes += op.path().iter().map(String::len).sum::<usize>();
                if let PatchOp::Set { value_json, .. } = op {
                    if value_json.len() > MAX_VALUE_BYTES {
                        return Err(format!(
                            "patch {}, op {}: its value is {} bytes, and a value is at most {MAX_VALUE_BYTES}",
                            i + 1,
                            j + 1,
                            value_json.len()
                        ));
                    }
                    bytes += value_json.len();
                }
            }
        }
        if ops > MAX_OPS {
            return Err(format!(
                "a Proposal carries at most {MAX_OPS} ops in all, and this one carries {ops}"
            ));
        }
        if bytes > MAX_PATCHES_BYTES {
            return Err(format!(
                "a Proposal's patches are at most {MAX_PATCHES_BYTES} bytes in all, and these are {bytes}"
            ));
        }
        let chars = self.summary.chars().count();
        if self.summary.trim().is_empty() || chars > MAX_SUMMARY_CHARS {
            return Err(format!(
                "a Proposal's summary is 1 to {MAX_SUMMARY_CHARS} characters, and this one is {chars}"
            ));
        }
        if self.sources.len() > MAX_SOURCES {
            return Err(format!(
                "a Proposal cites at most {MAX_SOURCES} sources, and this one cites {}",
                self.sources.len()
            ));
        }
        if self.sources.iter().any(|s| s.id.trim().is_empty()) {
            return Err("a cited source has an empty id".to_string());
        }
        if self.estimate_micro.is_some_and(|e| e < 0) {
            return Err("a Proposal's estimate is zero or more".to_string());
        }
        Ok(())
    }
}

/// A patch's file: a project-relative forward-slash path of at most
/// [`MAX_FILE_BYTES`] bytes, with no `..` segment, no leading `/`, no
/// segment naming the legacy runtime folder and (story 4.33a) no segment
/// starting with `.` (a hidden file or folder is never a config file).
fn check_file(file: &str) -> Result<(), String> {
    if file.is_empty() {
        return Err("its file is empty".to_string());
    }
    if file.len() > MAX_FILE_BYTES {
        return Err(format!(
            "its file is {} bytes, and a file is at most {MAX_FILE_BYTES}",
            file.len()
        ));
    }
    if file.starts_with('/') {
        return Err("its file starts with `/`; a file is relative to the project".to_string());
    }
    if file.contains('\\') {
        return Err("its file holds a backslash; a file uses forward slashes".to_string());
    }
    for segment in file.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(
                "its file holds an empty, `.` or `..` segment; a file stays inside the project"
                    .to_string(),
            );
        }
        // Any case: APFS is case-insensitive.
        if crate::runtime::is_legacy_component(segment) {
            return Err("its file is inside the app's runtime folder".to_string());
        }
        if segment.starts_with('.') {
            return Err(
                "its file holds a segment that starts with `.`; a hidden file or folder is never proposed"
                    .to_string(),
            );
        }
    }
    Ok(())
}

/// An op's path: 1 to [`MAX_PATH_SEGMENTS`] non-empty segments of at most
/// [`MAX_SEGMENT_BYTES`] bytes.
fn check_path(path: &[String]) -> Result<(), String> {
    if path.is_empty() || path.len() > MAX_PATH_SEGMENTS {
        return Err(format!(
            "a path has 1 to {MAX_PATH_SEGMENTS} segments, and this one has {}",
            path.len()
        ));
    }
    if path.iter().any(|s| s.is_empty()) {
        return Err("a path segment is empty".to_string());
    }
    if let Some(long) = path.iter().find(|s| s.len() > MAX_SEGMENT_BYTES) {
        return Err(format!(
            "a path segment is {} bytes, and a segment is at most {MAX_SEGMENT_BYTES}",
            long.len()
        ));
    }
    Ok(())
}
