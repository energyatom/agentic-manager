//! Epic org-seats-ui story 11 (AD-13, AD-15, AD-38): am-app's import desk,
//! behind the UI-class routes that open a department's zip and show it for
//! review (am-server's `ImportDesk`).
//!
//! The zip's bytes go to the isolated extract child alone; when the parser
//! cannot be isolated nothing is parsed. What the child answers is planned
//! with `am_config::department::plan_import`, as the terminal's import is,
//! and recorded as an import Proposal only when the plan can be applied.
//! Nothing else is written: the apply is `import_apply`'s.
//!
//! Every string of the review that came from the import is redacted, then
//! has its hidden characters escaped (`gate::shown_line`, `shown_text`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use am_api::{ImportFileDto, ImportReviewDto, ImportSectionDto, ImportTextDto, UntrustedTextDto};
use am_config::department::{
    FileChange, ImportFile, ImportPlan, ImportRefusal, plan_import, taken_files,
};
use am_domain::widening::WideningKind;
use am_domain::{Actor, BoxFuture};
use am_server::{ImportApplyRefusal, ImportRefusalKind};
use am_store::{NewImportProposal, Store};

use crate::extract::IsolatedCommand;
use crate::gate::{shown_line, shown_text};
use crate::import_apply::{refuse, stored, unplanned};
use crate::runtime::Places;

/// The desk of the project at `root`, recording in `store`.
pub fn desk(root: &Path, store: &Store, places: &Places) -> ImportDesk {
    ImportDesk {
        root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
        store: store.handle(),
        places: places.clone(),
        #[cfg(feature = "test-support")]
        parser: None,
    }
}

pub struct ImportDesk {
    root: PathBuf,
    store: Store,
    places: Places,
    #[cfg(feature = "test-support")]
    parser: Option<Result<IsolatedCommand, String>>,
}

impl ImportDesk {
    /// Tests only: the parser, or why it is not isolated.
    #[cfg(feature = "test-support")]
    pub fn with_parser(mut self, parser: Result<IsolatedCommand, String>) -> ImportDesk {
        self.parser = Some(parser);
        self
    }

    fn handle(&self) -> ImportDesk {
        ImportDesk {
            root: self.root.clone(),
            store: self.store.handle(),
            places: self.places.clone(),
            #[cfg(feature = "test-support")]
            parser: self.parser.clone(),
        }
    }

    async fn parser(&self) -> Result<IsolatedCommand, String> {
        #[cfg(feature = "test-support")]
        if let Some(parser) = &self.parser {
            return parser.clone();
        }
        crate::web_sources::isolated(&self.places).await
    }

    /// The zip's files, by their path in it.
    async fn read(
        &self,
        name: &str,
        zip: Vec<u8>,
    ) -> Result<BTreeMap<String, Vec<u8>>, ImportApplyRefusal> {
        let paused = |words: String| refuse(ImportRefusalKind::Paused, words);
        let isolated = self.parser().await.map_err(paused)?;
        isolated.checked_for(&self.root).map_err(paused)?;
        let caps = am_extract::ExtractCaps::default();
        let entries = crate::extract::zip_bytes_entries(&isolated, &self.root, name, zip, caps)
            .await
            .map_err(|words| {
                refuse(
                    ImportRefusalKind::Invalid,
                    format!("The zip could not be read: {words}. Nothing was written."),
                )
            })?;
        Ok(entries.into_iter().collect())
    }

    /// The plan of `files`; a refusal names no command, as a page shows it.
    fn plan(&self, files: &BTreeMap<String, Vec<u8>>) -> Result<ImportPlan, ImportApplyRefusal> {
        plan_import(&self.root, files).map_err(|e| match e {
            ImportRefusal::Invalid { .. } => unplanned(
                "the project has errors in its own files, so an import cannot be compared with it until they are fixed",
            ),
            other => unplanned(other),
        })
    }

    /// Plans `files` and, when the plan can be applied, records them.
    fn planned(
        &self,
        by: Actor,
        name: String,
        files: BTreeMap<String, Vec<u8>>,
    ) -> Result<ImportReviewDto, ImportApplyRefusal> {
        let plan = self.plan(&files)?;
        let id = if plan.can_apply() {
            let new = NewImportProposal {
                source: name.clone(),
                files: taken_files(&files),
            };
            let id = self.store.writer().propose_import(by, new).map_err(|e| {
                refuse(
                    ImportRefusalKind::Failed,
                    format!("The import could not be recorded: {e}. Nothing was written."),
                )
            })?;
            Some(id)
        } else {
            None
        };
        Ok(self.shown(id, &name, &plan))
    }

    fn shown(&self, id: Option<String>, source: &str, plan: &ImportPlan) -> ImportReviewDto {
        let (accounts, _) = crate::prices::this_macs_accounts(&self.places);
        let here: BTreeSet<&str> = am_domain::net::RESERVED_LOCAL_ACCOUNTS
            .into_iter()
            .chain(accounts.accounts.accounts().iter().map(|a| a.id.as_str()))
            .collect();
        ImportReviewDto {
            id: id.filter(|_| plan.can_apply()),
            source: untrusted("import:source".into(), shown_line(source)),
            shown: plan.fingerprint(),
            summary: summary(plan),
            files: files(plan),
            sections: sections(plan, &here),
            instructions: plan
                .instructions
                .iter()
                .enumerate()
                .map(|(i, t)| ImportTextDto {
                    file: untrusted(format!("import:instruction-{i}:file"), shown_line(&t.file)),
                    what: shown_line(&t.what),
                    text: untrusted(format!("import:instruction-{i}"), shown_text(&t.text)),
                })
                .collect(),
            errors: lines("errors", plan.errors.iter().map(ToString::to_string)),
        }
    }
}

/// A refusal's words may name what the import names.
fn escaped(r: ImportApplyRefusal) -> ImportApplyRefusal {
    ImportApplyRefusal {
        words: shown_text(&r.words),
        ..r
    }
}

impl am_server::ImportDesk for ImportDesk {
    fn open(
        &self,
        by: Actor,
        name: String,
        zip: Vec<u8>,
    ) -> BoxFuture<Result<ImportReviewDto, ImportApplyRefusal>> {
        let desk = self.handle();
        let name = named_safely(&name);
        Box::pin(async move {
            let files = desk.read(&name, zip).await.map_err(escaped)?;
            tokio::task::spawn_blocking(move || desk.planned(by, name, files))
                .await
                .unwrap_or_else(|e| Err(refuse(ImportRefusalKind::Failed, e.to_string())))
                .map_err(escaped)
        })
    }

    fn review(&self, id: &str) -> Result<ImportReviewDto, ImportApplyRefusal> {
        let record = stored(&self.store, id).map_err(escaped)?;
        let plan = self.plan(&record.files).map_err(escaped)?;
        Ok(self.shown(Some(record.id), &record.source, &plan))
    }
}

/// The name of the zip (or, from the terminal, the folder), as it is
/// recorded and shown: the dialog's title quotes it, so no quote of its own,
/// or character that looks like one, may end that, and a key in it is not
/// kept.
pub(crate) fn named_safely(name: &str) -> String {
    const QUOTES: [char; 12] = [
        '"', '\u{201C}', '\u{201D}', '\u{201E}', '\u{201F}', '\u{2033}', '\u{2036}', '\u{02BA}',
        '\u{02DD}', '\u{301D}', '\u{301E}', '\u{FF02}',
    ];
    shown_line(name).replace(QUOTES, "'")
}

/// `text`, already escaped, as the untrusted text it is.
fn untrusted(label: String, text: String) -> UntrustedTextDto {
    UntrustedTextDto {
        text,
        label,
        untrusted: true,
    }
}

fn lines(key: &str, all: impl IntoIterator<Item = String>) -> Vec<UntrustedTextDto> {
    all.into_iter()
        .enumerate()
        .map(|(i, line)| untrusted(format!("import:{key}-{i}"), shown_line(&line)))
        .collect()
}

fn files(plan: &ImportPlan) -> Vec<ImportFileDto> {
    // A new file has no diff, so its own text is shown: what no section has
    // a line for (an MCP server's address, a cap) is read there. A plan
    // with errors may hold a key, and is not applied: no text. The plan has
    // the text itself when a model's name in it is a key (story 12.66).
    let added = |f: &ImportFile| {
        let write = plan.writes.iter().find(|w| w.path == f.path)?;
        plan.can_apply().then(|| match &f.diff {
            Some(shown) => shown.clone(),
            None => String::from_utf8_lossy(&write.after).into_owned(),
        })
    };
    plan.files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let text = match f.change {
                FileChange::New => added(f),
                FileChange::Changed => f.diff.clone(),
                FileChange::Unchanged => None,
            };
            ImportFileDto {
                path: untrusted(format!("import:file-{i}"), shown_line(&f.path)),
                change: f.change.to_string(),
                diff: text.map(|t| untrusted(format!("import:file-{i}:diff"), shown_text(&t))),
            }
        })
        .collect()
}

/// What the import brings, one section per kind, those with a line only.
/// `here`: the Accounts this Mac has.
fn sections(plan: &ImportPlan, here: &BTreeSet<&str>) -> Vec<ImportSectionDto> {
    const TURNS_ON: [WideningKind; 2] =
        [WideningKind::CapabilityOn, WideningKind::CapabilityProvider];
    const GATES: [WideningKind; 1] = [WideningKind::GateWeakened];
    let widening = |wanted: &dyn Fn(&WideningKind) -> bool| -> Vec<String> {
        plan.widenings
            .iter()
            .filter(|w| wanted(&w.kind))
            .map(|w| w.sentence.clone())
            .collect()
    };
    let named = |(name, why): (&str, &str)| format!("{name}: {why}");
    // A line starts with the Account's id.
    let accounts = plan.accounts.iter().map(|line| {
        let id = line.split(" (").next().unwrap_or_default();
        if here.contains(id) {
            line.clone()
        } else {
            format!("{line}, not on this Mac yet")
        }
    });
    let mut gates = plan.review_gates.clone();
    gates.extend(widening(&|k| GATES.contains(k)));
    let also_paused = plan
        .outside_workflows()
        .into_iter()
        .map(|o| (o.workflow.as_str(), o.why.as_str()))
        .chain(plan.outside_sources())
        .map(named);
    let all: Vec<(&str, &str, Vec<String>)> = vec![
        ("teams", "Teams", plan.teams.clone()),
        ("tools", "Tools", plan.tools.clone()),
        ("mcp-servers", "MCP servers", plan.mcp_servers.clone()),
        (
            "schedules",
            "Schedules (they arrive paused)",
            plan.schedules.clone(),
        ),
        ("hosts", "Hosts it may reach", plan.hosts.clone()),
        (
            "capabilities",
            "Turns on",
            widening(&|k| TURNS_ON.contains(k)),
        ),
        // The rest of what the confirmation will list, so that none of it
        // is first read there.
        (
            "widens",
            "Also widens access",
            widening(&|k| !TURNS_ON.contains(k) && !GATES.contains(k)),
        ),
        ("accounts", "Accounts", accounts.collect()),
        ("accepts", "Hand-offs accepted", plan.accepts.clone()),
        ("hand-offs", "Hand-offs", plan.hand_offs.clone()),
        (
            "event-triggers",
            "Event triggers (they arrive paused)",
            plan.event_triggers.clone(),
        ),
        ("grants", "Table grants", plan.grants.clone()),
        ("review-gates", "Review gates", gates),
        (
            "seeds",
            "Reference files for this Mac",
            plan.runtime_seed.iter().map(|s| s.path.clone()).collect(),
        ),
        (
            "also-paused",
            "Also paused, outside the import",
            also_paused.collect(),
        ),
        (
            "dashboards",
            "Dashboards",
            plan.dashboards_shown
                .iter()
                .map(|d| named((&d.dashboard, &d.why)))
                .collect(),
        ),
        (
            "not-imported",
            "Not imported",
            plan.not_imported
                .iter()
                .map(|(path, why)| named((path, why)))
                .collect(),
        ),
    ];
    all.into_iter()
        .filter(|(_, _, found)| !found.is_empty())
        .map(|(key, heading, found)| ImportSectionDto {
            key: key.into(),
            heading: heading.into(),
            lines: lines(key, found),
        })
        .collect()
}

/// "adds 2 tools, 1 MCP server and 1 schedule": counts alone, so no word
/// of it comes from the import. Files are counted when it brings none of
/// the three.
fn summary(plan: &ImportPlan) -> String {
    // A line is `seat <id>: <tool>`; two seats may share a tool.
    let tools: BTreeSet<&str> = plan
        .tools
        .iter()
        .map(|t| t.split_once(": ").map_or(t.as_str(), |(_, tool)| tool))
        .collect();
    let mut parts = counted(&[
        (tools.len(), "tool"),
        (plan.mcp_servers.len(), "MCP server"),
        (plan.schedules.len(), "schedule"),
    ]);
    if parts.is_empty() {
        parts = counted(&[(plan.writes.len() + plan.runtime_seed.len(), "file")]);
    }
    let verb = if plan.files.iter().any(|f| f.change == FileChange::Changed) {
        "adds or changes"
    } else {
        "adds"
    };
    match parts.split_last() {
        None => "adds nothing new".into(),
        Some((last, [])) => format!("{verb} {last}"),
        Some((last, rest)) => format!("{verb} {} and {last}", rest.join(", ")),
    }
}

fn counted(all: &[(usize, &str)]) -> Vec<String> {
    all.iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} {what}{}", if *n == 1 { "" } else { "s" }))
        .collect()
}
