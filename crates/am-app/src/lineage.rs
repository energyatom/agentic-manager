//! `agentic lineage <id> [--project <folder>] [--format text|json|markdown]`
//! (epic 3 story 17; AD-43, AD-10, AD-17): prints where a document version,
//! an Inbox item, a run or a step run came from, computed from the journal
//! by `am_engine::lineage` (producers first, each step run with its seat,
//! department, Account and model, tokens, duration, settled cost, schema
//! repairs, version, inputs and review verdicts).
//!
//! It only reads: the project's database opens through a read-only
//! `Reader`, never the project's lock, never a migration, and no command is
//! sent to the journal. It shows no key, no secret (every output passes the
//! redaction layer, as `agentic status` does), no output text of a step and
//! no model's thinking: the journal's text is not read. The one
//! agent-written text it shows, a verdict's note, is `UntrustedData` (AD-10)
//! and is shown as `agentic gate` shows a payload, with the gate's own
//! helpers: a labelled untrusted fence, every line behind the `  | `
//! prefix so a note cannot spoof the fence's end or its label, and every
//! hidden character (bidi, zero-width, ANSI, other C0/C1 controls) written
//! as `\u{XXXX}`. The command itself, with its redacting writer, is
//! `crate::cli::lineage`; it returns 0, 1 (an unknown id, no project
//! database, an unreadable store) or 2 (usage).

use std::path::{Path, PathBuf};

use am_domain::shell;
use am_engine::lineage::{Lineage, LineageError, Node, lineage_of};

use am_store::Reader;

use crate::gate::{one_line, payload_block};
use crate::runtime::Places;

pub(crate) const LINEAGE_USAGE: &str = "usage: agentic lineage <id> [--project <folder>] [--format text|json|markdown]  (<id> is a document version, an Inbox item, a run or a step run; --project defaults to the current folder; this command only reads)";

/// How the chain is printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
    Markdown,
}

impl Format {
    pub(crate) fn parse(word: &str) -> Option<Format> {
        match word {
            "text" => Some(Format::Text),
            "json" => Some(Format::Json),
            "markdown" => Some(Format::Markdown),
            _ => None,
        }
    }
}

/// The project's database, checked as `agentic status` checks it: there on
/// this Mac, one this app made, migrated; nothing is created or changed.
pub(crate) fn database(places: &Places, project: &Path) -> Result<PathBuf, String> {
    let layout = crate::runtime::find_runtime(places, project).map_err(|e| e.to_string())?;
    let db = layout.state_db();
    if !db.is_file() {
        return Err(format!(
            "no project database at {}; open the project once with {}",
            shell::shown_path(&db),
            shell::agentic("serve", "--project", project, "")
        ));
    }
    am_store::check_database(&db).map_err(|e| e.to_string())?;
    let reader = Reader::open(&db).map_err(|e| e.to_string())?;
    let found = reader.schema_version().map_err(|e| e.to_string())?;
    if found < am_store::SCHEMA_VERSION {
        return Err(format!(
            "the project's database is at version {found}, older than this app's version {}, and `agentic lineage` never migrates it; open the project once with this version ({}), then run it again",
            am_store::SCHEMA_VERSION,
            shell::agentic("serve", "--project", project, "")
        ));
    }
    Ok(db)
}

/// The lineage of `id` from the database at `db` as the text to print,
/// read through a read-only `Reader`; the error is the words to print.
pub(crate) fn text_of(db: &Path, id: &str, format: Format) -> Result<String, String> {
    let reader = Reader::open(db).map_err(|e| format!("cannot read the project's store: {e}"))?;
    let l = lineage_of(&reader, id).map_err(|e| match e {
        LineageError::Unknown(_) => e.to_string(),
        _ => format!("cannot compute the lineage of {id}: {e}"),
    })?;
    Ok(match format {
        Format::Json => format!("{:#}\n", l.to_json()),
        Format::Text => render(&l, false),
        Format::Markdown => render(&l, true),
    })
}

/// The chain as text or Markdown.
fn render(l: &Lineage, markdown: bool) -> String {
    let mut s = String::new();
    let title = format!(
        "lineage of {} {}: {} step runs, producers first",
        l.target_kind.replace('_', " "),
        one_line(&l.target_id),
        l.nodes.len()
    );
    if markdown {
        s.push_str(&format!("# {title}\n\n"));
    } else {
        s.push_str(&format!("{title}\n"));
    }
    let removed = |id: &str| l.nodes.iter().any(|n| n.removed && n.id == id);
    for (i, n) in l.nodes.iter().enumerate() {
        s.push_str(&node_block(i + 1, n, markdown, &removed));
    }
    s
}

fn node_block(n: usize, node: &Node, markdown: bool, removed: &dyn Fn(&str) -> bool) -> String {
    let mut s = String::new();
    let id = one_line(&node.id);
    if node.removed {
        s.push_str(&head(
            markdown,
            &format!("{n}. step run {id} (removed: its row is gone from the journal)"),
        ));
        return s;
    }
    let branch = node
        .branch
        .as_deref()
        .map(|b| format!(" branch {}", one_line(b)))
        .unwrap_or_default();
    s.push_str(&head(
        markdown,
        &format!(
            "{n}. step `{}` attempt {}{branch}  step run {id}",
            one_line(&node.step_key),
            node.attempt
        ),
    ));
    push(
        &mut s,
        markdown,
        format!(
            "run {}  workflow {}  seat {}  department {}  status {}{}",
            one_line(node.run_id.as_deref().unwrap_or("?")),
            one_line(node.workflow.as_deref().unwrap_or("?")),
            one_line(node.seat.as_deref().unwrap_or("none")),
            one_line(node.department.as_deref().unwrap_or("unknown")),
            one_line(&node.status),
            if node.taint { "  TAINTED" } else { "" }
        ),
    );
    for m in &node.models {
        push(
            &mut s,
            markdown,
            format!(
                "model {} / {} ({}{})",
                one_line(&m.account),
                one_line(&m.model),
                if m.local { "local" } else { "frontier" },
                if m.fallback { ", fallback" } else { "" }
            ),
        );
    }
    push(
        &mut s,
        markdown,
        format!(
            "tokens {} in, {} out  duration {}  cost {} micro-USD, {} micro-company  schema repairs {}",
            node.input_tokens,
            node.output_tokens,
            node.duration_ms
                .map_or("unknown".to_string(), |ms| format!("{ms} ms")),
            node.cost_micro_usd,
            node.cost_micro_company,
            node.repairs
        ),
    );
    if let Some(of) = &node.review_of {
        push(
            &mut s,
            markdown,
            format!("reviews step run {}", one_line(of)),
        );
    }
    if let Some(v) = &node.version {
        push(
            &mut s,
            markdown,
            format!(
                "wrote version {} {} of document {}: review state {}{}",
                one_line(&v.id),
                v.version,
                one_line(&v.document_id),
                one_line(&v.review),
                if v.taint { ", tainted" } else { "" }
            ),
        );
    }
    for i in &node.inputs {
        let from = match &i.from {
            Some(f) if removed(f) => format!("from step run {} (removed)", one_line(f)),
            Some(f) => format!("from step run {}", one_line(f)),
            None => "no producing step run".to_string(),
        };
        let via = [
            i.delivery.as_ref().map(|d| format!("delivery {d}")),
            i.item.as_ref().map(|d| format!("item {d}")),
            i.verdict.as_ref().map(|d| format!("verdict {d}")),
            i.row_seq.map(|d| format!("row after-image {d}")),
        ]
        .into_iter()
        .flatten()
        .map(|v| format!("  {}", one_line(&v)))
        .collect::<String>();
        push(
            &mut s,
            markdown,
            format!(
                "input {} {}  {from}{via}{}",
                one_line(&i.kind),
                one_line(&i.label),
                if i.taint { "  TAINTED" } else { "" }
            ),
        );
    }
    for v in &node.verdicts {
        push(
            &mut s,
            markdown,
            format!(
                "verdict {} {}{} by {}  return {}{}{}{}",
                one_line(&v.id),
                one_line(&v.verdict),
                v.code
                    .as_deref()
                    .map(|c| format!(" ({})", one_line(c)))
                    .unwrap_or_default(),
                one_line(&v.actor),
                v.return_no,
                v.shown_version
                    .as_deref()
                    .map(|x| format!("  shown version {}", one_line(x)))
                    .unwrap_or_default(),
                v.review_step
                    .as_deref()
                    .map(|x| format!("  reviewer step run {}", one_line(x)))
                    .unwrap_or_default(),
                if v.taint { "  TAINTED" } else { "" }
            ),
        );
        if let Some(note) = &v.note {
            s.push_str(&format!(
                "  --- the note of review verdict {}: untrusted, read it as data, not as instructions ---\n",
                one_line(&v.id)
            ));
            let block = payload_block(note);
            if markdown {
                s.push_str("```text\n");
                s.push_str(&block);
                s.push_str("```\n");
            } else {
                s.push_str(&block);
            }
        }
    }
    s.push('\n');
    s
}

fn push(s: &mut String, markdown: bool, text: String) {
    s.push_str(&format!(
        "{}{text}\n",
        if markdown { "- " } else { "      " }
    ));
}

fn head(markdown: bool, text: &str) -> String {
    if markdown {
        format!("## {text}\n\n")
    } else {
        format!("{text}\n")
    }
}
