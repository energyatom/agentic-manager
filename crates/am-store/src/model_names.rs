//! Story 12.49 (DR-635, DR-653): no model's name that is shaped as a key is
//! written. The config writer refuses one first; this is the second line of
//! defence. A command that takes such a name is run with the marker in its
//! place ([`marked`]), in its rows, its words and its audit entry alike; a
//! Proposal with one in a patch is refused whole ([`refuse_key`]), and the
//! journaled call that carried it holds the marker. Names stored before this
//! story stay as they are and are only counted ([`Reader::key_shaped_models`]).

use std::collections::BTreeSet;

use am_domain::model_keys::{names_a_model, without_names};
use am_domain::proposal::{ConfigPatch, PatchOp};
use am_domain::redaction::{MARKER, key_shaped_model};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::proposal::PROPOSE_TOOL;
use crate::{Reader, StoreError, TurnReply, WriteCommand};

/// `cmd` with the marker in place of a key-shaped model's name; `None` when
/// it holds none.
pub(crate) fn marked(cmd: &WriteCommand) -> Option<WriteCommand> {
    let names = names_of(cmd);
    if names.is_empty() {
        return None;
    }
    let hide = |text: &mut String| *text = without_names(text, &names);
    let hide_some = |text: &mut Option<String>| {
        if let Some(text) = text {
            *text = without_names(text, &names);
        }
    };
    let mut cmd = cmd.clone();
    match &mut cmd {
        WriteCommand::ReserveCall { model, window, .. } => {
            hide(model);
            if let Some(window) = window {
                hide_some(&mut window.warning);
            }
        }
        WriteCommand::ReserveProbeCall { model, .. } => hide(model),
        WriteCommand::RecordProbe {
            model, why, files, ..
        } => {
            hide(model);
            hide_some(why);
            for file in files {
                hide_some(&mut file.why);
            }
        }
        WriteCommand::PauseForOverflow { overflow, item, .. } => {
            hide(&mut overflow.model);
            hide_some(&mut overflow.warning);
            hide(&mut item.title);
            hide(&mut item.body);
        }
        WriteCommand::Audit { target, args, .. } => {
            hide(target);
            args.values_mut().for_each(hide);
        }
        WriteCommand::SettleCall {
            reply: Some(reply), ..
        } => {
            hide(&mut reply.text);
            reply.tool_calls_json = marked_calls(&reply.tool_calls_json, &names);
        }
        _ => {}
    }
    Some(cmd)
}

/// The key-shaped models' names `cmd` carries.
fn names_of(cmd: &WriteCommand) -> BTreeSet<String> {
    let named: Vec<&str> = match cmd {
        WriteCommand::ReserveCall { model, .. }
        | WriteCommand::ReserveProbeCall { model, .. }
        | WriteCommand::RecordProbe { model, .. } => vec![model],
        WriteCommand::PauseForOverflow { overflow, .. } => vec![&overflow.model],
        WriteCommand::Audit { args, .. } => args
            .iter()
            .filter(|(key, _)| *key == "model" || key.ends_with("_model"))
            .map(|(_, name)| name.as_str())
            .collect(),
        WriteCommand::SettleCall {
            reply: Some(reply), ..
        } => return proposed(reply),
        _ => Vec::new(),
    };
    named
        .into_iter()
        .filter(|name| key_shaped_model(name))
        .map(str::to_string)
        .collect()
}

// -------------------------------------------------------------- a Proposal

/// The model's names a change of `value` at `path` of a config file sets: a
/// step of the path under a model counts as one too.
fn in_change(path: &[String], value: &Value, found: &mut BTreeSet<String>) {
    for (i, step) in path.iter().enumerate() {
        if names_a_model(&path[..=i]) {
            found.insert(step.clone());
        }
    }
    in_value(&mut path.to_vec(), value, found);
}

fn in_value(path: &mut Vec<String>, value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                path.push(key.clone());
                if names_a_model(path) {
                    found.insert(key.clone());
                }
                in_value(path, value, found);
                path.pop();
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                path.push(i.to_string());
                in_value(path, item, found);
                path.pop();
            }
        }
        Value::String(name) if names_a_model(path) => {
            found.insert(name.clone());
        }
        Value::Number(name) if names_a_model(path) => {
            found.insert(name.to_string());
        }
        _ => {}
    }
}

/// Refuses `patches` whole, in words that do not show it, when one sets a
/// model's name that is shaped as a key, or has one in its path. The marker is
/// refused too: it is what the journal kept of such a call, which a restart
/// may play again.
pub(crate) fn refuse_key(patches: &[ConfigPatch]) -> Result<(), String> {
    for (i, patch) in patches.iter().enumerate() {
        for op in &patch.ops {
            let value: Value = match op {
                PatchOp::Set { value_json, .. } => serde_json::from_str(value_json)
                    .map_err(|_| format!("patch {} has a value that is not JSON", i + 1))?,
                PatchOp::Remove { .. } => Value::Null,
            };
            let mut found = BTreeSet::new();
            in_change(op.path(), &value, &mut found);
            if found
                .iter()
                .any(|name| key_shaped_model(name) || name.contains(MARKER))
            {
                return Err(format!(
                    "patch {} has a model's name that looks like a key, so the whole change is refused; keys live in the Keychain, and a person adds one on the Account card in Models & Costs",
                    i + 1
                ));
            }
        }
    }
    Ok(())
}

/// The key-shaped models' names in the `propose_change` calls of `reply`.
fn proposed(reply: &TurnReply) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let calls: Value = serde_json::from_str(&reply.tool_calls_json).unwrap_or_default();
    for args in calls
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(proposal_args)
    {
        let value: Value = serde_json::from_str(args).unwrap_or_default();
        for patch in value["patches"].as_array().into_iter().flatten() {
            for op in patch["ops"].as_array().into_iter().flatten() {
                let path: Vec<String> = op["path"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|key| key.as_str().unwrap_or_default().to_string())
                    .collect();
                in_change(&path, &op["value"], &mut found);
            }
        }
        // A call that is refused may be in any shape, with the key anywhere
        // in it, and it changes nothing: each word of it is looked at.
        if crate::proposal::parse_proposal_args(args).is_err() {
            words_of(args, &value, &mut found);
        }
    }
    found.retain(|name| key_shaped_model(name));
    found
}

/// The words of `args`, from its strings when it is JSON (`value`).
fn words_of(args: &str, value: &Value, found: &mut BTreeSet<String>) {
    let mut split = |text: &str| {
        let words = text.split(|c: char| c.is_whitespace() || "\"'`\\,;=(){}[]<>".contains(c));
        found.extend(words.map(str::to_string));
    };
    let mut waiting = vec![value];
    if value.is_null() {
        split(args);
    }
    while let Some(value) = waiting.pop() {
        match value {
            Value::String(text) => split(text),
            Value::Number(n) => split(&n.to_string()),
            Value::Array(items) => waiting.extend(items),
            Value::Object(map) => {
                for (key, value) in map {
                    split(key);
                    waiting.push(value);
                }
            }
            _ => {}
        }
    }
}

/// The arguments of `call`, as text, when it is a `propose_change` call.
fn proposal_args(call: &Value) -> Option<&str> {
    (call["name"] == PROPOSE_TOOL)
        .then(|| call["arguments_json"].as_str())
        .flatten()
}

/// `calls_json` with the marker in each `propose_change` call's arguments.
fn marked_calls(calls_json: &str, names: &BTreeSet<String>) -> String {
    let mut calls: Value = serde_json::from_str(calls_json).unwrap_or_default();
    for call in calls.as_array_mut().into_iter().flatten() {
        let Some(args) = proposal_args(call) else {
            continue;
        };
        let marked = match serde_json::from_str::<Value>(args) {
            Ok(mut value) => {
                hide_in(&mut value, names);
                value.to_string()
            }
            Err(_) => without_names(args, names),
        };
        call["arguments_json"] = Value::String(marked);
    }
    calls.to_string()
}

fn hide_in(value: &mut Value, names: &BTreeSet<String>) {
    match value {
        Value::String(text) => *text = without_names(text, names),
        Value::Number(n) if names.contains(&n.to_string()) => {
            *value = Value::String(MARKER.to_string());
        }
        Value::Array(items) => items.iter_mut().for_each(|v| hide_in(v, names)),
        Value::Object(map) => {
            *map = std::mem::take(map)
                .into_iter()
                .map(|(key, mut v)| {
                    hide_in(&mut v, names);
                    (without_names(&key, names), v)
                })
                .collect();
        }
        _ => {}
    }
}

// --------------------------------------------------------------- the count

/// The tables that keep a model's name.
const TABLES: [&str; 5] = [
    "model_calls",
    "context_overflows",
    "capability_probes",
    "capability_file_probes",
    "probe_spend",
];

impl Reader {
    /// The key-shaped models' names the tables hold, each once, as its
    /// SHA-256 in hex: what was stored before such a name was refused. It
    /// only reads.
    pub fn key_shaped_models(&self) -> Result<BTreeSet<String>, StoreError> {
        let mut found = BTreeSet::new();
        for table in TABLES {
            let mut st = self.conn.prepare(&format!(
                "SELECT DISTINCT model FROM {table} WHERE model IS NOT NULL"
            ))?;
            for name in st.query_map([], |r| r.get::<_, String>(0))? {
                let name = name?;
                if key_shaped_model(&name) {
                    found.insert(hex::encode(Sha256::digest(name.as_bytes())));
                }
            }
        }
        Ok(found)
    }

    /// Every copy of a config file that an approval stored, of any version,
    /// each once: its path and bytes. For a count; the approved set is read
    /// with [`Reader::approved_grant_set`].
    pub fn approved_file_copies(&self) -> Result<Vec<(String, Vec<u8>)>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT path, bytes FROM approved_grant_files ORDER BY path, bytes",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
