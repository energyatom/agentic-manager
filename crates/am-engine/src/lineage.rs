//! Story 3.17 (AD-43, AD-10, AD-17, AD-29, AD-41, AD-42): lineage computed
//! on read from the journal, through the read-only connection; nothing is
//! stored twice.
//!
//! [`lineage_of`] resolves an id (a document version, an Inbox item, a run
//! or a step run) to the step runs it starts from and walks their inputs
//! to their producers, across branches, hand-offs, parent runs, loop-backs,
//! review notes and the seats that wrote the rows a step read. A review
//! step run joins the walk through the verdict that names it, so its calls
//! count. The nodes come back in contribution order: producers first, ties
//! by the run's creation, the step's position and the journal's order. A
//! step run that is gone is a [`Node`] with `removed` set and nothing else
//! known, never hidden.
//!
//! Each node joins its seat, department, Account and model (a fallback is
//! marked), tokens, duration, settled cost, schema repairs, the version it
//! wrote with its review state, and the verdicts of its review gate with
//! the version each reviewer was shown. No output, document, reply or
//! text is read: a verdict's note is the only agent-written text
//! here, and it is `UntrustedData` wherever it is shown (AD-10).

use std::collections::{BTreeMap, BTreeSet};

use am_domain::Taint;
use am_store::{LineageStep, Reader, StoreError, VerdictRow};
use serde_json::{Value, json};

/// Why a lineage could not be computed.
#[derive(Debug, thiserror::Error)]
pub enum LineageError {
    /// No table holds the id.
    #[error(
        "nothing in this project has the id {0}: it is not a document version, an Inbox item, a run or a step run"
    )]
    Unknown(String),
    #[error("the journal could not be read: {0}")]
    Store(#[from] StoreError),
}

/// A lineage: what `target_id` came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lineage {
    /// `document_version`, `inbox_item`, `run` or `step_run`.
    pub target_kind: String,
    pub target_id: String,
    /// In contribution order, producers first.
    pub nodes: Vec<Node>,
}

/// An Account and model that served a step run's calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelUse {
    pub account: String,
    pub model: String,
    /// The try was a fallback of the seat's chain.
    pub fallback: bool,
    /// A call on this Mac (costs nothing).
    pub local: bool,
}

/// The document version a node wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeVersion {
    pub id: String,
    pub document_id: String,
    pub version: i64,
    /// `unreviewed`, `awaiting_review`, `approved`, `returned` or `failed`.
    pub review: String,
    pub taint: bool,
    pub bytes: i64,
}

/// One labelled input of a node, as journaled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub kind: String,
    pub label: String,
    pub taint: bool,
    /// The step run that produced it, when the journal names one: the
    /// producing attempt, the sender of a delivery, a review step run, the
    /// seat that wrote a row.
    pub from: Option<String>,
    pub delivery: Option<String>,
    pub item: Option<String>,
    pub verdict: Option<String>,
    pub row_seq: Option<i64>,
}

/// A verdict of the review gate on a node's hand-off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerdictView {
    pub id: String,
    pub verdict: String,
    pub code: Option<String>,
    /// Agent-written (or typed by a person): `UntrustedData`, shown only
    /// fenced and escaped.
    pub note: Option<String>,
    pub actor: String,
    pub taint: bool,
    pub return_no: i64,
    /// The document version the reviewer was shown.
    pub shown_version: Option<String>,
    /// The review step run of an AI reviewer.
    pub review_step: Option<String>,
    /// The Inbox item of a person reviewer.
    pub item: Option<String>,
    pub delivery: String,
}

/// One step run of the walk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Node {
    pub id: String,
    /// The row is gone (a deleted run): nothing else is known.
    pub removed: bool,
    pub run_id: Option<String>,
    pub workflow: Option<String>,
    pub step_key: String,
    pub attempt: i64,
    pub branch: Option<String>,
    pub seat: Option<String>,
    pub department: Option<String>,
    pub status: String,
    pub taint: bool,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub duration_ms: Option<i64>,
    pub models: Vec<ModelUse>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_micro_usd: i64,
    pub cost_micro_company: i64,
    pub repairs: u32,
    /// The producing attempt this review step run reviews.
    pub review_of: Option<String>,
    pub version: Option<NodeVersion>,
    pub inputs: Vec<Input>,
    pub verdicts: Vec<VerdictView>,
}

/// The lineage of `id`, computed from the journal.
pub fn lineage_of(reader: &Reader, id: &str) -> Result<Lineage, LineageError> {
    let target = reader
        .lineage_target(id)?
        .ok_or_else(|| LineageError::Unknown(id.to_string()))?;
    let mut walk = Walk {
        reader,
        verdicts: BTreeMap::new(),
        nodes: BTreeMap::new(),
        keys: BTreeMap::new(),
    };
    let mut queue: Vec<String> = target.roots.clone();
    while let Some(next) = queue.pop() {
        if walk.nodes.contains_key(&next) {
            continue;
        }
        queue.extend(walk.visit(&next)?);
    }
    Ok(Lineage {
        target_kind: target.kind.to_string(),
        target_id: id.to_string(),
        nodes: walk.ordered(),
    })
}

/// The position of a node in contribution order.
type Key = (String, String, i64, i64, i64);

struct Walk<'a> {
    reader: &'a Reader,
    /// The verdicts of each run read so far.
    verdicts: BTreeMap<String, Vec<VerdictRow>>,
    nodes: BTreeMap<String, Node>,
    keys: BTreeMap<String, Key>,
}

impl Walk<'_> {
    /// Adds the node of step run `id`, and returns the step runs it reads.
    fn visit(&mut self, id: &str) -> Result<Vec<String>, LineageError> {
        let Some(step) = self.reader.lineage_step(id)? else {
            self.keys.insert(id.to_string(), Default::default());
            self.nodes.insert(
                id.to_string(),
                Node {
                    id: id.to_string(),
                    removed: true,
                    ..Node::default()
                },
            );
            return Ok(vec![]);
        };
        let mut node = self.node(&step)?;
        let mut more = Vec::new();
        if !self.verdicts.contains_key(&step.run_id) {
            let all = self.reader.verdicts_of_run(&step.run_id)?;
            self.verdicts.insert(step.run_id.clone(), all);
        }
        for input in self.reader.lineage_inputs(id)? {
            let from = self.producer(&step.run_id, &input)?;
            more.extend(from.clone());
            node.inputs.push(Input {
                kind: input.kind,
                label: input.label,
                taint: input.taint.is_tainted(),
                from,
                delivery: input.from_delivery,
                item: input.from_item,
                verdict: input.from_verdict,
                row_seq: input.from_row,
            });
        }
        for v in self.verdicts[&step.run_id]
            .iter()
            .filter(|v| v.producer_step_run_id == id)
        {
            more.extend(v.review_step_run_id.clone());
            node.verdicts.push(VerdictView {
                id: v.id.clone(),
                verdict: v.verdict.clone(),
                code: v.code.clone(),
                note: v.note.clone(),
                actor: v.actor.describe(),
                taint: v.taint.is_tainted(),
                return_no: v.return_no,
                shown_version: v.version_id.clone(),
                review_step: v.review_step_run_id.clone(),
                item: v.item_id.clone(),
                delivery: v.delivery_id.clone(),
            });
        }
        self.keys.insert(
            id.to_string(),
            (
                step.run_created_at.clone(),
                step.run_id.clone(),
                step.seq,
                step.attempt,
                step.rowid,
            ),
        );
        self.nodes.insert(id.to_string(), node);
        Ok(more)
    }

    /// The step run an input came from, as the journal names it; `run` is
    /// the run of the step run that read it (a review note's verdict is of
    /// that run).
    fn producer(
        &self,
        run: &str,
        input: &am_store::LineageInput,
    ) -> Result<Option<String>, LineageError> {
        if let Some(from) = &input.from_step_run {
            return Ok(Some(from.clone()));
        }
        if let Some(d) = &input.from_delivery {
            return Ok(self.reader.lineage_delivery(d)?.map(|d| d.from_step_run));
        }
        if let Some(seq) = input.from_row {
            return Ok(self.reader.lineage_row_writer(seq)?);
        }
        if let Some(v) = &input.from_verdict {
            return Ok(self
                .verdicts
                .get(run)
                .and_then(|all| all.iter().find(|x| &x.id == v))
                .and_then(|x| x.review_step_run_id.clone()));
        }
        Ok(None)
    }

    /// Everything of the node but its inputs and verdicts.
    fn node(&self, step: &LineageStep) -> Result<Node, LineageError> {
        let calls = self.reader.lineage_calls(&step.id)?;
        let mut models: Vec<ModelUse> = Vec::new();
        for c in calls.iter().filter(|c| c.served) {
            let (Some(account), Some(model)) = (&c.account, &c.model) else {
                continue;
            };
            let used = ModelUse {
                account: account.clone(),
                model: model.clone(),
                fallback: c.try_kind.as_deref() == Some("fallback"),
                local: c.local.unwrap_or(false),
            };
            if !models.contains(&used) {
                models.push(used);
            }
        }
        let duration_ms = match (&step.started_at, &step.finished_at) {
            (Some(a), Some(b)) => {
                match (a.parse::<jiff::Timestamp>(), b.parse::<jiff::Timestamp>()) {
                    (Ok(a), Ok(b)) => Some(b.as_millisecond() - a.as_millisecond()),
                    _ => None,
                }
            }
            _ => None,
        };
        Ok(Node {
            id: step.id.clone(),
            removed: false,
            run_id: Some(step.run_id.clone()),
            workflow: Some(step.workflow.clone()),
            step_key: step.step_key.clone(),
            attempt: step.attempt,
            branch: step.branch.clone(),
            seat: step.seat.clone().filter(|s| !s.is_empty()),
            department: calls
                .iter()
                .find_map(|c| c.team.clone())
                .or_else(|| step.sent_team.clone()),
            status: step.status.clone(),
            taint: step.taint == Taint::Tainted,
            started_at: step.started_at.clone(),
            finished_at: step.finished_at.clone(),
            duration_ms,
            models,
            input_tokens: calls.iter().filter_map(|c| c.input_tokens).sum(),
            output_tokens: calls.iter().filter_map(|c| c.output_tokens).sum(),
            cost_micro_usd: calls.iter().filter_map(|c| c.settled_micro_usd).sum(),
            cost_micro_company: calls.iter().filter_map(|c| c.settled_micro_company).sum(),
            repairs: calls.iter().filter(|c| c.purpose == "repair").count() as u32,
            review_of: step.review_of.clone(),
            version: self.reader.lineage_version(&step.id)?.map(|v| NodeVersion {
                id: v.id,
                document_id: v.document_id,
                version: v.version,
                review: v.review,
                taint: v.taint.is_tainted(),
                bytes: v.bytes,
            }),
            inputs: Vec::new(),
            verdicts: Vec::new(),
        })
    }

    /// The nodes producers first: Kahn's order over the journal's edges
    /// (an input's producer, a review step run's producing attempt), the
    /// ready node with the least key first.
    fn ordered(self) -> Vec<Node> {
        let Walk {
            mut nodes, keys, ..
        } = self;
        let mut waiting: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (id, n) in &nodes {
            let mut needs: BTreeSet<String> = n
                .inputs
                .iter()
                .filter_map(|i| i.from.clone())
                .chain(n.review_of.clone())
                .filter(|f| f != id && nodes.contains_key(f))
                .collect();
            needs.remove(id);
            waiting.insert(id.clone(), needs);
        }
        let mut out = Vec::with_capacity(nodes.len());
        while !waiting.is_empty() {
            let ready = waiting
                .iter()
                .filter(|(_, needs)| needs.is_empty())
                .map(|(id, _)| (keys.get(id).cloned().unwrap_or_default(), id.clone()))
                .min()
                // A cycle cannot be journaled; if one is, the least key goes on.
                .or_else(|| {
                    waiting
                        .keys()
                        .map(|id| (keys.get(id).cloned().unwrap_or_default(), id.clone()))
                        .min()
                });
            let Some((_, id)) = ready else { break };
            waiting.remove(&id);
            for needs in waiting.values_mut() {
                needs.remove(&id);
            }
            if let Some(n) = nodes.remove(&id) {
                out.push(n);
            }
        }
        out
    }
}

/// A string for an export: every hidden character written as `\u{XXXX}` (the
/// gate reader's own escape). The redaction layer (AD-17) is applied by the
/// CLI's redacting writer; `check-deps` lets no file here name a redaction
/// check (the HTTP route's gap is DR-270).
fn clean(text: &str) -> String {
    am_domain::text::escape_hidden(text).0
}

fn opt(text: &Option<String>) -> Value {
    text.as_deref().map_or(Value::Null, |t| json!(clean(t)))
}

impl Lineage {
    /// The export value (camelCase, as the API speaks): ids, labels,
    /// models and costs, every string with hidden characters escaped; a verdict's note is marked
    /// `untrusted`. No output text of any step is in it.
    pub fn to_json(&self) -> Value {
        json!({
            "target": { "kind": self.target_kind, "id": clean(&self.target_id) },
            "nodes": self.nodes.iter().map(Node::to_json).collect::<Vec<_>>(),
        })
    }
}

impl Node {
    fn to_json(&self) -> Value {
        json!({
            "id": clean(&self.id),
            "removed": self.removed,
            "runId": opt(&self.run_id),
            "workflow": opt(&self.workflow),
            "stepKey": clean(&self.step_key),
            "attempt": self.attempt,
            "branch": opt(&self.branch),
            "seat": opt(&self.seat),
            "department": opt(&self.department),
            "status": clean(&self.status),
            "taint": self.taint,
            "startedAt": opt(&self.started_at),
            "finishedAt": opt(&self.finished_at),
            "durationMs": self.duration_ms,
            "models": self.models.iter().map(|m| json!({
                "account": clean(&m.account),
                "model": clean(&m.model),
                "fallback": m.fallback,
                "local": m.local,
            })).collect::<Vec<_>>(),
            "inputTokens": self.input_tokens,
            "outputTokens": self.output_tokens,
            "costMicroUsd": self.cost_micro_usd,
            "costMicroCompany": self.cost_micro_company,
            "repairs": self.repairs,
            "reviewOf": opt(&self.review_of),
            "version": self.version.as_ref().map(|v| json!({
                "id": clean(&v.id),
                "documentId": clean(&v.document_id),
                "version": v.version,
                "review": clean(&v.review),
                "taint": v.taint,
                "bytes": v.bytes,
            })),
            "inputs": self.inputs.iter().map(|i| json!({
                "kind": clean(&i.kind),
                "label": clean(&i.label),
                "taint": i.taint,
                "from": opt(&i.from),
                "delivery": opt(&i.delivery),
                "item": opt(&i.item),
                "verdict": opt(&i.verdict),
                "rowSeq": i.row_seq,
            })).collect::<Vec<_>>(),
            "verdicts": self.verdicts.iter().map(|v| json!({
                "id": clean(&v.id),
                "verdict": clean(&v.verdict),
                "code": opt(&v.code),
                "note": opt(&v.note),
                "untrusted": true,
                "actor": clean(&v.actor),
                "taint": v.taint,
                "returnNo": v.return_no,
                "shownVersion": opt(&v.shown_version),
                "reviewStep": opt(&v.review_step),
                "item": opt(&v.item),
                "delivery": clean(&v.delivery),
            })).collect::<Vec<_>>(),
        })
    }
}
