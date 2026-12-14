//! One Proposal shape, part 1 (epic 4 story 10; AD-10, AD-15, AD-24,
//! AD-25, AD-28).
//!
//! A Proposal is made only by the running attempt's own seat, through
//! ToolGate's `propose_change` ([`crate::WriteCommand::RaiseProposal`]): in
//! one transaction its `proposals` row and its Proposal Inbox item. Its
//! class is set here, from the attempt's committed taint (`tainted_origin`
//! or `ordinary`), never from what it cites; each cited source is stored
//! with the taint it has now. An attempt makes one. Nothing ever changes a
//! Proposal (triggers); a person dismisses its item (the generic resolve)
//! or marks it applied ([`crate::Writer::mark_proposal_applied`], typed
//! `HumanActor`), which refuses a tainted-origin Proposal. The audit holds
//! ids, the class and counts, never the model's summary or patches.
//!
//! [`parse_proposal_args`] is the one parse of a `propose_change` call's
//! JSON arguments: every object refuses unknown fields, then
//! [`ProposalArgs::check`] holds the limits.

use am_domain::proposal::{
    ConfigPatch, PatchOp, ProposalArgs, ProposalClass, SourceKind, SourceRef,
};
use am_domain::{Actor, Decision, InboxKind, StepStatus, Taint};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Map, Value, json};

use crate::{Entry, NewInboxItem, StoreError, flag, new_id, taint_of};

/// The tool whose call raises a Proposal.
pub const PROPOSE_TOOL: &str = "propose_change";

/// A Proposal item's title.
pub const PROPOSAL_TITLE: &str = "A proposed change waits for you";

/// One cited source as the Proposal stored it: its kind, its id and the
/// taint it had when the Proposal was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalSource {
    pub kind: SourceKind,
    pub id: String,
    pub taint: Taint,
}

/// One Proposal as the reader returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalRow {
    pub id: String,
    pub item_id: String,
    pub run_id: String,
    pub step_run_id: String,
    pub call_seq: i64,
    /// The creating seat, as the JSON of its `Actor`.
    pub created_by: String,
    pub class: ProposalClass,
    pub patches: Vec<ConfigPatch>,
    /// The model's effect summary: untrusted text, for display only.
    pub summary: String,
    pub privilege_widening: bool,
    pub sources: Vec<ProposalSource>,
    pub snapshot_hash: String,
    pub estimate_micro: Option<i64>,
    pub predecessor_id: Option<String>,
    pub created_at: String,
}

/// A person's mark of a Proposal applied, which only
/// [`crate::Writer::mark_proposal_applied`] sends.
pub(crate) struct MarkApplied {
    pub(crate) item_id: String,
    pub(crate) history_ids: Vec<String>,
}

fn refused(why: String) -> StoreError {
    StoreError::Invalid(format!("refused: {why}; nothing was written"))
}

// ---------------------------------------------------------------- parsing

/// The object `v` with only `allowed` keys (and every one of `required`).
fn object<'a>(
    v: &'a Value,
    what: &str,
    allowed: &[&str],
    required: &[&str],
) -> Result<&'a Map<String, Value>, String> {
    let Some(map) = v.as_object() else {
        return Err(format!("{what} is not a JSON object"));
    };
    if let Some(unknown) = map.keys().find(|k| !allowed.contains(&k.as_str())) {
        // The model's key is not quoted back (its words stay out).
        let _ = unknown;
        return Err(format!(
            "{what} holds a field that is not one of {}",
            allowed.join(", ")
        ));
    }
    if let Some(missing) = required.iter().find(|k| !map.contains_key(**k)) {
        return Err(format!("{what} has no `{missing}`"));
    }
    Ok(map)
}

fn string(v: &Value, what: &str) -> Result<String, String> {
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{what} is not text"))
}

fn array<'a>(v: &'a Value, what: &str) -> Result<&'a Vec<Value>, String> {
    v.as_array().ok_or_else(|| format!("{what} is not a list"))
}

fn path_of(v: &Value, what: &str) -> Result<Vec<String>, String> {
    array(v, what)?
        .iter()
        .map(|s| string(s, &format!("a segment of {what}")))
        .collect()
}

fn op_of(v: &Value, what: &str) -> Result<PatchOp, String> {
    let kind = v
        .as_object()
        .and_then(|m| m.get("op"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what} has no `op` of set or remove"))?;
    match kind {
        "set" => {
            let m = object(v, what, &["op", "path", "value"], &["op", "path", "value"])?;
            Ok(PatchOp::Set {
                path: path_of(&m["path"], &format!("the path of {what}"))?,
                value_json: serde_json::to_string(&m["value"]).map_err(|e| e.to_string())?,
            })
        }
        "remove" => {
            let m = object(v, what, &["op", "path"], &["op", "path"])?;
            Ok(PatchOp::Remove {
                path: path_of(&m["path"], &format!("the path of {what}"))?,
            })
        }
        _ => Err(format!("{what} has an `op` that is not set or remove")),
    }
}

/// Story 4.10: the one parse of a `propose_change` call's arguments: the
/// JSON object `{patches, summary, sources?, estimate_micro?}`, every
/// object at every level refusing a field it does not name, then the
/// limits of [`ProposalArgs::check`]. Refusals are words naming no model
/// text.
pub fn parse_proposal_args(arguments_json: &str) -> Result<ProposalArgs, String> {
    let v: Value = serde_json::from_str(arguments_json)
        .map_err(|_| "the arguments are not JSON".to_string())?;
    let top = object(
        &v,
        "the arguments",
        &["patches", "summary", "sources", "estimate_micro"],
        &["patches", "summary"],
    )?;
    let mut patches = Vec::new();
    for (i, p) in array(&top["patches"], "`patches`")?.iter().enumerate() {
        let what = format!("patch {}", i + 1);
        let m = object(p, &what, &["file", "ops"], &["file", "ops"])?;
        let file = string(&m["file"], &format!("the file of {what}"))?;
        let ops = array(&m["ops"], &format!("the ops of {what}"))?
            .iter()
            .enumerate()
            .map(|(j, o)| op_of(o, &format!("op {} of {what}", j + 1)))
            .collect::<Result<Vec<_>, _>>()?;
        patches.push(ConfigPatch { file, ops });
    }
    let summary = string(&top["summary"], "`summary`")?;
    let mut sources = Vec::new();
    if let Some(list) = top.get("sources") {
        for (i, s) in array(list, "`sources`")?.iter().enumerate() {
            let what = format!("source {}", i + 1);
            let m = object(s, &what, &["kind", "id"], &["kind", "id"])?;
            let kind = m["kind"]
                .as_str()
                .and_then(SourceKind::parse)
                .ok_or_else(|| format!("{what} has a kind that is not row, run or document"))?;
            sources.push(SourceRef {
                kind,
                id: string(&m["id"], &format!("the id of {what}"))?,
            });
        }
    }
    let estimate_micro = match top.get("estimate_micro") {
        None => None,
        Some(e) => Some(
            e.as_i64()
                .ok_or_else(|| "`estimate_micro` is not a whole number".to_string())?,
        ),
    };
    let args = ProposalArgs {
        patches,
        summary,
        sources,
        estimate_micro,
    };
    args.check()?;
    Ok(args)
}

// ---------------------------------------------------------------- storage

fn patches_json(patches: &[ConfigPatch]) -> Result<String, StoreError> {
    let mut out = Vec::new();
    for p in patches {
        let mut ops = Vec::new();
        for op in &p.ops {
            ops.push(match op {
                PatchOp::Set { path, value_json } => {
                    let value: Value = serde_json::from_str(value_json)
                        .map_err(|e| StoreError::Invalid(format!("a set's value: {e}")))?;
                    json!({"op": "set", "path": path, "value": value})
                }
                PatchOp::Remove { path } => json!({"op": "remove", "path": path}),
            });
        }
        out.push(json!({"file": p.file, "ops": ops}));
    }
    Ok(Value::Array(out).to_string())
}

fn bad_column(what: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        format!("a Proposal's {what} cannot be read").into(),
    )
}

fn patches_of(text: &str) -> rusqlite::Result<Vec<ConfigPatch>> {
    let v: Value = serde_json::from_str(text).map_err(|_| bad_column("patches"))?;
    let strings = |v: &Value| -> rusqlite::Result<Vec<String>> {
        v.as_array()
            .ok_or_else(|| bad_column("path"))?
            .iter()
            .map(|s| {
                s.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| bad_column("path"))
            })
            .collect()
    };
    let mut out = Vec::new();
    for p in v.as_array().ok_or_else(|| bad_column("patches"))? {
        let file = p["file"].as_str().ok_or_else(|| bad_column("file"))?;
        let mut ops = Vec::new();
        for o in p["ops"].as_array().ok_or_else(|| bad_column("ops"))? {
            let path = strings(&o["path"])?;
            ops.push(match o["op"].as_str() {
                Some("set") => PatchOp::Set {
                    path,
                    value_json: o["value"].to_string(),
                },
                Some("remove") => PatchOp::Remove { path },
                _ => return Err(bad_column("op")),
            });
        }
        out.push(ConfigPatch {
            file: file.to_string(),
            ops,
        });
    }
    Ok(out)
}

fn sources_json(sources: &[ProposalSource]) -> String {
    Value::Array(
        sources
            .iter()
            .map(|s| json!({"kind": s.kind.as_str(), "id": s.id, "taint": flag(s.taint)}))
            .collect(),
    )
    .to_string()
}

fn sources_of(text: &str) -> rusqlite::Result<Vec<ProposalSource>> {
    let v: Value = serde_json::from_str(text).map_err(|_| bad_column("sources"))?;
    v.as_array()
        .ok_or_else(|| bad_column("sources"))?
        .iter()
        .map(|s| {
            Ok(ProposalSource {
                kind: s["kind"]
                    .as_str()
                    .and_then(SourceKind::parse)
                    .ok_or_else(|| bad_column("source kind"))?,
                id: s["id"]
                    .as_str()
                    .ok_or_else(|| bad_column("source id"))?
                    .to_string(),
                taint: taint_of(
                    s["taint"]
                        .as_i64()
                        .ok_or_else(|| bad_column("source taint"))?,
                ),
            })
        })
        .collect()
}

const COLUMNS: &str = "p.id, p.item_id, p.run_id, p.step_run_id, p.call_seq, p.created_by, p.class, p.patches_json, p.summary, p.privilege_widening, p.sources_json, p.snapshot_hash, p.estimate_micro, p.predecessor_id, p.created_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProposalRow> {
    let class: String = r.get(6)?;
    Ok(ProposalRow {
        id: r.get(0)?,
        item_id: r.get(1)?,
        run_id: r.get(2)?,
        step_run_id: r.get(3)?,
        call_seq: r.get(4)?,
        created_by: r.get(5)?,
        class: ProposalClass::parse(&class).ok_or_else(|| bad_column("class"))?,
        patches: patches_of(&r.get::<_, String>(7)?)?,
        summary: r.get(8)?,
        privilege_widening: r.get::<_, i64>(9)? != 0,
        sources: sources_of(&r.get::<_, String>(10)?)?,
        snapshot_hash: r.get(11)?,
        estimate_micro: r.get(12)?,
        predecessor_id: r.get(13)?,
        created_at: r.get(14)?,
    })
}

fn rows_where(
    conn: &Connection,
    join: &str,
    filter: &str,
    arg: Option<&str>,
) -> Result<Vec<ProposalRow>, StoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM proposals p {join} WHERE {filter} ORDER BY p.created_at, p.rowid"
    ))?;
    let rows = match arg {
        Some(a) => st.query_map(params![a], row)?.collect::<Result<_, _>>()?,
        None => st.query_map([], row)?.collect::<Result<_, _>>()?,
    };
    Ok(rows)
}

/// Every Proposal of the run `run_id`, oldest first.
pub(crate) fn of_run(conn: &Connection, run_id: &str) -> Result<Vec<ProposalRow>, StoreError> {
    rows_where(conn, "", "p.run_id = ?1", Some(run_id))
}

/// The Proposal `id`, if any.
pub(crate) fn by_id(conn: &Connection, id: &str) -> Result<Option<ProposalRow>, StoreError> {
    Ok(rows_where(conn, "", "p.id = ?1", Some(id))?.pop())
}

/// The Proposal of the Inbox item `item_id`, if any.
pub(crate) fn of_item(conn: &Connection, item_id: &str) -> Result<Option<ProposalRow>, StoreError> {
    Ok(rows_where(conn, "", "p.item_id = ?1", Some(item_id))?.pop())
}

/// Every Proposal a person may still apply: its item open (and not
/// closed) and its class `ordinary`.
pub(crate) fn approvable(conn: &Connection) -> Result<Vec<ProposalRow>, StoreError> {
    rows_where(
        conn,
        "JOIN inbox_items i ON i.id = p.item_id",
        "i.status = 'open' AND i.closed IS NULL AND p.class = 'ordinary'",
        None,
    )
}

// ---------------------------------------------------------------- raise

/// AD-24: only the running attempt's own seat raises its Proposal.
fn the_attempts_seat(
    tx: &Transaction,
    actor: &Actor,
    step: &crate::StepState,
) -> Result<(), StoreError> {
    let Actor::Seat {
        seat: by,
        run,
        step: key,
    } = actor
    else {
        return Err(refused(format!(
            "only the seat running step run {} raises its Proposal, and {} is not a seat",
            step.id,
            actor.describe()
        )));
    };
    let seat: Option<String> = tx
        .query_row(
            "SELECT seat FROM step_runs WHERE id = ?1",
            params![step.id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    if run.to_string() != step.run_id || *key != step.step_key || seat.as_deref() != Some(by) {
        return Err(refused(format!(
            "{} is not the seat running step run {} ({} attempt {} of run {}), which alone raises its Proposal",
            actor.describe(),
            step.id,
            step.step_key,
            step.attempt,
            step.run_id
        )));
    }
    Ok(())
}

/// The call at (`step_run_id`, `call_seq`) is an issued `propose_change`
/// call with `tool_call_id`.
fn issued_call(
    tx: &Transaction,
    step_run_id: &str,
    call_seq: i64,
    tool_call_id: &str,
) -> Result<(), StoreError> {
    let call: Option<(String, String, String)> = tx
        .query_row(
            "SELECT id, tool, status FROM tool_calls WHERE step_run_id = ?1 AND call_seq = ?2",
            params![step_run_id, call_seq],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let at = format!("call {call_seq} of step run {step_run_id}");
    match call {
        None => Err(refused(format!("{at} journaled no tool call"))),
        Some((id, _, _)) if id != tool_call_id => Err(refused(format!(
            "the tool call at {at} is {id}, not {tool_call_id}"
        ))),
        Some((_, tool, _)) if tool != PROPOSE_TOOL => Err(refused(format!(
            "the tool call at {at} is not a {PROPOSE_TOOL} call"
        ))),
        Some((_, _, status)) if status != "issued" => Err(refused(format!(
            "the tool call at {at} is {status}, and a Proposal is raised only for an issued call"
        ))),
        Some(_) => Ok(()),
    }
}

/// The taint `source` has now; refused when the store holds no such thing.
fn source_taint(tx: &Transaction, source: &SourceRef) -> Result<Taint, StoreError> {
    let found: Option<i64> = match source.kind {
        SourceKind::Row => tx.query_row(
            "SELECT MAX(taint) FROM table_rows WHERE row_id = ?1",
            params![source.id],
            |r| r.get(0),
        )?,
        SourceKind::Run => {
            let known: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM runs WHERE id = ?1)",
                params![source.id],
                |r| r.get(0),
            )?;
            if known {
                Some(tx.query_row(
                    "SELECT COALESCE(MAX(taint), 0) FROM step_runs WHERE run_id = ?1",
                    params![source.id],
                    |r| r.get(0),
                )?)
            } else {
                None
            }
        }
        SourceKind::Document => tx
            .query_row(
                "SELECT taint FROM document_versions WHERE document_id = ?1 ORDER BY version DESC LIMIT 1",
                params![source.id],
                |r| r.get(0),
            )
            .optional()?,
    };
    found.map(taint_of).ok_or_else(|| {
        refused(format!(
            "a cited {} is not one this project holds, so the Proposal cites only what exists",
            source.kind.as_str()
        ))
    })
}

/// [`crate::WriteCommand::RaiseProposal`]: the running attempt's own seat
/// only; its entries.
#[allow(clippy::too_many_arguments)]
pub(crate) fn raise(
    tx: &Transaction,
    actor: &Actor,
    step_run_id: &str,
    tool_call_id: &str,
    call_seq: i64,
    args: &ProposalArgs,
    snapshot_hash: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::Seat { .. }) {
        return Err(refused(format!(
            "only the seat running a step raises a Proposal (AD-24, AD-28); {} cannot",
            actor.describe()
        )));
    }
    let step = crate::step_of(tx, step_run_id)?;
    the_attempts_seat(tx, actor, &step)?;
    crate::require(&step, &[StepStatus::Running], "raises a Proposal")?;
    let earlier: Option<String> = tx
        .query_row(
            "SELECT id FROM proposals WHERE step_run_id = ?1
             UNION SELECT id FROM inbox_items WHERE step_run_id = ?1 AND kind = 'proposal'",
            params![step_run_id],
            |r| r.get(0),
        )
        .optional()?;
    if earlier.is_some() {
        return Err(refused(format!(
            "step `{}` attempt {} proposed a change already, and an attempt makes one Proposal",
            step.step_key, step.attempt
        )));
    }
    issued_call(tx, step_run_id, call_seq, tool_call_id)?;
    args.check().map_err(refused)?;
    let mut sources = Vec::with_capacity(args.sources.len());
    for s in &args.sources {
        sources.push(ProposalSource {
            kind: s.kind,
            id: s.id.clone(),
            taint: source_taint(tx, s)?,
        });
    }
    // The class is the attempt's committed taint, and nothing else.
    let class = ProposalClass::of_attempt(step.taint);
    let mut files: Vec<&str> = args.patches.iter().map(|p| p.file.as_str()).collect();
    files.sort_unstable();
    files.dedup();
    let item = NewInboxItem {
        id: new_id(),
        kind: InboxKind::Proposal,
        payload: None,
        taint: step.taint,
        title: PROPOSAL_TITLE.to_string(),
        body: format!(
            "Step `{}` proposed a change to {} project file(s) in {} patch(es). It waits for a person: dismiss it, or make the edit yourself.",
            step.step_key,
            files.len(),
            args.patches.len()
        ),
        max_returns: None,
    };
    let created = crate::create_item_with(tx, &step, &item, None, now)?;
    let id = new_id();
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    tx.execute(
        "INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, estimate_micro, predecessor_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10, ?11, ?12, NULL, ?13)",
        params![
            id,
            item.id,
            step.run_id,
            step_run_id,
            call_seq,
            by,
            class.as_str(),
            patches_json(&args.patches)?,
            args.summary,
            sources_json(&sources),
            snapshot_hash,
            args.estimate_micro,
            now
        ],
    )?;
    Ok(vec![
        created,
        (
            "proposal.raised".into(),
            id,
            Some(json!({
                "call_seq": call_seq,
                "class": class.as_str(),
                "item": item.id,
                "patches": args.patches.len(),
                "sources": sources.len(),
                "step_run_id": step_run_id,
                "tool_call_id": tool_call_id,
                "widening": 1,
            })),
        ),
    ])
}

// ---------------------------------------------------------------- apply

/// A person marks the open, ordinary Proposal of item `item_id` applied
/// with the History ids of its config change; its entries.
fn mark_applied(
    tx: &Transaction,
    actor: &Actor,
    m: &MarkApplied,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person applies a Proposal (AD-15, AD-28); {} cannot",
            actor.describe()
        )));
    }
    let Some(item) = crate::item_of(tx, &m.item_id)? else {
        return Err(refused(format!("there is no Inbox item {}", m.item_id)));
    };
    if item.kind != InboxKind::Proposal {
        return Err(refused(format!(
            "Inbox item {} is a {}, not a Proposal",
            item.id,
            item.kind.title()
        )));
    }
    if let Some(words) = crate::closed_words(&item) {
        return Err(refused(words));
    }
    if item.status != "open" {
        return Err(refused(format!(
            "Inbox item {} was decided already (`{}`); a Proposal is decided once",
            item.id,
            item.decision.map(Decision::as_str).unwrap_or("?")
        )));
    }
    let Some(proposal) = of_item(tx, &item.id)? else {
        return Err(refused(format!("Inbox item {} holds no Proposal", item.id)));
    };
    if proposal.class == ProposalClass::TaintedOrigin {
        return Err(refused(format!(
            "Proposal {} was made by a step that read untrusted content, so it can never be applied; dismiss it, or use \"Start my own edit from this\" to make the change yourself",
            proposal.id
        )));
    }
    // The config change that applied it is in History: at least one
    // entry, each one this store recorded.
    if m.history_ids.is_empty() {
        return Err(refused(format!(
            "Proposal {} is marked applied only with the History entries of the config change that applied it, and none was given",
            proposal.id
        )));
    }
    for h in &m.history_ids {
        let known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM config_history WHERE id = ?1)",
            params![h],
            |r| r.get(0),
        )?;
        if !known {
            return Err(refused(format!(
                "Proposal {} is marked applied only with History entries this project recorded, and one of those given is not",
                proposal.id
            )));
        }
    }
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    let n = tx.execute(
        "UPDATE inbox_items SET status = 'resolved', decision = ?2, resolved_by = ?3, resolved_at = ?4 WHERE id = ?1 AND status = 'open'",
        params![item.id, Decision::Apply.as_str(), by, now],
    )?;
    if n != 1 {
        return Err(refused(format!("Inbox item {} is no longer open", item.id)));
    }
    Ok(vec![
        (
            "proposal.applied".into(),
            proposal.id.clone(),
            Some(json!({
                "history": m.history_ids,
                "item": item.id,
            })),
        ),
        (
            "inbox.resolved".into(),
            item.id.clone(),
            Some(json!({
                "decision": Decision::Apply.as_str(),
                "kind": item.kind.as_str(),
                "note_sha256": Value::Null,
                "step_run_id": item.step_run_id,
                "taint": flag(item.taint),
            })),
        ),
    ])
}

/// The writer's apply of a person's mark, in its own transaction with its
/// audit entries.
pub(crate) fn apply_mark_applied(
    conn: &mut Connection,
    actor: &Actor,
    m: &MarkApplied,
) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = crate::now_ts();
    let entries = mark_applied(&tx, actor, m, &now)?;
    for (action, target, args) in &entries {
        crate::audit::append(&tx, actor, action, target, "ok", args.as_ref(), &now)?;
    }
    tx.commit()?;
    Ok(())
}
