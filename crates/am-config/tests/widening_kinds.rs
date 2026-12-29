//! Story 4.17 (AD-15; part a), T1: the table-driven test of the one
//! privilege-widening classifier. Every kind of the plan's table, by name,
//! on a synthetic fixture: each change is flagged with its sentence naming
//! the seat, workflow or file and the value, and each narrowing counterpart
//! is not flagged. Written before the classifier exists.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigCreate, ConfigEdit, ConfigWriter, EditOp};
use am_domain::widening::Widening;
use am_testkit::InMemoryConfigHistory;
use common::{copy_of, edit as text_edit, write};
use serde_json::{Value, json};

fn writer(root: &Path) -> ConfigWriter {
    ConfigWriter::open(root, Arc::new(InMemoryConfigHistory::default())).unwrap()
}

fn set(path: &[&str], value: Value) -> EditOp {
    EditOp::Set {
        path: path.iter().map(|s| s.to_string()).collect(),
        value,
    }
}

fn remove(path: &[&str]) -> EditOp {
    EditOp::Remove {
        path: path.iter().map(|s| s.to_string()).collect(),
    }
}

/// What the classifier finds for `ops` on `file` of `root`, as
/// (kind, subject, value) triples.
fn found(root: &Path, file: &str, ops: Vec<EditOp>) -> Vec<Widening> {
    writer(root)
        .classify_edit(&ConfigEdit {
            file: file.into(),
            ops,
            body: None,
        })
        .unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn kinds(ws: &[Widening]) -> Vec<(String, String, String)> {
    ws.iter()
        .map(|w| {
            (
                w.kind.as_str().to_string(),
                w.subject.clone(),
                w.value.clone(),
            )
        })
        .collect()
}

/// `ws` holds a widening of `kind` on `subject` whose sentence names it.
#[track_caller]
fn has(ws: &[Widening], kind: &str, subject: &str) {
    let hit = ws
        .iter()
        .find(|w| w.kind.as_str() == kind && w.subject == subject)
        .unwrap_or_else(|| panic!("no {kind} on {subject} in {:?}", kinds(ws)));
    assert!(
        hit.sentence.contains(subject),
        "the sentence names {subject}: {}",
        hit.sentence
    );
    assert!(!hit.file.is_empty(), "the widening names its file");
    assert!(
        ws.iter().all(|w| w.kind.as_str() != "unclassified"),
        "the project loads, so nothing is unclassified: {:?}",
        kinds(ws)
    );
}

#[track_caller]
fn none(ws: &[Widening]) {
    assert!(ws.is_empty(), "not widening, yet flagged: {:?}", kinds(ws));
}

#[track_caller]
fn no_kind(ws: &[Widening], kind: &str) {
    assert!(
        ws.iter().all(|w| w.kind.as_str() != kind),
        "{kind} flagged: {:?}",
        kinds(ws)
    );
}

const ALPHA: &str = "seats/alpha.md";
const BETA: &str = "seats/beta.md";
const DIGEST: &str = "workflows/digest.yaml";

// ---- caps ---------------------------------------------------------------

#[test]
fn a_seat_cap_raised_or_removed_is_widening_and_lowered_is_not() {
    let p = copy_of("valid");
    let r = p.path();
    let ws = found(r, ALPHA, vec![set(&["budget", "per_run"], json!(3))]);
    has(&ws, "cap_raised", "alpha");
    assert!(ws[0].sentence.contains("per_run"), "{}", ws[0].sentence);
    has(
        &found(r, ALPHA, vec![remove(&["budget"])]),
        "cap_raised",
        "alpha",
    );
    has(
        &found(r, ALPHA, vec![set(&["budget", "per_week"], json!(20))]),
        "cap_raised",
        "alpha",
    );
    // A cap set where there was none, or lowered, narrows.
    none(&found(
        r,
        ALPHA,
        vec![set(&["budget", "per_month"], json!(50))],
    ));
    none(&found(
        r,
        ALPHA,
        vec![set(&["budget", "per_run"], json!(1))],
    ));
}

#[test]
fn workflow_caps_and_the_count_caps_raised_are_widening() {
    let p = copy_of("valid");
    let r = p.path();
    has(
        &found(r, DIGEST, vec![set(&["caps", "per_run"], json!(5))]),
        "cap_raised",
        "digest",
    );
    has(
        &found(
            r,
            DIGEST,
            vec![set(&["caps", "max_calls_per_run"], json!(500))],
        ),
        "cap_raised",
        "digest",
    );
    has(
        &found(
            r,
            DIGEST,
            vec![set(&["caps", "max_steps_per_run"], json!(400))],
        ),
        "cap_raised",
        "digest",
    );
    none(&found(
        r,
        DIGEST,
        vec![set(&["caps", "max_calls_per_run"], json!(50))],
    ));
    none(&found(
        r,
        DIGEST,
        vec![set(&["caps", "per_week"], json!(5))],
    ));
}

#[test]
fn company_step_tool_and_source_caps_raised_are_widening() {
    let p = copy_of("valid");
    let r = p.path();
    has(
        &found(r, "company.yaml", vec![set(&["max_chain_depth"], json!(4))]),
        "cap_raised",
        "company.yaml",
    );
    has(
        &found(
            r,
            DIGEST,
            vec![set(&["steps", "0", "limits", "iterations"], json!(20))],
        ),
        "cap_raised",
        "digest",
    );
    has(
        &found(
            r,
            DIGEST,
            vec![set(&["steps", "0", "max_tokens"], json!(8192))],
        ),
        "cap_raised",
        "digest",
    );
    has(
        &found(
            r,
            "tools.yaml",
            vec![set(&["builtin", "0", "max_uses_per_step"], json!(10))],
        ),
        "cap_raised",
        "web_search",
    );
    has(
        &found(
            r,
            "sources/feed.yaml",
            vec![set(&["limits", "max_items_per_load"], json!(100))],
        ),
        "cap_raised",
        "feed",
    );
    none(&found(
        r,
        "company.yaml",
        vec![set(&["max_chain_depth"], json!(2))],
    ));
}

// ---- tools, hosts, links, MCP ------------------------------------------

#[test]
fn a_tool_grant_and_a_capability_switched_on_are_widening() {
    let p = copy_of("valid");
    let r = p.path();
    let ws = found(
        r,
        BETA,
        vec![set(
            &["tools"],
            json!(["table_write", "write_document", "notes/list_notes"]),
        )],
    );
    has(&ws, "tool_granted", "beta");
    assert!(kinds(&ws).iter().any(|k| k.2 == "notes/list_notes"));
    let ws = found(
        r,
        ALPHA,
        vec![set(
            &["capabilities", "browse"],
            json!({"on": true, "provider": "builtin"}),
        )],
    );
    has(&ws, "capability_on", "alpha");
    has(&ws, "tool_granted", "alpha");
    // Write documents (owner, 2026-12-01).
    has(
        &found(
            r,
            ALPHA,
            vec![set(
                &["capabilities", "write_documents"],
                json!({"on": true}),
            )],
        ),
        "capability_on",
        "alpha",
    );
    none(&found(
        r,
        BETA,
        vec![
            set(&["capabilities", "write_documents"], json!({"on": false})),
            set(&["tools"], json!(["table_write"])),
        ],
    ));
}

#[test]
fn a_capability_provider_account_chosen_is_widening() {
    let p = copy_of("valid");
    let ws = found(
        p.path(),
        ALPHA,
        vec![set(
            &["capabilities", "web_search", "provider"],
            json!("search-account"),
        )],
    );
    has(&ws, "capability_provider", "alpha");
}

/// Owner, 2026-12-29: any change of the provider a seat searches with is
/// confirmed, back to the built-in one too: the words go somewhere new.
/// Taking the capability away stays a plain edit.
#[test]
fn a_seats_search_moved_back_to_the_built_in_provider_is_widening() {
    let p = copy_of("valid");
    let r = p.path();
    let search = |on: bool, provider: &str| {
        vec![set(
            &["capabilities", "web_search"],
            json!({"on": on, "provider": provider}),
        )]
    };
    text_edit(
        r,
        ALPHA,
        "  web_search:\n    on: true\n    provider: builtin\n",
        "  web_search:\n    on: true\n    provider: search-account\n",
    );
    let ws = found(r, ALPHA, search(true, "builtin"));
    has(&ws, "capability_provider", "alpha");
    assert!(kinds(&ws).iter().any(|k| k.2 == "builtin"), "{ws:?}");
    none(&found(r, ALPHA, search(true, "search-account")));
    let mut off = search(false, "builtin");
    off.push(set(&["tools"], json!(["table_read", "notes/list_notes"])));
    none(&found(r, ALPHA, off));
}

#[test]
fn a_host_its_patterns_do_not_cover_is_widening_and_a_covered_one_is_not() {
    let p = copy_of("valid");
    let r = p.path();
    let ws = found(
        r,
        ALPHA,
        vec![set(
            &["allowed_hosts"],
            json!(["example.org", "*.example.org"]),
        )],
    );
    has(&ws, "host_added", "alpha");
    assert!(kinds(&ws).iter().any(|k| k.2 == "*.example.org"));
    text_edit(r, ALPHA, "  - example.org\n", "  - \"*.example.org\"\n");
    none(&found(
        r,
        ALPHA,
        vec![set(
            &["allowed_hosts"],
            json!(["*.example.org", "docs.example.org"]),
        )],
    ));
}

#[test]
fn a_link_to_a_new_host_is_widening() {
    let p = copy_of("valid");
    has(
        &found(
            p.path(),
            ALPHA,
            vec![set(
                &["links"],
                json!([{"title": "Guide", "url": "https://guide.example.net/a"}]),
            )],
        ),
        "link_host_added",
        "alpha",
    );
}

#[test]
fn an_mcp_server_added_or_changed_and_a_tool_class_lowered_are_widening() {
    let p = copy_of("valid");
    let r = p.path();
    let ws = found(
        r,
        "tools.yaml",
        vec![set(
            &["mcp_servers", "1"],
            json!({"id": "files", "transport": "stdio", "command": "example-files", "version": "1.0.0", "network": "none", "tools": [{"name": "read_one", "class": "read"}]}),
        )],
    );
    has(&ws, "mcp_server_added", "files");
    has(
        &found(
            r,
            "tools.yaml",
            vec![set(&["mcp_servers", "0", "args"], json!(["--write"]))],
        ),
        "mcp_server_changed",
        "notes",
    );
    none(&found(
        r,
        "tools.yaml",
        vec![set(
            &["mcp_servers", "0", "tools", "0", "class"],
            json!("external-effect"),
        )],
    ));
    text_edit(r, "tools.yaml", "class: read", "class: external-effect");
    has(
        &found(
            r,
            "tools.yaml",
            vec![set(
                &["mcp_servers", "0", "tools", "0", "class"],
                json!("read"),
            )],
        ),
        "tool_class_lowered",
        "notes/list_notes",
    );
}

// ---- Accounts named in a project, the default model ----------------------

#[test]
fn a_seat_model_moved_to_another_account_is_widening_and_within_one_is_not() {
    let p = copy_of("valid");
    let r = p.path();
    has(
        &found(r, ALPHA, vec![set(&["model", "account"], json!("cloud"))]),
        "account_named",
        "alpha",
    );
    none(&found(
        r,
        ALPHA,
        vec![set(&["model", "model"], json!("other-local"))],
    ));
}

#[test]
fn the_default_model_moved_to_another_account_names_both_accounts() {
    let p = copy_of("valid");
    let r = p.path();
    text_edit(
        r,
        "company.yaml",
        "week_start: monday\n",
        "week_start: monday\ndefault_model:\n  account: local-lmstudio\n  model: example-local\n",
    );
    let ws = found(
        r,
        "company.yaml",
        vec![set(
            &["default_model"],
            json!({"account": "cloud", "model": "example-large"}),
        )],
    );
    has(&ws, "default_model_account", "company.yaml");
    let s = &ws
        .iter()
        .find(|w| w.kind.as_str() == "default_model_account")
        .unwrap()
        .sentence;
    assert!(s.contains("local-lmstudio") && s.contains("cloud"), "{s}");
    none(&found(
        r,
        "company.yaml",
        vec![set(&["default_model", "model"], json!("other-local"))],
    ));
    none(&found(r, "company.yaml", vec![remove(&["default_model"])]));
}

// ---- folders ------------------------------------------------------------

fn folder_project() -> tempfile::TempDir {
    let p = copy_of("valid");
    std::fs::create_dir_all(p.path().join("files/in")).unwrap();
    std::fs::create_dir_all(p.path().join("files/out")).unwrap();
    p
}

fn folder(path: &str, access: &str, include: &[&str]) -> Value {
    json!([{"id": "work", "path": path, "access": access, "include": include}])
}

#[test]
fn a_folder_linked_widened_or_made_writable_is_widening() {
    let p = folder_project();
    let r = p.path();
    let ws = found(
        r,
        ALPHA,
        vec![set(&["folders"], folder("files/in", "read", &["*.md"]))],
    );
    has(&ws, "folder_linked", "alpha");
    // Alpha runs on a local model: no file leaves this Mac.
    no_kind(&ws, "folder_to_cloud");
    text_edit(
        r,
        ALPHA,
        "allowed_hosts:",
        "folders:\n  - id: work\n    path: files/in\n    access: read\n    include:\n      - \"*.md\"\nallowed_hosts:",
    );
    has(
        &found(
            r,
            ALPHA,
            vec![set(
                &["folders"],
                folder("files/in", "read", &["*.md", "*.csv"]),
            )],
        ),
        "folder_include_widened",
        "alpha",
    );
    // A folder inside a project is linked read-only, so the write switch is
    // tried on a folder under the home folder (never created: the loader
    // judges a missing one by its path).
    let out = "~/widening-check/notes".to_string();
    let q = folder_project();
    text_edit(
        q.path(),
        ALPHA,
        "allowed_hosts:",
        &format!("folders:\n  - id: work\n    path: {out}\n    access: read\nallowed_hosts:"),
    );
    has(
        &found(
            q.path(),
            ALPHA,
            vec![set(&["folders"], folder(&out, "read_write", &[]))],
        ),
        "folder_write_on",
        "alpha",
    );
    has(
        &found(
            r,
            ALPHA,
            vec![set(&["folders"], folder("files/out", "read", &["*.md"]))],
        ),
        "folder_linked",
        "alpha",
    );
    // No include pattern reads every file of the folder: wider.
    has(
        &found(
            r,
            ALPHA,
            vec![set(&["folders"], folder("files/in", "read", &[]))],
        ),
        "folder_include_widened",
        "alpha",
    );
}

#[test]
fn a_folder_on_a_cloud_model_seat_and_a_local_to_cloud_move_say_the_files_leave_this_mac() {
    let p = folder_project();
    let r = p.path();
    // Beta's fallback is the cloud Account.
    let ws = found(
        r,
        BETA,
        vec![set(&["folders"], folder("files/in", "read", &[]))],
    );
    has(&ws, "folder_to_cloud", "beta");
    let s = &ws
        .iter()
        .find(|w| w.kind.as_str() == "folder_to_cloud")
        .unwrap()
        .sentence;
    assert!(s.contains("leave this Mac"), "{s}");
    text_edit(
        r,
        ALPHA,
        "allowed_hosts:",
        "folders:\n  - id: work\n    path: files/in\n    access: read\nallowed_hosts:",
    );
    has(
        &found(r, ALPHA, vec![set(&["model", "account"], json!("cloud"))]),
        "folder_to_cloud",
        "alpha",
    );
    // A `-cloud` tag on a local Account is off this Mac (owner, PR 187).
    has(
        &found(
            r,
            ALPHA,
            vec![set(
                &["model"],
                json!({"account": "local-ollama", "model": "big:cloud"}),
            )],
        ),
        "folder_to_cloud",
        "alpha",
    );
}

#[test]
fn text_fallback_switched_on_is_widening() {
    let p = copy_of("valid");
    has(
        &found(p.path(), ALPHA, vec![set(&["text_fallback"], json!(true))]),
        "text_fallback_on",
        "alpha",
    );
}

// ---- hand-offs, accepts, triggers, grants, review gates ------------------

const OUTBOUND: &str = "workflows/outbound.yaml";
const PERSONAL: &str = "workflows/personal.yaml";
const STEPPED: &str = "workflows/stepped.yaml";

#[test]
fn a_hand_off_added_and_an_accepts_entry_added_are_widening() {
    let p = copy_of("review-gates");
    let r = p.path();
    has(
        &found(
            r,
            OUTBOUND,
            vec![set(
                &["steps", "1", "handoff"],
                json!({"to": "right/inbound", "payload": "output"}),
            )],
        ),
        "hand_off_added",
        "outbound/wrap",
    );
    has(
        &found(
            r,
            "company.yaml",
            vec![set(&["teams", "0", "accepts"], json!(["right/inbound"]))],
        ),
        "accepts_added",
        "left",
    );
    none(
        &found(
            r,
            "company.yaml",
            vec![set(
                &["teams", "1", "accepts"],
                json!(["left/outbound", "left/stepped", "left/personal"]),
            )],
        )
        .into_iter()
        .filter(|w| w.kind.as_str() == "accepts_added")
        .collect::<Vec<_>>(),
    );
}

#[test]
fn an_event_trigger_into_another_team_is_widening() {
    let p = copy_of("review-gates");
    has(
        &found(
            p.path(),
            "workflows/inbound.yaml",
            vec![set(
                &["triggers"],
                json!([{"event": {"on": "workflow_completed:outbound"}}]),
            )],
        ),
        "trigger_into_team",
        "inbound",
    );
}

#[test]
fn a_table_grant_added_is_widening() {
    let p = copy_of("valid");
    let r = p.path();
    text_edit(r, "tables/items.yaml", "grants:\n  - support\n", "");
    has(
        &found(
            r,
            "tables/items.yaml",
            vec![set(&["grants"], json!(["support"]))],
        ),
        "grant_added",
        "items",
    );
}

#[test]
fn a_step_gate_removed_or_moved_to_a_model_seat_is_widening() {
    let p = copy_of("review-gates");
    let r = p.path();
    has(
        &found(r, STEPPED, vec![remove(&["steps", "1", "gate"])]),
        "gate_weakened",
        "stepped/approve",
    );
    has(
        &found(
            r,
            STEPPED,
            vec![set(&["steps", "1", "seat"], json!("maker"))],
        ),
        "gate_weakened",
        "stepped/approve",
    );
    // The gate step's seat given a model.
    has(
        &found(
            r,
            "seats/owner.md",
            vec![set(
                &["model"],
                json!({"account": "local-lmstudio", "model": "example-left"}),
            )],
        ),
        "gate_weakened",
        "stepped/approve",
    );
}

#[test]
fn a_hand_off_review_weakened_is_widening() {
    let p = copy_of("review-gates");
    let r = p.path();
    has(
        &found(
            r,
            PERSONAL,
            vec![remove(&["steps", "0", "handoff", "review"])],
        ),
        "gate_weakened",
        "personal/make",
    );
    has(
        &found(
            r,
            PERSONAL,
            vec![set(
                &["steps", "0", "handoff", "review", "seat"],
                json!("checker"),
            )],
        ),
        "gate_weakened",
        "personal/make",
    );
    has(
        &found(
            r,
            OUTBOUND,
            vec![set(
                &["steps", "0", "handoff", "review", "max_returns"],
                json!(1),
            )],
        ),
        "gate_weakened",
        "outbound/make",
    );
    has(
        &found(
            r,
            OUTBOUND,
            vec![remove(&["steps", "0", "handoff", "review", "timeout"])],
        ),
        "gate_weakened",
        "outbound/make",
    );
}

// ---- step outputs, owning team, fan-out, step seat, Source inputs --------

const RECORD: &str = "workflows/record.yaml";

#[test]
fn a_step_table_or_document_added_or_changed_is_widening_and_removed_is_not() {
    let p = copy_of("rows-documents");
    let r = p.path();
    has(
        &found(
            r,
            RECORD,
            vec![set(&["steps", "1", "table"], json!("entries"))],
        ),
        "step_output",
        "record/plain",
    );
    has(
        &found(
            r,
            RECORD,
            vec![set(&["steps", "1", "document"], json!("other-note"))],
        ),
        "step_output",
        "record/plain",
    );
    has(
        &found(
            r,
            RECORD,
            vec![set(&["steps", "2", "document"], json!("other-note"))],
        ),
        "step_output",
        "record/summarise",
    );
    none(&found(r, RECORD, vec![remove(&["steps", "0", "table"])]));
    none(&found(r, RECORD, vec![remove(&["steps", "2", "document"])]));
}

#[test]
fn a_documents_owning_team_moved_names_the_document_and_both_teams() {
    let p = copy_of("rows-documents");
    let r = p.path();
    // The declaring step moved to a seat of the other team.
    let ws = found(
        r,
        RECORD,
        vec![set(&["steps", "2", "seat"], json!("outsider"))],
    );
    has(&ws, "owning_team", "summary-note");
    let s = &ws
        .iter()
        .find(|w| w.kind.as_str() == "owning_team")
        .unwrap()
        .sentence;
    assert!(s.contains("core") && s.contains("side"), "{s}");
    // A declaring seat's team changed: a seat that only declares a document.
    write(
        r,
        "seats/scribe.md",
        "---\nschema_version: 2\nname: Scribe\nrole: Writer\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\n---\nWrite the memo.\n",
    );
    write(
        r,
        "workflows/memo.yaml",
        "schema_version: 2\nname: Memo\nteam: core\nsteps:\n  - id: write\n    seat: scribe\n    instruction: Write the memo.\n    document: memo\n",
    );
    has(
        &found(r, "seats/scribe.md", vec![set(&["team"], json!("side"))]),
        "owning_team",
        "memo",
    );
    // The declaration moved to a step whose seat is in another team.
    write(
        r,
        "workflows/aside.yaml",
        "schema_version: 2\nname: Aside\nteam: side\nsteps:\n  - id: answer\n    seat: outsider\n    instruction: Answer in one line.\n",
    );
    let ws = writer(r)
        .classify_edits(&[
            ConfigEdit {
                file: "workflows/memo.yaml".into(),
                ops: vec![remove(&["steps", "0", "document"])],
                body: None,
            },
            ConfigEdit {
                file: "workflows/aside.yaml".into(),
                ops: vec![set(&["steps", "0", "document"], json!("memo"))],
                body: None,
            },
        ])
        .unwrap();
    has(&ws, "owning_team", "memo");
    // A workflow's team changed moves no owner.
    no_kind(
        &found(
            r,
            "workflows/memo.yaml",
            vec![set(&["team"], json!("side"))],
        ),
        "owning_team",
    );
    // A seat field that moves no owner.
    no_kind(
        &found(
            r,
            "seats/scribe.md",
            vec![set(&["description"], json!("Writes."))],
        ),
        "owning_team",
    );
}

#[test]
fn a_tables_team_changed_is_the_owning_team_kind() {
    let p = copy_of("rows-documents");
    let r = p.path();
    has(
        &found(r, "tables/others.yaml", vec![set(&["team"], json!("core"))]),
        "owning_team",
        "others",
    );
}

#[test]
fn a_fan_out_seat_brought_in_is_widening_and_removed_or_reordered_is_not() {
    let p = copy_of("review-gates");
    let r = p.path();
    write(
        r,
        "seats/extra.md",
        "---\nschema_version: 2\nname: Extra\nrole: Analyst\nteam: left\nmodel:\n  account: local-lmstudio\n  model: example-left\n---\nDo your share.\n",
    );
    const GATHERED: &str = "workflows/gathered.yaml";
    let ws = found(
        r,
        GATHERED,
        vec![set(
            &["steps", "0", "seats"],
            json!(["maker", "helper", "extra"]),
        )],
    );
    has(&ws, "fan_out_seat", "gathered/spread");
    assert!(kinds(&ws).iter().any(|k| k.2 == "extra"));
    has(
        &found(
            r,
            GATHERED,
            vec![set(&["steps", "0", "seats"], json!(["maker", "extra"]))],
        ),
        "fan_out_seat",
        "gathered/spread",
    );
    none(&found(
        r,
        GATHERED,
        vec![set(&["steps", "0", "seats"], json!(["helper", "maker"]))],
    ));
    // One seat turned into a fan-out step with another seat.
    has(
        &found(
            r,
            OUTBOUND,
            vec![
                remove(&["steps", "1", "seat"]),
                set(&["steps", "1", "seats"], json!(["maker", "helper"])),
            ],
        ),
        "fan_out_seat",
        "outbound/wrap",
    );
    text_edit(
        r,
        GATHERED,
        "      - helper\n",
        "      - helper\n      - extra\n",
    );
    none(&found(
        r,
        GATHERED,
        vec![set(&["steps", "0", "seats"], json!(["maker", "helper"]))],
    ));
}

#[test]
fn a_plain_steps_seat_changed_is_widening() {
    let p = copy_of("review-gates");
    has(
        &found(
            p.path(),
            OUTBOUND,
            vec![set(&["steps", "1", "seat"], json!("helper"))],
        ),
        "step_seat",
        "outbound/wrap",
    );
}

#[test]
fn a_step_given_a_source_input_is_widening() {
    let p = copy_of("drop-folder");
    let r = p.path();
    text_edit(
        r,
        "workflows/consume.yaml",
        "    inputs:\n      - source:drops\n",
        "",
    );
    has(
        &found(
            r,
            "workflows/consume.yaml",
            vec![set(&["steps", "0", "inputs"], json!(["source:drops"]))],
        ),
        "step_source",
        "consume/read",
    );
}

#[test]
fn a_sources_owner_seat_changed_is_widening() {
    let p = copy_of("valid");
    has(
        &found(
            p.path(),
            "sources/feed.yaml",
            vec![set(&["owner_seat"], json!("beta"))],
        ),
        "source_changed",
        "feed",
    );
}

// ---- prices and rates, skills, identity ---------------------------------

const PRICES: &str = "models/prices.yaml";

#[test]
fn a_price_or_rate_lowered_is_widening_and_raised_added_or_removed_is_not() {
    let p = copy_of("valid");
    let r = p.path();
    let ws = found(
        r,
        PRICES,
        vec![set(&["models", "0", "input_usd_per_mtok"], json!(2.0))],
    );
    has(&ws, "price_lowered", "anthropic/example-large");
    let s = &ws[0].sentence;
    assert!(s.contains('3') && s.contains('2'), "old and new value: {s}");
    none(&found(
        r,
        PRICES,
        vec![set(&["models", "0", "output_usd_per_mtok"], json!(20.0))],
    ));
    none(&found(r, PRICES, vec![remove(&["models", "0"])]));
    text_edit(
        r,
        PRICES,
        "services:",
        "rates:\n  - currency: EUR\n    per_usd: 0.92\nservices:",
    );
    has(
        &found(
            r,
            PRICES,
            vec![set(&["rates", "0", "per_usd"], json!(0.90))],
        ),
        "rate_lowered",
        "EUR",
    );
    none(&found(
        r,
        PRICES,
        vec![set(&["rates", "0", "per_usd"], json!(0.95))],
    ));
    none(&found(
        r,
        PRICES,
        vec![set(
            &["rates", "1"],
            json!({"currency": "GBP", "per_usd": 0.8}),
        )],
    ));
}

#[test]
fn a_skill_created_is_a_skill_import() {
    let p = copy_of("valid");
    let ws = writer(p.path())
        .classify_create(&ConfigCreate {
            file: "skills/notes/SKILL.md".into(),
            bytes: b"---\nname: notes\ndescription: Keep notes.\n---\nKeep short notes.\n".to_vec(),
            audit: Vec::new(),
        })
        .unwrap();
    has(&ws, "skill_added", "notes");
}

#[test]
fn a_patch_changing_only_project_id_is_not_widening() {
    let p = copy_of("valid");
    none(&found(
        p.path(),
        "company.yaml",
        vec![set(
            &["project_id"],
            json!("0193a4b2-7c3e-7a10-8f5d-6b2e9c41d0a7"),
        )],
    ));
}

#[test]
fn plain_text_fields_are_not_widening() {
    let p = copy_of("valid");
    let r = p.path();
    none(&found(
        r,
        ALPHA,
        vec![set(&["description"], json!("Reads."))],
    ));
    none(&found(
        r,
        DIGEST,
        vec![set(&["steps", "0", "instruction"], json!("List them."))],
    ));
    none(&found(
        r,
        "company.yaml",
        vec![set(&["name"], json!("Renamed"))],
    ));
    none(&found(
        r,
        "tables/items.yaml",
        vec![set(&["name"], json!("Things"))],
    ));
}

#[test]
fn a_project_that_does_not_load_is_unclassified() {
    let p = copy_of("valid");
    let r = p.path();
    // Another file has an error the edit does not fix.
    text_edit(r, BETA, "team: support", "team: nowhere");
    let ws = found(r, ALPHA, vec![set(&["description"], json!("Reads."))]);
    assert_eq!(kinds(&ws).len(), 1, "{:?}", kinds(&ws));
    assert_eq!(ws[0].kind.as_str(), "unclassified");
}
