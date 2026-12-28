//! Story 5.19 (AD-32, AD-15): a person's decision on a project's id, *Keep
//! this project's state* or *Treat as new project*. A child of `writer`, so
//! it uses the writer's private sequence.

use am_domain::{Actor, AuditNote, HistoryEntry, HistoryKind, NewIntent, ProjectId};

use super::{
    Begun, Change, ConfigWriter, WriteError, Written, insert_after_schema_version, linediff,
    secret_lines_of, sha256_hex,
};

/// A person's decision on the `project_id` in `company.yaml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigIdentityDecision {
    /// The id the project has from now on (UUIDv7, lowercase hyphenated).
    pub project_id: String,
    /// The sha256 of `company.yaml` as the person was shown it.
    pub before_sha256: String,
    /// The decision's audit entries, committed with the intent, before
    /// anything on disk changes.
    pub audit: Vec<AuditNote>,
}

impl ConfigWriter {
    /// Writes `decision`'s id as `company.yaml`'s `project_id`: the value
    /// alone is replaced, or a missing line put after `schema_version`, and
    /// every other byte stays. The audit entries commit with the intent;
    /// then `before_write` runs (the caller's root record), and only then
    /// the file changes. A `before_write` that fails leaves the file as it
    /// was. Refused for anyone but a person, when the file is not the one
    /// shown, or when the change is not just that id.
    ///
    /// The intent carries no hash of the project's files, so the approved
    /// grant set never follows it (AD-16).
    ///
    /// `None`: with the id in place the file still differs from its last
    /// History entry. The id is written and audited, with no entry, so those
    /// other edits wait for a Reload as before.
    pub fn decide_identity(
        &self,
        by: Actor,
        decision: ConfigIdentityDecision,
        before_write: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Option<HistoryEntry>, WriteError> {
        if !matches!(by, Actor::Human { .. }) {
            return Err(WriteError::NotOwner {
                actor: by.describe(),
            });
        }
        let _one = self.serial()?;
        let id = ProjectId::parse(&decision.project_id).ok_or_else(|| {
            WriteError::BadEdit(format!(
                "'{}' is not a project id (a lowercase UUIDv7)",
                decision.project_id
            ))
        })?;
        let file = "company.yaml";
        self.resolve(file)?;
        let before = self.read(file)?;
        if sha256_hex(&before) != decision.before_sha256 {
            return Err(WriteError::ChangedOnDisk {
                files: vec![file.to_string()],
            });
        }
        let after = std::str::from_utf8(&before)
            .ok()
            .and_then(|text| with_project_id(text, id))
            .ok_or_else(|| WriteError::NotEditable {
                file: file.to_string(),
                reason: "its project_id does not stand on a line of its own at the top level"
                    .into(),
            })?
            .into_bytes();
        if after == before {
            return Err(WriteError::NoChange(format!(
                "{file} already holds this project_id"
            )));
        }
        // As for `assign_identity`: an identity never widens (AD-15).
        self.step_checks(file, &before, &after)?;
        let last = self.history.entries(Some(file.to_string()))?.pop();
        if last.is_some_and(|e| e.after_sha256 != sha256_hex(&after)) {
            self.decide_beside_edits(by, file, before, after, decision.audit, before_write)?;
            return Ok(None);
        }
        self.write_step_reaching(
            by,
            file,
            Change {
                kind: HistoryKind::Edit,
                ref_entry: None,
                before,
                after,
                audit: Vec::new(),
            },
            None,
            Begun::Decided(decision.audit, before_write),
            &mut false,
        )
        .map(Some)
    }

    /// The write of a decision in a file that holds other edits made outside
    /// the app. A History entry would take those in as if a Reload had
    /// applied them (AD-16), so the intent, once it has carried the audit
    /// entries, goes before the file changes: at no moment, a crash
    /// included, can it be completed into an entry.
    fn decide_beside_edits(
        &self,
        by: Actor,
        file: &str,
        before: Vec<u8>,
        after: Vec<u8>,
        audit: Vec<AuditNote>,
        before_write: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), WriteError> {
        let lines = secret_lines_of(self.kind_of(file), file, &before);
        if !lines.is_empty() {
            return Err(WriteError::Secret {
                file: file.to_string(),
                lines,
            });
        }
        for p in self.history.pending_intents()? {
            if p.intent.file == file {
                self.settle(p)?;
            }
        }
        let intent = NewIntent {
            file: file.to_string(),
            kind: HistoryKind::Edit,
            ref_entry: None,
            before_sha256: sha256_hex(&before),
            after_sha256: sha256_hex(&after),
            diff: linediff::unified(file, &before, &after),
            before: before.clone(),
            after: after.clone(),
            audit: Vec::new(),
            tracked_before_sha256: None,
        };
        let id = self
            .history
            .begin_decided_intent(by.clone(), intent, audit)?;
        self.history.drop_intent(by, id)?;
        if self.read(file)? != before {
            return Err(WriteError::ChangedOnDisk {
                files: vec![file.to_string()],
            });
        }
        before_write().map_err(WriteError::Interrupted)?;
        // Not remembered as the app's own: the watcher may name the file.
        self.replace(file, &after).map_err(|e| match e {
            Written::No(e) | Written::Maybe(e) => e,
        })
    }
}

/// `text` with `id` as its top-level `project_id`; `None` when that cannot
/// be done by one line, or would leave another id there.
fn with_project_id(text: &str, id: ProjectId) -> Option<String> {
    let mut at = 0;
    let mut out = None;
    for line in text.split_inclusive('\n') {
        if let Some(value) = value_span(line) {
            let gap = if line[..value.start].ends_with(':') {
                " "
            } else {
                ""
            };
            let end = if line[value.end..].starts_with('#') {
                " "
            } else {
                ""
            };
            let (from, to) = (at + value.start, at + value.end);
            out = Some(format!("{}{gap}{id}{end}{}", &text[..from], &text[to..]));
            break;
        }
        at += line.len();
    }
    let out = match out {
        Some(out) => out,
        None => insert_after_schema_version(text, &format!("project_id: {id}"))?,
    };
    // A value over several lines, or a second key, is read back as something
    // else: refused rather than guessed at.
    let head = crate::company_head(&out).ok()?;
    (head.project_id == Some(id)).then_some(out)
}

/// Where the value of a top-level `project_id:` stands in `line` (empty
/// when it has none).
fn value_span(line: &str) -> Option<std::ops::Range<usize>> {
    let blank = [' ', '\t'];
    let rest = line.strip_prefix("project_id")?;
    let rest = rest.trim_start_matches(blank).strip_prefix(':')?;
    let value = rest.trim_start_matches(blank);
    let start = line.len() - value.len();
    let quote = value.chars().next().filter(|c| ['"', '\''].contains(c));
    let len = match quote {
        Some(q) => value[1..].find(q)? + 2,
        None if value.starts_with('#') => 0,
        None => {
            let plain = value.trim_end_matches(['\r', '\n']);
            let cut = plain.find(" #").or_else(|| plain.find("\t#"));
            plain[..cut.unwrap_or(plain.len())]
                .trim_end_matches(blank)
                .len()
        }
    };
    Some(start..start + len)
}
