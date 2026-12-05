//! What a reviewer is shown besides the held hand-off (epic 4 story 22;
//! AD-42 *Reviewer sees the producing step's inputs* and *Reviewer's
//! reach*, AD-36, AD-10, AD-43; amended 2026-12-05).
//!
//! One function, [`shown_inputs`], reads the producing attempt's own
//! journaled edges (never another attempt's, never a lineage walk) of
//! these kinds, each through its producer-side read site:
//!
//! - **handoff**: a `next` output (`step_output`), a fan-in's branch
//!   outputs (`branch_output`) and a received hand-off (`handoff`, read
//!   through the one hand-off input assembly, `run::hand_off_input`);
//! - **rows**: the `row` edges of the producer's journaled declared table,
//!   read through `row_inputs::read_rows` at the after-image each edge
//!   names, never as the row is now.
//!
//! AD-42's third kind, a document the producer named, comes with its read
//! site and its tests in epic 7 story 2 (owner, 2026-12-05); no step reads
//! a named document before then, so no producer has such an edge. Nothing
//! else is shown (plan inputs, loop-back reasons, notes, other tables'
//! rows, file parts). Every shown input is [`UntrustedData`] in its
//! own fence labelled `input:<edge label>`, whatever its taint: a clean
//! output too. Rows are shown only within the reviewer's
//! [`Reach`] (its team's own, or granted to it in the run's pinned
//! snapshot); [`out_of_reach`] says so in words before any content is
//! read. Its callers are the AI review's assembly (`review.rs`) and
//! `agentic gate`'s review display (`cargo xtask check-deps`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use am_domain::rows::RowInput;
use am_domain::{Part, UntrustedContent, UntrustedData};
use am_store::{Reader, StepInput, StepRow, StoreError};

use crate::{row_inputs, run};

/// The most text a review is shown (owner, 2026-12-05): the held
/// payload's bytes plus the shown inputs' bytes, 1 MiB. Over it the gate
/// fails before any review call or item; nothing is cut.
pub const REVIEW_TEXT_MAX_BYTES: usize = 1_048_576;

/// The bound in the words a refusal shows.
pub const BOUND_WORDS: &str = "1 MiB (1,048,576 bytes)";

/// The label prefix of a shown input's fence.
pub const SHOWN_PREFIX: &str = "input:";

/// What the reviewer seat may read (AD-42 *Reviewer's reach*), as am-app
/// builds it from the run's pinned snapshot: the tables its team owns or
/// is granted. A hand-off input needs none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reach {
    pub seat: String,
    pub team: String,
    pub tables: BTreeSet<String>,
}

/// The kinds of input a review is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShownKind {
    HandOff,
    Rows,
}

impl ShownKind {
    /// The kind as the shown record names it.
    pub fn as_str(self) -> &'static str {
        match self {
            ShownKind::HandOff => "handoff",
            ShownKind::Rows => "rows",
        }
    }
}

/// What a review is shown of its producing attempt: the fenced inputs in
/// the producer's edge order, their kinds and their text bytes (the
/// inputs' only, not the payload's).
#[derive(Clone, PartialEq, Eq)]
pub struct Shown {
    pub producer: String,
    pub parts: Vec<UntrustedData>,
    pub kinds: BTreeSet<ShownKind>,
    pub bytes: usize,
}

/// The inputs' text is never printed: labels, kinds and bytes only.
impl fmt::Debug for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shown")
            .field("producer", &self.producer)
            .field(
                "labels",
                &self.parts.iter().map(|p| p.label()).collect::<Vec<_>>(),
            )
            .field("kinds", &self.kinds)
            .field("bytes", &self.bytes)
            .finish()
    }
}

impl Shown {
    /// The kinds as the shown record takes them.
    pub fn kind_names(&self) -> Vec<String> {
        self.kinds.iter().map(|k| k.as_str().to_string()).collect()
    }
}

/// One producer edge of a shown kind, in journal order.
struct Edge {
    kind: ShownKind,
    input: StepInput,
    delivery: Option<String>,
}

/// The producer's own edges of the shown kinds, in journal order,
/// with its declared table (the rows shown are that table's only).
fn shown_edges(reader: &Reader, producer: &StepRow) -> Result<Vec<Edge>, StoreError> {
    let table = reader
        .attempt_writes(&producer.id)?
        .and_then(|w| w.table)
        .map(|t| format!("row:{t}/"));
    let all = reader.lineage_inputs(&producer.id)?;
    // A step that read a hand-off reads nothing else (`inputs_of` returns
    // after it), so its `row` edges are the delivery's rows, shown with the
    // hand-off (no grant needed), never as the declared table's.
    let received = all.iter().any(|e| e.kind == "handoff");
    let mut edges = Vec::new();
    for e in all {
        let kind = match e.kind.as_str() {
            "step_output" | "branch_output" | "handoff" => ShownKind::HandOff,
            "row" if !received && table.as_ref().is_some_and(|t| e.label.starts_with(t)) => {
                ShownKind::Rows
            }
            _ => continue,
        };
        edges.push(Edge {
            kind,
            input: StepInput {
                kind: e.kind,
                from_step_run: e.from_step_run,
                from_item: e.from_item,
                from_row: e.from_row,
                label: e.label,
                taint: e.taint,
            },
            delivery: e.from_delivery,
        });
    }
    Ok(edges)
}

/// The table of a `row:<table>/<id>@<v>` label.
fn table_of(label: &str) -> &str {
    label
        .strip_prefix("row:")
        .and_then(|rest| rest.split_once('/'))
        .map_or("", |(t, _)| t)
}

/// The reviewer's reach over the producer's edges (AD-42 *Reviewer's
/// reach*), checked before any content is read: `Some(words)` naming the
/// first table the reviewer seat may not read and the missing
/// grant; `None` when it may read every one (a hand-off needs no grant).
pub fn out_of_reach(
    reader: &Reader,
    producer: &StepRow,
    reach: &Reach,
) -> Result<Option<String>, StoreError> {
    let who = format!("seat `{}` of team `{}`", reach.seat, reach.team);
    for e in shown_edges(reader, producer)? {
        match e.kind {
            ShownKind::Rows => {
                let table = table_of(&e.input.label);
                if !reach.tables.contains(table) {
                    return Ok(Some(format!(
                        "{who} holds no grant to table `{table}`, whose rows step `{}` read, so it is not shown them (add the grant to the table's `grants:`, or name a reviewer of the table's team)",
                        producer.step_key
                    )));
                }
            }
            ShownKind::HandOff => {}
        }
    }
    Ok(None)
}

/// The words of a payload plus inputs over [`REVIEW_TEXT_MAX_BYTES`];
/// `None` within it (exactly the bound passes).
pub fn over_bound(step: &str, payload: usize, inputs: usize) -> Option<String> {
    let total = payload + inputs;
    (total > REVIEW_TEXT_MAX_BYTES).then(|| {
        format!(
            "the hand-off of step `{step}` ({payload} bytes) and the inputs it was made from ({inputs} bytes) come to {total} bytes, past the {BOUND_WORDS} a review is shown; nothing is cut, so the review does not start"
        )
    })
}

/// A shown input's fence: `part`'s text under `input:<label>`, kept as a
/// row's part when it is one. `Err` for a part that is not text.
fn fenced_as(label: &str, part: Part) -> Result<(UntrustedData, usize), String> {
    let label = format!("{SHOWN_PREFIX}{label}");
    match part {
        Part::Trusted(t) => {
            let text = t.text().to_string();
            let n = text.len();
            Ok((UntrustedData::text(label, text), n))
        }
        Part::Untrusted(u) => {
            let row = u.row_shown();
            match u.into_content() {
                UntrustedContent::Text(text) => {
                    let n = text.len();
                    let part = match row {
                        Some(r) => UntrustedData::row_text(label, r.row_id(), r.version(), text),
                        None => UntrustedData::text(label, text),
                    };
                    Ok((part, n))
                }
                UntrustedContent::File(_) => Err(format!("the input {label} is not text")),
            }
        }
        _ => Err(format!("the input {label} is not text")),
    }
}

/// A received hand-off's parts, each in its own fence: its edge part under
/// `input:<hand-off label>`, and (a rows payload) each delivered row under
/// `input:<row edge label>`, keeping the row's engine id and version
/// outside the fence; never joined into one text.
fn hand_off_fences(parts: Vec<Part>) -> Result<Vec<(UntrustedData, usize)>, String> {
    parts
        .into_iter()
        .map(|part| {
            let label = match &part {
                Part::Untrusted(u) => u.label().to_string(),
                Part::Trusted(t) => t.label().to_string(),
                _ => String::new(),
            };
            fenced_as(&label, part)
        })
        .collect()
}

/// The text of a producer's output as a fence under `input:<label>`.
fn output_fence(label: &str, output: String) -> (UntrustedData, usize) {
    let n = output.len();
    (
        UntrustedData::text(format!("{SHOWN_PREFIX}{label}"), output),
        n,
    )
}

/// The inputs the review of `producer` is shown, within `reach`:
/// `Ok(Err(words))` when the reviewer may not read one (no content is read
/// then) or one cannot be read; the words name store and config ids only.
/// Reading writes nothing.
pub fn shown_inputs(
    reader: &Reader,
    producer: &StepRow,
    reach: &Reach,
) -> Result<Result<Shown, String>, StoreError> {
    if let Some(words) = out_of_reach(reader, producer, reach)? {
        return Ok(Err(words));
    }
    let edges = shown_edges(reader, producer)?;
    let journaled: Vec<StepInput> = edges.iter().map(|e| e.input.clone()).collect();
    // Rows at the after-images the producer read, through their one read
    // site, once.
    let mut rows = Vec::new();
    for e in edges.iter().filter(|e| e.kind == ShownKind::Rows) {
        let id = e.input.label[format!("row:{}/", table_of(&e.input.label)).len()..]
            .split('@')
            .next()
            .unwrap_or_default();
        let Ok(row_id) = uuid::Uuid::parse_str(id) else {
            return Ok(Err(format!(
                "the row input `{}` of step `{}` names no row id",
                e.input.label, producer.step_key
            )));
        };
        rows.push(RowInput {
            table_id: table_of(&e.input.label).to_string(),
            row_id,
        });
    }
    let mut placed: BTreeMap<String, Part> = BTreeMap::new();
    if !rows.is_empty() {
        match row_inputs::read_rows(reader, &rows, Some(&journaled))? {
            Ok(reads) => {
                for read in reads {
                    placed.insert(read.input.label.clone(), Part::from(read.part));
                }
            }
            Err(why) => return Ok(Err(why)),
        }
    }
    let outputs: BTreeMap<String, Option<String>> = match reader.lineage_step(&producer.id)? {
        Some(step) => reader
            .steps(&step.run_id)?
            .into_iter()
            .map(|s| (s.id, s.output))
            .collect(),
        None => BTreeMap::new(),
    };
    let mut shown = Shown {
        producer: producer.id.clone(),
        parts: Vec::new(),
        kinds: BTreeSet::new(),
        bytes: 0,
    };
    for e in edges {
        let label = e.input.label.clone();
        let fenced = match (e.input.kind.as_str(), &e.delivery) {
            ("handoff", Some(delivery)) => {
                let Some(d) = reader.delivery(delivery)? else {
                    return Ok(Err(format!(
                        "the hand-off `{label}` step `{}` read is gone",
                        producer.step_key
                    )));
                };
                let mut inputs = run::Inputs::empty();
                if run::hand_off_input(reader, &d, &mut inputs)? {
                    return Ok(Err(inputs.refused.unwrap_or_default()));
                }
                hand_off_fences(inputs.trusted.into_iter().chain(inputs.fenced).collect())
            }
            ("step_output" | "branch_output", _) => {
                match e
                    .input
                    .from_step_run
                    .as_ref()
                    .and_then(|id| outputs.get(id).cloned().flatten())
                {
                    Some(output) => Ok(vec![output_fence(&label, output)]),
                    None => Err(format!(
                        "the input `{label}` of step `{}` names no output to show",
                        producer.step_key
                    )),
                }
            }
            _ => match placed.remove(&label) {
                Some(part) => fenced_as(&label, part).map(|f| vec![f]),
                None => Err(format!("the input `{label}` was not read")),
            },
        };
        match fenced {
            Ok(fences) => {
                for (part, n) in fences {
                    shown.parts.push(part);
                    shown.bytes += n;
                }
                shown.kinds.insert(e.kind);
            }
            Err(why) => return Ok(Err(why)),
        }
    }
    Ok(Ok(shown))
}
