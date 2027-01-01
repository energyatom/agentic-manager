//! One Proposal shape, part 1 (epic 4 story 10; AD-10, AD-15, AD-24,
//! AD-25, AD-28).
//!
//! A Proposal is made only by the running attempt's own seat, through
//! ToolGate's `propose_change` ([`crate::WriteCommand::RaiseProposal`]): in
//! one transaction its `proposals` row and its Proposal Inbox item. Its
//! class is set here, from the attempt's committed taint (`tainted_origin`
//! or `ordinary`), never from what it cites; each cited source is stored
//! with the taint it has now. An attempt makes one. Nothing ever changes a
//! Proposal (triggers); a person dismisses its item (the generic resolve).
//! Part 1 has no command that marks one applied (round 2, 2026-12-15): part
//! 2's apply binds the History entry to this Proposal's own change, made
//! after it was created, and needs the UI session's token. The audit holds
//! ids, the class and counts, never the model's summary or patches.
//!
//! [`parse_proposal_args`] is the one parse of a `propose_change` call's
//! JSON arguments: every object refuses unknown fields, then
//! [`ProposalArgs::check`] holds the limits.
//!
//! Story 4.33a (part 2a; DR-367, DR-368; owner, 2026-12-15):
//!
//! - The raise finishes its `propose_change` call `succeeded` with the
//!   engine's receipt (untrusted, tainted) in the same transaction as the
//!   Proposal and its item: both or neither (MUST-FIX (a)).
//! - A reader row carries the summary as [`UntrustedText`] and the patches
//!   as [`UntrustedPatches`] (MUST-FIX (b)): model text is never a plain
//!   `String` past the store.
//! - A Proposal item is inserted only here, with its record (DR-368);
//!   [`crate::Reader::proposal_card`] refuses a Proposal item without one,
//!   and every reader refuses a run-less Proposal record.
//! - A person's re-proposal ([`apply_repropose`]), of a class never lower
//!   than its predecessor's (a `tainted_origin` one is refused), resolves
//!   the old item `repropose` in the same transaction.

use am_domain::proposal::{
    ConfigPatch, PatchOp, ProposalArgs, ProposalClass, SourceKind, SourceRef,
};
use am_domain::{Actor, InboxKind, StepStatus, Taint};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Map, Value, json};

use crate::{Entry, StoreError, UntrustedText, flag, new_id, taint_of};
use am_domain::{HistoryKind, NewIntent};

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

/// Story 4.33a (MUST-FIX (b); AD-10): a Proposal's patches as the reader
/// hands them out: model text, so untrusted. [`UntrustedPatches::text`] is
/// their canonical JSON as untrusted text, for display; the typed patches
/// ([`UntrustedPatches::edit_ops`]) are for the store and the applier
/// alone (the xtask dependency check holds the call sites). Its `Debug`
/// shows counts only. It has no `Display`:
///
/// ```compile_fail
/// fn f(p: &am_store::UntrustedPatches) -> String { format!("{p}") }
/// ```
///
/// and is no list of patches:
///
/// ```compile_fail
/// fn f(p: &am_store::UntrustedPatches) -> usize { p.iter().count() }
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct UntrustedPatches {
    patches: Vec<ConfigPatch>,
    text: String,
    label: String,
}

impl UntrustedPatches {
    /// The patches' canonical JSON as untrusted text, labelled
    /// `proposal:<id>:patches`.
    pub fn text(&self) -> UntrustedText {
        UntrustedText {
            text: self.text.clone(),
            taint: Taint::Tainted,
            label: Some(self.label.clone()),
        }
    }

    /// The typed patches, for the store and the applier alone.
    pub fn edit_ops(&self) -> &[ConfigPatch] {
        &self.patches
    }

    /// How many patches.
    pub fn len(&self) -> usize {
        self.patches.len()
    }

    /// True when there are none (never, for a stored Proposal).
    pub fn is_empty(&self) -> bool {
        self.patches.is_empty()
    }

    /// How many distinct files the patches name.
    pub fn file_count(&self) -> usize {
        let mut files: Vec<&str> = self.patches.iter().map(|p| p.file.as_str()).collect();
        files.sort_unstable();
        files.dedup();
        files.len()
    }

    fn op_count(&self) -> usize {
        self.patches.iter().map(|p| p.ops.len()).sum()
    }
}

impl std::fmt::Debug for UntrustedPatches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UntrustedPatches")
            .field("patches", &self.len())
            .field("files", &self.file_count())
            .field("ops", &self.op_count())
            .finish()
    }
}

/// One Proposal as the reader returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalRow {
    pub id: String,
    pub item_id: String,
    pub run_id: String,
    /// The attempt that made it; `None` on a person's re-proposal.
    pub step_run_id: Option<String>,
    /// Its `propose_change` call; `None` on a person's re-proposal.
    pub call_seq: Option<i64>,
    /// The creator (a seat, or a person for a re-proposal), as the JSON of
    /// its `Actor`.
    pub created_by: String,
    pub class: ProposalClass,
    /// The model's patches: untrusted (story 4.33a).
    pub patches: UntrustedPatches,
    /// The model's effect summary: untrusted text labelled
    /// `proposal:<id>:summary`, for display only.
    pub summary: UntrustedText,
    pub privilege_widening: bool,
    pub sources: Vec<ProposalSource>,
    pub snapshot_hash: String,
    pub estimate_micro: Option<i64>,
    pub predecessor_id: Option<String>,
    pub created_at: String,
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
    // Story 12.49: a key typed as a model's name refuses the whole change.
    crate::model_names::refuse_key(&args.patches)?;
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
    let id: String = r.get(0)?;
    // Story 4.33a: the schema allows a run-less Proposal (epic 8's
    // Assistant); this version refuses to read one.
    let run_id: Option<String> = r.get(2)?;
    let run_id = run_id.ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Null,
            format!("Proposal {id} has no run, and this version reads no Proposal without a run")
                .into(),
        )
    })?;
    let text: String = r.get(7)?;
    let patches = UntrustedPatches {
        patches: patches_of(&text)?,
        text,
        label: format!("proposal:{id}:patches"),
    };
    let summary = UntrustedText {
        text: r.get(8)?,
        taint: Taint::Tainted,
        label: Some(format!("proposal:{id}:summary")),
    };
    Ok(ProposalRow {
        item_id: r.get(1)?,
        run_id,
        step_run_id: r.get(3)?,
        call_seq: r.get(4)?,
        created_by: r.get(5)?,
        class: ProposalClass::parse(&class).ok_or_else(|| bad_column("class"))?,
        patches,
        summary,
        privilege_widening: r.get::<_, i64>(9)? != 0,
        sources: sources_of(&r.get::<_, String>(10)?)?,
        snapshot_hash: r.get(11)?,
        estimate_micro: r.get(12)?,
        predecessor_id: r.get(13)?,
        created_at: r.get(14)?,
        id,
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

/// Story 4.33a (DR-368): the Proposal of the Proposal item `item_id`,
/// refused when the item is not a Proposal item or holds no record.
pub(crate) fn card(conn: &Connection, item_id: &str) -> Result<ProposalRow, StoreError> {
    let kind: Option<String> = conn
        .query_row(
            "SELECT kind FROM inbox_items WHERE id = ?1",
            params![item_id],
            |r| r.get(0),
        )
        .optional()?;
    match kind.as_deref() {
        None => Err(StoreError::Invalid(format!(
            "there is no Inbox item {item_id}"
        ))),
        Some("proposal") => {
            // Story 4.33b (PR 201 review L5): a record with no run is
            // refused in words, not as an unreadable row.
            let runless: Option<String> = conn
                .query_row(
                    "SELECT id FROM proposals WHERE item_id = ?1 AND run_id IS NULL",
                    params![item_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = runless {
                return Err(StoreError::Invalid(format!(
                    "{PROPOSAL_NO_RUN}: Proposal {id} of item {item_id} has no run"
                )));
            }
            card_of(conn, item_id)
        }
        Some(_) => Err(StoreError::Invalid(format!(
            "Inbox item {item_id} is not a Proposal item"
        ))),
    }
}

/// Story 4.33b (L5): the words that start a run-less Proposal's refusal.
pub const PROPOSAL_NO_RUN: &str =
    "this Proposal has no run, and this version reads no Proposal without a run";

fn card_of(conn: &Connection, item_id: &str) -> Result<ProposalRow, StoreError> {
    of_item(conn, item_id)?.ok_or_else(|| {
        StoreError::Invalid(format!(
            "Proposal item {item_id} holds no Proposal record, so it is not shown or decided"
        ))
    })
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

/// A new Proposal's id: a UUID no Proposal holds.
fn fresh_id(tx: &Transaction, id: &str) -> Result<(), StoreError> {
    if uuid::Uuid::parse_str(id).is_err() {
        return Err(refused(
            "a Proposal's id is a UUID the engine minted".to_string(),
        ));
    }
    let taken: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM proposals WHERE id = ?1)",
        params![id],
        |r| r.get(0),
    )?;
    if taken {
        return Err(refused(format!("Proposal {id} exists already")));
    }
    Ok(())
}

/// Story 4.33a (DR-368): the one insert of a Proposal item, made only with
/// its record: open, on `run_id` (and the attempt `step_run_id`, none for
/// a person's re-proposal); its `inbox.created` entry (no words).
fn insert_item(
    tx: &Transaction,
    id: &str,
    run_id: &str,
    step_run_id: Option<&str>,
    taint: Taint,
    body: &str,
    now: &str,
) -> Result<Entry, StoreError> {
    tx.execute(
        "INSERT INTO inbox_items (id, kind, status, run_id, step_run_id, payload, taint, title, body, created_at, body_untrusted) VALUES (?1, 'proposal', 'open', ?2, ?3, NULL, ?4, ?5, ?6, ?7, 0)",
        params![id, run_id, step_run_id, flag(taint), PROPOSAL_TITLE, body, now],
    )?;
    Ok((
        "inbox.created".into(),
        id.to_string(),
        Some(json!({
            "kind": InboxKind::Proposal.as_str(),
            "step_run_id": step_run_id,
            "taint": flag(taint),
        })),
    ))
}

/// [`crate::WriteCommand::RaiseProposal`]: the running attempt's own seat
/// only; in one transaction the Proposal, its item and the call finished
/// `succeeded` with `receipt`; its entries.
#[allow(clippy::too_many_arguments)]
pub(crate) fn raise(
    tx: &Transaction,
    actor: &Actor,
    step_run_id: &str,
    tool_call_id: &str,
    call_seq: i64,
    proposal_id: &str,
    args: &ProposalArgs,
    snapshot_hash: &str,
    receipt: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    #[cfg(feature = "test-support")]
    if let Some(d) = crate::testing::proposal_raise_delay() {
        std::thread::sleep(d);
    }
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
    fresh_id(tx, proposal_id)?;
    args.check().map_err(refused)?;
    crate::model_names::refuse_key(&args.patches).map_err(refused)?;
    let receipt = UntrustedText {
        text: receipt.to_string(),
        taint: Taint::Tainted,
        label: Some(format!("tool:{PROPOSE_TOOL}")),
    };
    if receipt.text.trim().is_empty() {
        return Err(refused("a Proposal's receipt has words".to_string()));
    }
    crate::resume::check_result(&receipt)?;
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
    let item_id = new_id();
    let body = format!(
        "Step `{}` proposed a change to {} project file(s) in {} patch(es). It waits for a person: dismiss it, or make the edit yourself.",
        step.step_key,
        files.len(),
        args.patches.len()
    );
    let created = insert_item(
        tx,
        &item_id,
        &step.run_id,
        Some(step_run_id),
        step.taint,
        &body,
        now,
    )?;
    let id = proposal_id.to_string();
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    tx.execute(
        "INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, estimate_micro, predecessor_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10, ?11, ?12, NULL, ?13)",
        params![
            id,
            item_id,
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
    // DR-367 (MUST-FIX (a)): the call is finished in this same transaction,
    // so a Proposal never stands behind an unfinished or failed call.
    let n = tx.execute(
        "UPDATE tool_calls SET status = 'succeeded', finished_at = ?2, result_kind = 'untrusted', result_label = ?3, result_text = ?4, result_taint = 1 WHERE id = ?1 AND status = 'issued'",
        params![tool_call_id, now, receipt.label, receipt.text],
    )?;
    if n != 1 {
        return Err(refused(format!(
            "tool call {tool_call_id} is not an issued call"
        )));
    }
    #[cfg(feature = "test-support")]
    if crate::testing::proposal_fails_after_insert() {
        return Err(StoreError::io(
            "the test failed the Proposal's commit after its insert".to_string(),
            std::io::Error::other("test fail point"),
        ));
    }
    Ok(vec![
        created,
        (
            "tool_call.finished".into(),
            tool_call_id.to_string(),
            Some(json!({
                "status": "succeeded",
                "result_bytes": receipt.text.len(),
                "result_taint": 1,
            })),
        ),
        (
            "proposal.raised".into(),
            id,
            Some(json!({
                "call_seq": call_seq,
                "class": class.as_str(),
                "item": item_id,
                "patches": args.patches.len(),
                "sources": sources.len(),
                "step_run_id": step_run_id,
                "tool_call_id": tool_call_id,
                "widening": 1,
            })),
        ),
    ])
}

// ---------------------------------------------------------------- repropose

/// A person's re-proposal, as [`crate::Writer::repropose`] sends it
/// (crate-private: no other caller can build one, and no `WriteCommand`
/// re-proposes).
pub(crate) struct Repropose {
    pub(crate) item_id: String,
    pub(crate) proposal_id: String,
    /// Story 4.33b (review L4): the new item's id, minted by the writer's
    /// caller so the route answers without a read after the commit.
    pub(crate) new_item_id: String,
    pub(crate) snapshot_hash: String,
}

/// [`crate::Writer::repropose`]'s transaction.
pub(crate) fn apply_repropose(
    conn: &mut Connection,
    actor: &Actor,
    r: &Repropose,
) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = crate::now_ts();
    let entries = repropose(&tx, actor, r, &now)?;
    for (action, target, args) in &entries {
        crate::audit::append(&tx, actor, action, target, "ok", args.as_ref(), &now)?;
    }
    tx.commit()?;
    Ok(())
}

/// Story 4.33a (AD-10, AD-15, AD-28; owner, 2026-12-15, questions 4 and
/// 8): a person re-proposes the open Proposal of item `item_id`: a new
/// Proposal of the same patches, summary and sources (each source's taint
/// the higher of the stored and the current one), its class never lower
/// than the predecessor's, made by the person, on the predecessor's run
/// with no step run or call, pinned to `snapshot_hash`; its item (taint
/// never lower than the predecessor item's); and the predecessor item
/// resolved `repropose`. A `tainted_origin` Proposal is refused.
fn repropose(
    tx: &Transaction,
    actor: &Actor,
    r: &Repropose,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person re-proposes a Proposal (AD-15, AD-28); {} cannot",
            actor.describe()
        )));
    }
    type ItemState = (String, String, Option<String>, Option<String>, i64);
    let item: Option<ItemState> = tx
        .query_row(
            "SELECT kind, status, closed, closed_refused, taint FROM inbox_items WHERE id = ?1",
            params![r.item_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?;
    let Some((kind, status, closed, closed_refused, item_taint)) = item else {
        return Err(refused(format!("there is no Inbox item {}", r.item_id)));
    };
    if kind != InboxKind::Proposal.as_str() {
        return Err(refused(format!(
            "Inbox item {} is not a Proposal item, and only a Proposal is re-proposed",
            r.item_id
        )));
    }
    if closed.is_some() || closed_refused.is_some() {
        return Err(refused(format!("Inbox item {} is closed", r.item_id)));
    }
    if status != "open" {
        return Err(refused(format!(
            "Inbox item {} was decided already, and a Proposal is re-proposed only while it waits",
            r.item_id
        )));
    }
    if apply_pending(tx, &r.item_id)? {
        return Err(refused(format!(
            "the Proposal of Inbox item {} is being applied, so it is not re-proposed",
            r.item_id
        )));
    }
    let pred = card(tx, &r.item_id).map_err(|e| match e {
        StoreError::Invalid(words) => refused(words),
        other => other,
    })?;
    let class =
        ProposalClass::for_reproposal(pred.class, ProposalClass::Ordinary).map_err(refused)?;
    fresh_id(tx, &r.proposal_id)?;
    let args = ProposalArgs {
        patches: pred.patches.edit_ops().to_vec(),
        summary: pred.summary.text.clone(),
        sources: pred
            .sources
            .iter()
            .map(|s| SourceRef {
                kind: s.kind,
                id: s.id.clone(),
            })
            .collect(),
        estimate_micro: pred.estimate_micro,
    };
    args.check().map_err(refused)?;
    crate::model_names::refuse_key(&args.patches).map_err(refused)?;
    let mut sources = Vec::with_capacity(args.sources.len());
    for (s, cited) in pred.sources.iter().zip(&args.sources) {
        let now_taint = match source_taint(tx, cited) {
            Ok(t) => t,
            // Gone since: its taint now is not known, so it is taken as
            // tainted (never lower).
            Err(StoreError::Invalid(_)) => Taint::Tainted,
            Err(e) => return Err(e),
        };
        sources.push(ProposalSource {
            kind: s.kind,
            id: s.id.clone(),
            taint: s.taint.raise(now_taint),
        });
    }
    let by = serde_json::to_string(actor).map_err(|e| StoreError::Invalid(e.to_string()))?;
    let n = tx.execute(
        "UPDATE inbox_items SET status = 'resolved', decision = 'repropose', resolved_by = ?2, resolved_at = ?3 WHERE id = ?1 AND status = 'open'",
        params![r.item_id, by, now],
    )?;
    if n != 1 {
        return Err(refused(format!(
            "Inbox item {} is no longer open",
            r.item_id
        )));
    }
    if uuid::Uuid::parse_str(&r.new_item_id).is_err() {
        return Err(refused("a new item's id is a UUID".to_string()));
    }
    let item_id = r.new_item_id.clone();
    let body = format!(
        "A person re-proposed Proposal {}: a change to {} project file(s) in {} patch(es). It waits for a person: apply it in the app, dismiss it, or make the edit yourself.",
        pred.id,
        pred.patches.file_count(),
        pred.patches.len()
    );
    let created = insert_item(
        tx,
        &item_id,
        &pred.run_id,
        None,
        taint_of(item_taint),
        &body,
        now,
    )?;
    tx.execute(
        "INSERT INTO proposals (id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, estimate_micro, predecessor_id, created_at)
         VALUES (?1, ?2, ?3, NULL, NULL, ?4, ?5, ?6, ?7, 1, ?8, ?9, ?10, ?11, ?12)",
        params![
            r.proposal_id,
            item_id,
            pred.run_id,
            by,
            class.as_str(),
            pred.patches.text,
            pred.summary.text,
            sources_json(&sources),
            r.snapshot_hash,
            pred.estimate_micro,
            pred.id,
            now
        ],
    )?;
    Ok(vec![
        (
            "inbox.resolved".into(),
            r.item_id.clone(),
            Some(json!({
                "decision": "repropose",
                "kind": InboxKind::Proposal.as_str(),
            })),
        ),
        created,
        (
            "proposal.reproposed".into(),
            r.proposal_id.clone(),
            Some(json!({
                "class": class.as_str(),
                "item": item_id,
                "patches": pred.patches.len(),
                "predecessor": pred.id,
                "sources": sources.len(),
                "widening": 1,
            })),
        ),
    ])
}

// ------------------------------------------------------------------- apply

/// Story 4.33b: a Proposal's application, as [`crate::Reader`] reads it:
/// the History entry its own intent made, who applied it and when, and the
/// `undo` entry naming that entry once it was undone (read from History).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalApplication {
    pub proposal_id: String,
    pub item_id: String,
    pub history_id: String,
    pub applied_by: Actor,
    pub applied_at: String,
    pub undone_by: Option<String>,
}

/// Proposal `proposal_id`'s application, if any.
pub(crate) fn application(
    conn: &Connection,
    proposal_id: &str,
) -> Result<Option<ProposalApplication>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT a.proposal_id, a.item_id, a.history_id, a.applied_by, a.applied_at,
                    (SELECT u.id FROM config_history u
                     WHERE u.kind = 'undo' AND u.ref_entry = a.history_id
                     ORDER BY u.seq LIMIT 1)
             FROM proposal_applications a WHERE a.proposal_id = ?1",
            params![proposal_id],
            |r| {
                let by: String = r.get(3)?;
                Ok(ProposalApplication {
                    proposal_id: r.get(0)?,
                    item_id: r.get(1)?,
                    history_id: r.get(2)?,
                    applied_by: serde_json::from_str(&by).map_err(|_| bad_column("applied_by"))?,
                    applied_at: r.get(4)?,
                    undone_by: r.get(5)?,
                })
            },
        )
        .optional()?)
}

/// Whether an apply of the Proposal of item `item_id` is pending: its
/// intent is opened and neither committed nor dropped.
pub(crate) fn apply_pending(conn: &Connection, item_id: &str) -> Result<bool, StoreError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM config_intents c JOIN proposals p ON p.id = c.proposal_id
                        WHERE p.item_id = ?1)",
        params![item_id],
        |r| r.get(0),
    )?)
}

/// Story 4.33b (AD-10, AD-15, AD-16, AD-28): the checks on a config
/// intent bound to Proposal `proposal_id`, in the intent's transaction: a
/// person opens it; it is one `edit` of a file; the Proposal is
/// `ordinary`, single-file and names that file; its item is open and not
/// closed; its run is there and not stopped; and no other intent or
/// application of it exists.
///
/// Round 2: also refused here, before anything is written, a clock behind
/// the Proposal's creation (L2: its commit could never record the
/// application) and a file with a History entry at or after the
/// Proposal's snapshot, its run's start or a re-proposal's creation (M1,
/// AD-16), so an edit landing after the applier's own check is caught in
/// the intent's transaction.
pub(crate) fn check_binding(
    tx: &Transaction,
    actor: &Actor,
    i: &NewIntent,
    proposal_id: &str,
    now: &str,
) -> Result<(), StoreError> {
    if !matches!(actor, Actor::Human { .. }) {
        return Err(refused(format!(
            "only a person applies a Proposal (AD-15, AD-28); {} cannot",
            actor.describe()
        )));
    }
    if i.kind != HistoryKind::Edit || i.ref_entry.is_some() {
        return Err(refused(
            "a Proposal is applied as one edit of the file it names, never as an undo, restore, create or migration".to_string(),
        ));
    }
    let p = match by_id(tx, proposal_id) {
        Ok(Some(p)) => p,
        Ok(None) => return Err(refused(format!("there is no Proposal {proposal_id}"))),
        Err(StoreError::Sqlite(_)) => {
            return Err(refused(format!(
                "Proposal {proposal_id} cannot be read (it has no run, or a column is not one this version reads)"
            )));
        }
        Err(e) => return Err(e),
    };
    if p.class == ProposalClass::TaintedOrigin {
        return Err(refused(format!(
            "Proposal {proposal_id} was made by a step that read untrusted content, so it is never applied (AD-10)"
        )));
    }
    let (status, closed): (String, Option<String>) = tx.query_row(
        "SELECT status, closed FROM inbox_items WHERE id = ?1",
        params![p.item_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if closed.is_some() {
        return Err(refused(format!(
            "Inbox item {} is closed, so its Proposal is never applied",
            p.item_id
        )));
    }
    if status != "open" {
        return Err(refused(format!(
            "Inbox item {} was decided already, and a Proposal is applied only while it waits",
            p.item_id
        )));
    }
    let run: Option<(String, String)> = tx
        .query_row(
            "SELECT status, created_at FROM runs WHERE id = ?1",
            params![p.run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let run_started = match run {
        None => {
            return Err(refused(format!(
                "Proposal {proposal_id} has no run, so it is not applied"
            )));
        }
        Some((status, _)) if status == "cancelled" => {
            return Err(refused(format!(
                "the run of Proposal {proposal_id} was stopped, so it is never applied"
            )));
        }
        Some((_, created_at)) => created_at,
    };
    if now < p.created_at.as_str() {
        return Err(refused(format!(
            "this Mac's clock reads earlier than Proposal {proposal_id} was made, so its apply could not be recorded; nothing was written. Check the clock, then apply it again"
        )));
    }
    let since = if p.predecessor_id.is_some() {
        p.created_at.clone()
    } else {
        run_started
    };
    let changed: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM config_history WHERE file = ?1 AND at >= ?2)",
        params![i.file, since],
        |r| r.get(0),
    )?;
    if changed {
        return Err(refused(format!(
            "the file Proposal {proposal_id} changes was changed since it was made, so it is not applied on a config it was not made from (AD-16); re-propose it"
        )));
    }
    if p.patches.file_count() != 1 {
        return Err(refused(format!(
            "Proposal {proposal_id} changes {} files, and only a single-file Proposal is applied",
            p.patches.file_count()
        )));
    }
    if !p.patches.edit_ops().iter().any(|c| c.file == i.file) {
        return Err(refused(format!(
            "Proposal {proposal_id} does not name {}, so it is not applied there",
            i.file
        )));
    }
    let pending: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM config_intents WHERE proposal_id = ?1)",
        params![proposal_id],
        |r| r.get(0),
    )?;
    if pending {
        return Err(refused(format!(
            "an apply of Proposal {proposal_id} is pending already"
        )));
    }
    let applied: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM proposal_applications WHERE proposal_id = ?1)",
        params![proposal_id],
        |r| r.get(0),
    )?;
    if applied {
        return Err(refused(format!(
            "Proposal {proposal_id} was applied already"
        )));
    }
    Ok(())
}

/// Story 4.33b: the commit of an intent bound to Proposal `proposal_id`
/// records its application naming `history_id` (the entry this same
/// transaction made, by the intent's person `actor_json`) and resolves its
/// item `apply` while it is still open; audited `inbox.resolved` (when it
/// resolved) and `proposal.applied` (ids only, no text).
pub(crate) fn record_application(
    tx: &Transaction,
    proposal_id: &str,
    history_id: &str,
    actor_json: &str,
    now: &str,
) -> Result<Vec<Entry>, StoreError> {
    let item_id: String = tx.query_row(
        "SELECT item_id FROM proposals WHERE id = ?1",
        params![proposal_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO proposal_applications (proposal_id, item_id, history_id, applied_by, applied_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![proposal_id, item_id, history_id, actor_json, now],
    )?;
    let resolved = tx.execute(
        "UPDATE inbox_items SET status = 'resolved', decision = 'apply', resolved_by = ?2, resolved_at = ?3
         WHERE id = ?1 AND status = 'open' AND closed IS NULL",
        params![item_id, actor_json, now],
    )? == 1;
    let mut entries = Vec::new();
    if resolved {
        entries.push((
            "inbox.resolved".into(),
            item_id.clone(),
            Some(json!({
                "decision": "apply",
                "kind": InboxKind::Proposal.as_str(),
            })),
        ));
    }
    entries.push((
        "proposal.applied".into(),
        proposal_id.to_string(),
        Some(json!({
            "entry_id": history_id,
            "item": item_id,
            "resolved": resolved,
            "widening": 1,
        })),
    ));
    Ok(entries)
}
