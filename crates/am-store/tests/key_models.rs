//! Story 12.49 (DR-635, DR-653): the store's second line of defence. Each
//! command that takes a model's name, given a name shaped as a key directly
//! past the config writer, writes the marker in its row and audit entry. A
//! Proposal with such a name in a patch is refused whole, and the journaled
//! call that carried it holds the marker. The names stored before this story
//! are counted, never changed. Canary values only. Written before the code.
//!
//! ```text
//! am_store::Reader::key_shaped_models() -> Result<BTreeSet<String>, StoreError>   // sha256 of each name
//! am_store::Reader::approved_file_copies() -> Result<Vec<(String, Vec<u8>)>, StoreError>
//! ```
#![forbid(unsafe_code)]

#[path = "support/proposal_rig.rs"]
mod proposal_rig;

use std::collections::{BTreeMap, BTreeSet};

use am_domain::local::WindowSource;
use am_domain::redaction::MARKER;
use am_domain::{HumanActor, InboxKind, QuestionChoice, Taint};
use am_store::{
    CallPurpose, GrantApproval, GrantReason, NewInboxItem, NewOverflow, TryKind, TurnReply,
    WriteCommand, new_id,
};
use proposal_rig::*;
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const CANARIES: [&str; 7] = [
    "sk-ant-api03-Q7zcanary-0123456789-w9Kx",
    "sk-Q7zcanary9",
    "Q7z4canary8Kd02w9KxTm31PbV5canar",
    " sk-Q7zcanary9",
    "my sk-Q7zcanary9",
    "vendor/sk-Q7zcanary9",
    "vendor:sk-Q7zcanary9",
];

/// No piece of a canary in the database, its WAL or the audit export.
fn no_canary(r: &Rig, what: &str) {
    let has = |bytes: &[u8]| bytes.windows(3).any(|w| w == b"Q7z");
    for file in ["state.db", "state.db-wal"] {
        let bytes = std::fs::read(r.db.with_file_name(file)).unwrap_or_default();
        assert!(!has(&bytes), "{what}: {file} holds the key");
    }
    assert!(!format!("{:?}", r.audit()).contains("Q7z"), "{what}");
}

fn models(r: &Rig, table: &str) -> Vec<String> {
    let c = Connection::open(&r.db).unwrap();
    let mut st = c.prepare(&format!("SELECT model FROM {table}")).unwrap();
    st.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn reserve(r: &Rig, a: &Attempt, seq: i64, model: &str) -> String {
    let id = new_id();
    r.exec(WriteCommand::ReserveCall {
        step_run_id: a.id.clone(),
        call_id: id.clone(),
        call_seq: seq,
        price: am_domain::money::CallPrice::local(),
        rate: am_domain::money::Rate::none("EUR"),
        counted_input_tokens: 0,
        max_output_tokens: 0,
        week: "2026-11-23".into(),
        team: "core".into(),
        taint: Taint::Clean,
        purpose: CallPurpose::Turn,
        prompt: vec![],
        account: "local-lmstudio".into(),
        model: model.into(),
        turn: seq,
        try_kind: TryKind::First,
        window: None,
        caps: am_store::CallCaps::none("2026-11".to_string()),
    })
    .unwrap();
    id
}

fn reserve_probe(r: &Rig, model: &str) {
    let call_id = new_id();
    let person = || HumanActor::new("owner", "Owner").into();
    let w = r.store.writer();
    w.exec(
        person(),
        WriteCommand::ReserveProbeCall {
            call_id: call_id.clone(),
            account_id: "cloud".into(),
            model: model.into(),
            price: am_domain::money::CallPrice::local(),
            rate: am_domain::money::Rate::none("EUR"),
            counted_input_tokens: 0,
            max_output_tokens: 1,
            week: "2026-11-23".into(),
            month: "2026-11".into(),
            company_week: None,
        },
    )
    .unwrap();
    w.exec(
        person(),
        WriteCommand::SettleProbeCall {
            call_id,
            usage: None,
        },
    )
    .unwrap();
}

fn record_probe(r: &Rig, model: &str) {
    r.exec(WriteCommand::RecordProbe {
        account_id: "local-lmstudio".into(),
        model: model.into(),
        destination: "http://127.0.0.1:1234".into(),
        tool_call_passed: false,
        schema_output_passed: false,
        why: Some(format!("the model `{model}` gave no answer")),
        files: vec![am_store::FileProbe {
            chip: "images".into(),
            passed: false,
            why: Some(format!("`{model}` read nothing")),
        }],
    })
    .unwrap();
}

fn pause(r: &Rig, a: &Attempt, model: &str) {
    r.exec(WriteCommand::PauseForOverflow {
        step_run_id: a.id.clone(),
        overflow: NewOverflow {
            id: new_id(),
            turn: 1,
            link_index: 0,
            account: "local-lmstudio".into(),
            model: model.into(),
            prompt_tokens: 38_000,
            output_tokens: 1_000,
            window: 32_768,
            window_source: WindowSource::Loaded,
            warning: Some(format!("the window of {model} was capped")),
        },
        choices: vec![QuestionChoice::SplitInput],
        item: NewInboxItem {
            id: new_id(),
            kind: InboxKind::Question,
            payload: None,
            taint: Taint::Clean,
            title: format!("Step propose does not fit LM Studio › {model}"),
            body: format!("LM Studio › {model} holds 32,768. Nothing was sent."),
            max_returns: None,
        },
    })
    .unwrap();
}

fn fell_back(r: &Rig, model: &str) {
    r.exec(WriteCommand::Audit {
        action: "model.fallback_used".into(),
        target: SEAT.into(),
        outcome: "switched".into(),
        hash: None,
        args: BTreeMap::from([
            ("from_account".to_string(), "local-lmstudio".to_string()),
            ("from_model".into(), model.to_string()),
            ("to_account".into(), "local-ollama".into()),
            ("to_model".into(), model.to_string()),
            ("words".into(), format!("`{model}` did not answer")),
        ]),
    })
    .unwrap();
}

#[test]
fn each_command_that_takes_a_models_name_writes_the_marker() {
    for canary in CANARIES {
        let r = rig();
        let a = r.begin(Taint::Clean);
        reserve(&r, &a, 1, canary);
        reserve_probe(&r, canary);
        record_probe(&r, canary);
        fell_back(&r, canary);
        pause(&r, &a, canary);
        for table in [
            "model_calls",
            "probe_spend",
            "capability_probes",
            "capability_file_probes",
            "context_overflows",
        ] {
            assert_eq!(models(&r, table), [MARKER], "{table}");
        }
        for (action, key) in [
            ("model_call.reserved", "model"),
            ("probe_call.reserved", "model"),
            ("context.overflowed", "model"),
            ("model.fallback_used", "from_model"),
            ("model.fallback_used", "to_model"),
        ] {
            let entries = r.entries(action);
            assert_eq!(entries.len(), 1, "{action}");
            assert_eq!(entries[0]["args"][key], MARKER, "{action}");
        }
        assert_eq!(
            r.entries("capability.probed")[0]["target"],
            format!("local-lmstudio › {MARKER}")
        );
        no_canary(&r, canary);
        assert!(r.reader().key_shaped_models().unwrap().is_empty());
    }
}

#[test]
fn a_real_models_name_is_stored_as_it_is() {
    let text =
        std::fs::read_to_string("../../fixtures/model-names/real.txt").expect("the list is read");
    let mut names: Vec<&str> = text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    names.sort_unstable();
    let r = rig();
    let a = r.begin(Taint::Clean);
    for (n, name) in names.iter().enumerate() {
        reserve(&r, &a, n as i64 + 1, name);
        record_probe(&r, name);
        reserve_probe(&r, name);
    }
    for table in ["model_calls", "capability_probes", "probe_spend"] {
        let mut stored = models(&r, table);
        stored.sort_unstable();
        assert_eq!(stored, names, "{table}");
    }
    assert!(r.reader().key_shaped_models().unwrap().is_empty());
}

fn patch(file: &str, path: &[&str], value: Value) -> Value {
    json!({"file": file, "ops": [{"op": "set", "path": path, "value": value}]})
}

/// A good patch, then one that carries `name` in each place of a model.
fn proposals_with(name: &str) -> Vec<String> {
    let good = patch("seats/a.md", &["description"], json!("Good."));
    let model = json!({"account": "local-lmstudio", "model": name});
    [
        patch("seats/b.md", &["model"], model.clone()),
        patch("seats/b.md", &["model", "model"], json!(name)),
        patch("seats/b.md", &["model"], json!(name)),
        patch("seats/b.md", &["fallback"], json!([model])),
        patch("seats/b.md", &["fallback", "0"], model.clone()),
        patch("company.yaml", &["default_model"], model),
        patch("models/prices.yaml", &["models", "0", "model"], json!(name)),
        patch(
            "models/capabilities.yaml",
            &["models"],
            json!([{"provider": "anthropic", "model": name}]),
        ),
    ]
    .into_iter()
    .map(|bad| {
        json!({"patches": [good.clone(), bad], "summary": format!("Use {name} from now on.")})
            .to_string()
    })
    .collect()
}

#[test]
fn a_proposal_with_a_key_as_a_models_name_is_refused_whole() {
    for canary in CANARIES {
        for args in proposals_with(canary) {
            let why = am_store::parse_proposal_args(&args).expect_err("refused");
            assert!(!why.contains("Q7z"), "{why}");
            assert!(why.contains("looks like a key"), "{why}");
            assert!(why.contains("patch 2"), "{why}");
        }
        // Typed arguments that skipped the parse.
        let r = rig();
        let a = r.begin(Taint::Clean);
        let call = r.issue(&a, 1, Taint::Clean);
        let before = r.state();
        let mut typed = args(&[]);
        typed.patches.push(am_domain::proposal::ConfigPatch {
            file: "seats/b.md".into(),
            ops: vec![am_domain::proposal::PatchOp::Set {
                path: vec!["model".into(), "model".into()],
                value_json: json!(canary).to_string(),
            }],
        });
        let e = r
            .raise_as(a.actor(), &a, &call, 1, typed)
            .expect_err("refused");
        assert!(!e.to_string().contains("Q7z"), "{e}");
        assert_eq!(r.state(), before);
        no_canary(&r, canary);
    }
}

/// The marker is no model's name either: a journaled call that is played
/// again after a restart is refused as it was.
#[test]
fn a_proposal_with_the_marker_as_a_models_name_is_refused() {
    for args in proposals_with(MARKER) {
        am_store::parse_proposal_args(&args).expect_err("refused");
    }
}

#[test]
fn a_proposal_with_a_real_models_name_is_accepted() {
    for name in ["claude-haiku-5-5", "qwen3.5:9b", "vendor/model-7b"] {
        for args in proposals_with(name) {
            am_store::parse_proposal_args(&args).unwrap();
        }
    }
    // Text elsewhere in a patch is no model's name.
    let args = json!({"patches": [
        patch("seats/b.md", &["description"], json!("Q7z4canary8Kd02w9KxTm31PbV5canar")),
        patch("seats/b.md", &["model"], json!({"account": "sk-Q7zcanary9", "model": "m"})),
    ], "summary": "Good."});
    am_store::parse_proposal_args(&args.to_string()).unwrap();
}

/// Settles one reply that calls `propose_change` with `args`, and gives the
/// arguments as journaled.
fn journaled(r: &Rig, args: &str) -> String {
    let a = r.begin(Taint::Clean);
    let call_id = reserve(r, &a, 1, "test-model");
    r.exec(WriteCommand::MarkSent {
        call_id: call_id.clone(),
    })
    .unwrap();
    r.exec(WriteCommand::SettleCall {
        call_id,
        usage: None,
        left: None,
        reply: Some(TurnReply {
            text: "A task-7b for you.".into(),
            tool_calls_json: json!([{"id": "1", "name": TOOL, "arguments_json": args}]).to_string(),
            taint: Taint::Clean,
        }),
    })
    .unwrap();
    let kept = r.reader().turn_replies(&a.id).unwrap().remove(0);
    assert_eq!(kept.text, "A task-7b for you.");
    let calls: Value = serde_json::from_str(&kept.tool_calls_json).unwrap();
    calls[0]["arguments_json"].as_str().unwrap().to_string()
}

/// A call in the wrong shape is refused, and is journaled before that: it
/// holds the marker too.
#[test]
fn a_malformed_proposal_is_journaled_with_the_marker() {
    let name = "sk-Q7zcanary9";
    let whole = proposals_with(name).remove(0);
    let cut = whole[..whole.len() - 3].to_string();
    let as_text = json!({"patches": json!([patch("seats/b.md", &["model"], json!(name))]).to_string(), "summary": "s"});
    let as_path = json!({"patches": [{"file": "seats/b.md", "ops": [{"op": "set", "path": "model.model", "value": name}]}], "summary": "s"});
    for args in [cut, as_text.to_string(), as_path.to_string()] {
        am_store::parse_proposal_args(&args).expect_err("the wrong shape");
        let r = rig();
        let kept = journaled(&r, &args);
        assert!(kept.contains(MARKER), "{kept}");
        no_canary(&r, name);
    }
}

/// A key as a key of the value, or as a step of the path, beside a model.
#[test]
fn a_key_as_a_field_under_a_model_is_refused() {
    for bad in [
        patch("seats/b.md", &["model"], json!({"sk-Q7zcanary9": "x"})),
        patch("seats/b.md", &["model", "sk-Q7zcanary9"], json!("x")),
        json!({"file": "seats/b.md", "ops": [{"op": "remove", "path": ["model", "sk-Q7zcanary9"]}]}),
    ] {
        let args = json!({"patches": [bad], "summary": "s"}).to_string();
        let why = am_store::parse_proposal_args(&args).expect_err("refused");
        assert!(why.contains("looks like a key"), "{why}");
        assert!(!why.contains("Q7z"), "{why}");
        let r = rig();
        journaled(&r, &args);
        no_canary(&r, &args);
    }
}

/// Story 12.67 (1): to take a real model's entry away stays possible, by its
/// place and by a field's name.
#[test]
fn a_proposal_that_removes_a_real_models_entry_is_accepted() {
    for (file, path) in [
        ("seats/b.md", json!(["fallback"])),
        ("seats/b.md", json!(["fallback", "0"])),
        ("seats/b.md", json!(["model"])),
        ("seats/b.md", json!(["model", "model"])),
        ("models/prices.yaml", json!(["models", "0"])),
    ] {
        let args = json!({"patches": [
            {"file": file, "ops": [{"op": "remove", "path": path}]},
        ], "summary": "s"});
        am_store::parse_proposal_args(&args.to_string()).unwrap();
    }
}

/// One name that begins another leaves no tail of it, and a bare beginning
/// does not take letters out of other words.
#[test]
fn names_that_overlap_are_hidden_whole() {
    let r = rig();
    let args = json!({"patches": [
        patch("seats/a.md", &["model"], json!("sk-Q7z")),
        patch("seats/b.md", &["model"], json!("sk-Q7zcanary9")),
        patch("seats/c.md", &["model"], json!("vendor/sk-")),
    ], "summary": "s"});
    let kept = journaled(&r, &args.to_string());
    assert!(!kept.contains("canary9"), "{kept}");
}

/// A Proposal stored before this story is not made again.
#[test]
fn a_stored_proposal_with_such_a_name_is_not_proposed_again() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    let row = r.propose(&a, &[]);
    let c = Connection::open(&r.db).unwrap();
    let triggers: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'proposals'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for t in triggers {
        c.execute_batch(&format!("DROP TRIGGER {t}")).unwrap();
    }
    let held = json!([patch(
        "seats/b.md",
        &["model", "model"],
        json!("sk-Q7zcanary9")
    )]);
    c.execute("UPDATE proposals SET patches_json = ?1", [held.to_string()])
        .unwrap();
    let before = r.state();
    let e = r
        .store
        .writer()
        .repropose(owner(), &row.item_id, NOW_HASH)
        .expect_err("refused");
    assert!(!e.to_string().contains("Q7z"), "{e}");
    assert_eq!(r.state(), before);
}

/// The call that proposed it is journaled for a restart: with the marker, in
/// its arguments and in the text beside it. Another tool's call is kept.
#[test]
fn the_journaled_call_of_a_refused_proposal_holds_the_marker() {
    for canary in CANARIES {
        let args = proposals_with(canary).remove(0);
        let r = rig();
        let a = r.begin(Taint::Clean);
        let call_id = reserve(&r, &a, 1, "test-model");
        r.exec(WriteCommand::MarkSent {
            call_id: call_id.clone(),
        })
        .unwrap();
        let other = json!({"query": "a model"}).to_string();
        r.exec(WriteCommand::SettleCall {
            call_id,
            usage: None,
            left: None,
            reply: Some(TurnReply {
                text: format!("I propose {canary}."),
                tool_calls_json: json!([
                    {"id": "1", "name": TOOL, "arguments_json": args},
                    {"id": "2", "name": "web_search", "arguments_json": other},
                ])
                .to_string(),
                taint: Taint::Clean,
            }),
        })
        .unwrap();
        no_canary(&r, canary);
        let kept = r.reader().turn_replies(&a.id).unwrap().remove(0);
        assert_eq!(kept.text, format!("I propose {MARKER}."));
        let calls: Value = serde_json::from_str(&kept.tool_calls_json).unwrap();
        assert_eq!(calls[1]["arguments_json"], other);
        let again = calls[0]["arguments_json"].as_str().unwrap();
        assert!(again.contains(MARKER), "{again}");
        am_store::parse_proposal_args(again).expect_err("refused again");
    }
}

fn sha(text: &str) -> String {
    hex::encode(Sha256::digest(text))
}

/// Rows written before this story, put there by hand, are counted once per
/// name and are as they were; so are the approved copies.
#[test]
fn what_is_stored_already_is_counted_and_not_changed() {
    let r = rig();
    let a = r.begin(Taint::Clean);
    for seq in 1..=3 {
        reserve(&r, &a, seq, "example-local");
    }
    record_probe(&r, "example-local");
    let c = Connection::open(&r.db).unwrap();
    c.execute_batch(
        "INSERT INTO capability_probes (id, account_id, model, destination, tool_call, schema_output, passed, why, probed_at)
           SELECT 'p-' || m, account_id, m, destination, tool_call, schema_output, passed, why, probed_at
           FROM capability_probes, (SELECT 'sk-Q7zcanary9' AS m UNION SELECT 'vendor/sk-Q7zcanary9');
         INSERT INTO capability_file_probes (id, account_id, model, destination, chip, passed, why, probed_at)
           SELECT 'f-' || m, account_id, m, destination, chip, passed, why, probed_at
           FROM capability_file_probes, (SELECT 'sk-Q7zcanary9' AS m UNION SELECT 'Q7z4canary8Kd02w9KxTm31PbV5canar');",
    )
    .unwrap();
    let rows = |c: &Connection| -> Vec<(String, String)> {
        c.prepare("SELECT id, model FROM capability_probes UNION SELECT id, model FROM capability_file_probes ORDER BY 1")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let before = rows(&c);
    let want: BTreeSet<String> = [
        "sk-Q7zcanary9",
        "vendor/sk-Q7zcanary9",
        "Q7z4canary8Kd02w9KxTm31PbV5canar",
    ]
    .map(sha)
    .into();
    assert_eq!(r.reader().key_shaped_models().unwrap(), want);
    assert_eq!(rows(&c), before);

    let file = |text: &str| BTreeMap::from([("seats/a.md".to_string(), text.as_bytes().to_vec())]);
    for text in ["one", "two", "one"] {
        r.store
            .writer()
            .approve_grant_set(
                HumanActor::new("owner", "Owner").into(),
                GrantApproval {
                    reason: GrantReason::Reload,
                    files: file(text),
                    outside_edits: Vec::new(),
                    widened: Vec::new(),
                },
            )
            .unwrap();
    }
    let copies = r.reader().approved_file_copies().unwrap();
    assert_eq!(
        copies,
        vec![
            ("seats/a.md".to_string(), b"one".to_vec()),
            ("seats/a.md".to_string(), b"two".to_vec()),
        ],
        "each copy once"
    );
}
