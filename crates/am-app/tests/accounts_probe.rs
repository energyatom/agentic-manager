//! Story 2.7 ("Capability chips and Test this model"; R4, AD-31, AD-35;
//! EXPERIENCE.md "Capability chip", "Test this model"): `agentic accounts
//! probe <account> <model> [--project <folder>]` and `agentic accounts
//! chips [--project <folder>]`, through `am_app::cli::accounts` on am-e2e's
//! `local_servers` harness (a real `NetEgress` over the scripted
//! `LocalWire`, a recording Keychain, a temporary HOME). No network, no
//! socket, no real server, no key; canary values only.
//!
//! The CLI pinned here (tests first, 2026-12-04; the plan leaves words and
//! layout to the build, these tests fix them):
//!
//! ```text
//! agentic accounts probe <account> <model> [--project <folder>]
//!     exit 0: both calls passed; one `capability_probes` row and one
//!             `capability.probed` audit entry in the project database
//!     exit 1: a failed probe (row stored, `passed = false`), or a refusal
//!             with nothing stored (server down, cloud Account, unknown
//!             Account, a Key use refusal)
//!     exit 2: usage
//!     prints "Tool call passed" / "Schema output passed", or
//!     "Tool call failed: <why>." / "Schema output failed: <why>." and, on
//!     a failure, that the chips "stay known".
//! agentic accounts chips [--project <folder>]
//!     for each configured Account › model pair (seat model, fallback,
//!     company default), a header line `<account> › <model>` at column 0,
//!     then one line per chip, indented two spaces: `Chip::words()`
//!     ("Tools ✓ tested 2026-12-04", "Context 131,072 ○ known (shipped
//!     model list)", "Cost Free (local)", "Tools not known").
//! Both default `--project` to the current folder; the other verbs still
//! refuse `--project` (usage, exit 2).
//! ```
//!
//! A cloud (keyed) Account is refused before any Keychain read, naming
//! epic 4 story 18 (owner decision "No paid-key run before epic 4 story
//! 18", 2026-11-22). The writer's clock is set (`set_writer_clock`) so
//! "tested <date>" is deterministic.
//!
//! The project is a stream copy of `fixtures/projects/thinking-local` (its
//! seats name `local-ollama › qwen3.5:4b`, `local-lmstudio › gpt-oss-20b`
//! and `anthropic › claude-haiku-5-5`) plus a seat on `local-lmstudio ›
//! qwen3-8b` (in no capabilities file) and, where a test adds the keyless
//! Account `bench`, a seat on `bench › gpt-oss-20b`.
//!
//! Written before the verbs exist.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::RuntimeLayout;
use am_store::{ProbeRow, Reader};
use am_testkit::FakeSecretStore;

#[path = "support/key_names.rs"]
mod key_names;
#[path = "../../am-e2e/tests/trust/support/local_servers.rs"]
mod local_servers;

use key_names::{CANARIES, places_of, real_names, refuses_a_key};
use local_servers::*;

const DATE: &str = "2026-12-04";
const BENCH_URL: &str = "http://127.0.0.1:8080/v1";
const BENCH_9090: &str = "http://127.0.0.1:9090/v1";
const BENCH_CHAT: &str = "http://127.0.0.1:8080/v1/chat/completions";
const CLOUD_CANARY: &str = "canary-probe-cloud-7e1d-PRBC";
const ROUTER_CANARY: &str = "canary-probe-router-2b6f-PRBR";

// ---------------------------------------------------------------- helpers

fn writer_clock() {
    let at: jiff::Timestamp = format!("{DATE}T10:00:00Z").parse().unwrap();
    am_store::testing::set_writer_clock(Some(Box::new(move || at)));
    // The shown date is the day in the system zone; fix it to UTC so the
    // asserted date does not move with the machine's zone (this binary's
    // tests all read dates in UTC, so it is never cleared).
    am_app::runtime::testing::display_zone(Some("UTC"));
}

/// A copy of `thinking-local` under the HOME's folder, with the seat
/// `delta` on `local-lmstudio › qwen3-8b`, and `epsilon` on `bench ›
/// gpt-oss-20b` when `bench` is true.
fn project(home: &Home, bench: bool) -> PathBuf {
    let root = home.dir.path().join("projects").join("probe");
    am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
    seat(&root, "delta", "local-lmstudio", "qwen3-8b");
    if bench {
        seat(&root, "epsilon", "bench", "gpt-oss-20b");
    }
    root.canonicalize().unwrap()
}

fn seat(root: &Path, id: &str, account: &str, model: &str) {
    let name = format!("{}{}", id[..1].to_uppercase(), &id[1..]);
    std::fs::write(
        root.join("seats").join(format!("{id}.md")),
        format!(
            "---\nschema_version: 2\nname: {name}\nrole: Writer\nteam: core\ndescription: Answers on {model}.\nmodel:\n  account: {account}\n  model: {model}\n---\nAnswer in as few words as the question needs.\n"
        ),
    )
    .unwrap();
}

fn override_file(root: &Path) {
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(
        root.join("models/capabilities.yaml"),
        "schema_version: 2\nmodels:\n  - provider: lmstudio\n    model: gpt-oss-20b\n    tools: false\n    context_window: 65536\n",
    )
    .unwrap();
}

/// The project's runtime layout, once a command gave it an id.
fn layout(home: &Home, root: &Path) -> Option<RuntimeLayout> {
    let id = am_config::read_company(root).unwrap().project_id?;
    Some(home.places.base.project(&id))
}

/// The project database's latest probe rows (none without a database).
fn probes(home: &Home, root: &Path) -> Vec<ProbeRow> {
    let Some(l) = layout(home, root) else {
        return Vec::new();
    };
    if !l.state_db().exists() {
        return Vec::new();
    }
    Reader::open(&l.state_db())
        .unwrap()
        .latest_probes()
        .unwrap()
}

fn probe_of(home: &Home, root: &Path, account: &str, model: &str) -> Option<ProbeRow> {
    probes(home, root)
        .into_iter()
        .find(|p| p.account_id == account && p.model == model)
}

fn project_arg(root: &Path) -> String {
    root.to_string_lossy().into_owned()
}

async fn probe(
    home: &Home,
    keychain: &Arc<FakeSecretStore>,
    wire: &Arc<LocalWire>,
    root: &Path,
    account: &str,
    model: &str,
) -> Wired {
    let p = project_arg(root);
    on_wire(
        home,
        keychain,
        wire,
        &["probe", account, model, "--project", &p],
    )
    .await
}

async fn chips(home: &Home, keychain: &Arc<FakeSecretStore>, root: &Path) -> Wired {
    let p = project_arg(root);
    let w = on_wire(
        home,
        keychain,
        &LocalWire::new(),
        &["chips", "--project", &p],
    )
    .await;
    assert_eq!(w.code, 0, "chips: {}", w.all());
    assert!(w.hops.is_empty(), "chips sends nothing: {:?}", w.urls());
    assert!(w.calls.is_empty(), "chips reads no key: {:?}", w.calls);
    w
}

/// The chip lines under the `<account> › <model>` header of `chips`.
fn block(w: &Wired, account: &str, model: &str) -> Vec<String> {
    let header = format!("{account} › {model}");
    let lines: Vec<&str> = w.out.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim_end() == header)
        .unwrap_or_else(|| panic!("no block for {header}:\n{}", w.all()));
    lines[start + 1..]
        .iter()
        .take_while(|l| l.starts_with("  "))
        .map(|l| l.trim().to_string())
        .collect()
}

fn line<'a>(chips: &'a [String], label: &str) -> &'a str {
    chips
        .iter()
        .find(|l| l.starts_with(label))
        .unwrap_or_else(|| panic!("no {label} chip in {chips:?}"))
}

/// `text` as a JSON string (the tests' texts hold no control character).
fn json_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// One compatible stream chunk.
fn chunk(model: &str, delta: &str, finish: Option<&str>) -> String {
    let finish = finish.map_or("null".to_string(), |f| format!("\"{f}\""));
    format!(
        "data: {{\"id\":\"chatcmpl-probe\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{delta},\"finish_reason\":{finish}}}]}}\n\n"
    )
}

/// A compatible stream that calls `name` with `args` (a JSON text).
fn tool_sse(model: &str, name: &str, args: &str) -> String {
    let args = json_string(args);
    let mut s = chunk(
        model,
        &format!(
            "{{\"role\":\"assistant\",\"content\":null,\"tool_calls\":[{{\"index\":0,\"id\":\"call_probe_1\",\"type\":\"function\",\"function\":{{\"name\":\"{name}\",\"arguments\":\"\"}}}}]}}"
        ),
        None,
    );
    s.push_str(&chunk(
        model,
        &format!("{{\"tool_calls\":[{{\"index\":0,\"function\":{{\"arguments\":{args}}}}}]}}"),
        None,
    ));
    s.push_str(&chunk(model, "{}", Some("tool_calls")));
    s.push_str("data: [DONE]\n\n");
    s
}

/// A compatible stream that answers `text`.
fn text_sse(model: &str, text: &str) -> String {
    let content = json_string(text);
    let mut s = chunk(
        model,
        &format!("{{\"role\":\"assistant\",\"content\":{content}}}"),
        None,
    );
    s.push_str(&chunk(model, "{}", Some("stop")));
    s.push_str("data: [DONE]\n\n");
    s
}

fn sse_answer(body: &str) -> Answer {
    Answer::body(200, "text/event-stream", body.as_bytes())
}

const GOOD_JSON: &str = r#"{"colour":"blue","count":3}"#;
const PROSE: &str = "The total is five. PROSE-CANARY-41c2";

/// A compatible server that passes both calls for `model`.
fn passing(model: &str) -> Vec<Answer> {
    vec![
        sse_answer(&tool_sse(model, "report_total", r#"{"total":5}"#)),
        sse_answer(&text_sse(model, GOOD_JSON)),
    ]
}

fn audit_args(
    home: &Home,
    root: &Path,
    target: &str,
) -> Vec<std::collections::BTreeMap<String, String>> {
    let l = layout(home, root).expect("the project has an id");
    Reader::open(&l.state_db())
        .unwrap()
        .audit_args("capability.probed", target)
        .unwrap()
}

// ---------------------------------------------------------------- chips, known

/// Row "Known from shipped" and "Not in any file": before any probe,
/// `local-lmstudio › gpt-oss-20b` reads known from the shipped model list
/// with its window, and `local-lmstudio › qwen3-8b` not known; local Cost
/// is "Free (local)". `chips` sends nothing, reads no key and writes no
/// runtime folder.
#[tokio::test]
async fn chips_reads_known_from_the_shipped_list() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let before = home.tree();

    let w = chips(&home, &keychain, &root).await;

    let gpt = block(&w, "local-lmstudio", "gpt-oss-20b");
    assert_eq!(
        gpt,
        vec![
            "Tools ○ known (shipped model list)".to_string(),
            "Structured output ○ known (shipped model list)".to_string(),
            "Context 131,072 ○ known (shipped model list)".to_string(),
            "Cost Free (local)".to_string(),
            // Story 2.9: the four file chips follow 2.7's four (its plan:
            // "`chips` prints exactly eight lines per block").
            "Reads PDF no ○ known (shipped model list)".to_string(),
            "Reads images no ○ known (shipped model list)".to_string(),
            "Reads office files no ○ known (shipped model list)".to_string(),
            "Reads audio no ○ known (shipped model list)".to_string(),
        ],
        "{}",
        w.all()
    );
    let qwen = block(&w, "local-lmstudio", "qwen3-8b");
    assert_eq!(line(&qwen, "Tools"), "Tools not known");
    assert_eq!(
        line(&qwen, "Structured output"),
        "Structured output not known"
    );
    assert_eq!(line(&qwen, "Context"), "Context not known");
    assert_eq!(line(&qwen, "Cost"), "Cost Free (local)");
    // The company default and the first seat's model are listed too.
    block(&w, "local-ollama", "qwen3.5:4b");
    assert!(!w.out.contains("tested"), "{}", w.all());

    let after = home.tree();
    let added: Vec<_> = after
        .keys()
        .filter(|p| !before.contains_key(*p))
        .filter(|p| !p.to_string_lossy().contains("user.db"))
        .collect();
    assert!(
        added.iter().all(|p| !p.starts_with(home.places.base.dir())),
        "no runtime folder: {added:?}"
    );
}

/// Row "Override": `models/capabilities.yaml` sets `tools: false` and a
/// window; those chips change value and name the project file; Structured
/// output keeps the shipped value and source.
#[tokio::test]
async fn chips_take_a_project_override_field_by_field() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    override_file(&root);

    let w = chips(&home, &keychain, &root).await;

    let gpt = block(&w, "local-lmstudio", "gpt-oss-20b");
    assert_eq!(
        line(&gpt, "Tools"),
        "Tools no ○ known (models/capabilities.yaml)"
    );
    assert_eq!(
        line(&gpt, "Context"),
        "Context 65,536 ○ known (models/capabilities.yaml)"
    );
    assert_eq!(
        line(&gpt, "Structured output"),
        "Structured output ○ known (shipped model list)"
    );
}

// ---------------------------------------------------------------- probe, local

/// Row "Probe passes" (acceptance 2): a server that calls `report_total`
/// with schema-valid arguments and then answers schema-valid JSON. Exit 0,
/// both passed, exactly two chat calls with no credential and no Keychain
/// call, one row and one `capability.probed` audit entry; then `chips`
/// shows Tools and Structured output tested on the date for that Account
/// and model only (Context stays known, the other model untouched).
#[tokio::test]
async fn a_passing_probe_marks_that_pair_tested() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    wire.on_each(LMS_CHAT, passing("gpt-oss-20b"));

    let w = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 0, "{}", w.all());
    assert!(w.all().contains("Tool call passed"), "{}", w.all());
    assert!(w.all().contains("Schema output passed"), "{}", w.all());
    let chat: Vec<_> = w.hops.iter().filter(|h| h.url == LMS_CHAT).collect();
    assert_eq!(chat.len(), 2, "two calls: {:?}", w.urls());
    assert!(chat.iter().all(|h| !h.carries_a_credential()));
    assert!(w.calls.is_empty(), "no Keychain call: {:?}", w.calls);
    let first = String::from_utf8_lossy(&chat[0].body).to_string();
    assert!(
        first.contains("\"report_total\""),
        "one tool offered: {first}"
    );
    // One tool: the compatible API writes `"type":"function"` once per tool
    // (and `"function":` again for its body; plan change 5).
    assert_eq!(first.matches("\"type\":\"function\"").count(), 1, "{first}");
    let second = String::from_utf8_lossy(&chat[1].body).to_string();
    assert!(
        !second.contains("report_total"),
        "no tool on call 2: {second}"
    );

    let all = probes(&home, &root);
    assert_eq!(all.len(), 1, "{all:#?}");
    let row = &all[0];
    assert_eq!(
        (row.account_id.as_str(), row.model.as_str()),
        ("local-lmstudio", "gpt-oss-20b")
    );
    assert!(row.passed && row.tool_call_passed && row.schema_output_passed);
    assert!(row.probed_at.starts_with(DATE), "{}", row.probed_at);
    assert!(
        row.destination.contains("127.0.0.1:1234"),
        "{}",
        row.destination
    );
    let args = audit_args(&home, &root, "local-lmstudio › gpt-oss-20b");
    assert_eq!(args.len(), 1, "{args:?}");
    assert_eq!(args[0].get("passed").map(String::as_str), Some("true"));

    let c = chips(&home, &keychain, &root).await;
    let gpt = block(&c, "local-lmstudio", "gpt-oss-20b");
    assert_eq!(line(&gpt, "Tools"), format!("Tools ✓ tested {DATE}"));
    assert_eq!(
        line(&gpt, "Structured output"),
        format!("Structured output ✓ tested {DATE}")
    );
    assert_eq!(
        line(&gpt, "Context"),
        "Context 131,072 ○ known (shipped model list)"
    );
    assert_eq!(line(&gpt, "Cost"), "Cost Free (local)");
    let qwen = block(&c, "local-lmstudio", "qwen3-8b");
    assert_eq!(line(&qwen, "Tools"), "Tools not known", "another model");
    am_store::testing::set_writer_clock(None);
}

/// Row "Prose answer" (acceptance 3): text and no tool call. Exit 1, a
/// failed row whose words are the app's, "Tool call failed: the model
/// answered in prose." and that the chips stay known; the reply's text is
/// printed nowhere and stored nowhere; `chips` reads known.
#[tokio::test]
async fn a_prose_answer_is_a_failed_probe_and_chips_stay_known() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    wire.on_each(
        LMS_CHAT,
        vec![
            sse_answer(&text_sse("gpt-oss-20b", PROSE)),
            sse_answer(&text_sse("gpt-oss-20b", GOOD_JSON)),
        ],
    );

    let w = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(
        w.all()
            .contains("Tool call failed: the model answered in prose."),
        "{}",
        w.all()
    );
    assert!(w.all().contains("stay known"), "{}", w.all());
    assert!(
        !w.all().contains("PROSE-CANARY"),
        "no model text: {}",
        w.all()
    );
    let row = probe_of(&home, &root, "local-lmstudio", "gpt-oss-20b").expect("a row");
    assert!(!row.passed && !row.tool_call_passed && row.schema_output_passed);
    let why = row.why.clone().unwrap_or_default();
    assert!(why.contains("answered in prose"), "{why}");
    assert!(!why.contains("PROSE-CANARY"), "{why}");
    let tree = home.tree();
    assert!(
        tree.values()
            .all(|b| !String::from_utf8_lossy(b).contains("PROSE-CANARY")),
        "the reply is kept nowhere"
    );

    let c = chips(&home, &keychain, &root).await;
    let gpt = block(&c, "local-lmstudio", "gpt-oss-20b");
    assert_eq!(line(&gpt, "Tools"), "Tools ○ known (shipped model list)");
    assert_eq!(
        line(&gpt, "Structured output"),
        "Structured output ○ known (shipped model list)"
    );
    am_store::testing::set_writer_clock(None);
}

/// Row "Schema miss": the second reply is not JSON. Exit 1, stored failed
/// with schema words, the reply nowhere.
#[tokio::test]
async fn a_schema_miss_is_a_failed_probe() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    wire.on_each(
        LMS_CHAT,
        vec![
            sse_answer(&tool_sse("gpt-oss-20b", "report_total", r#"{"total":5}"#)),
            sse_answer(&text_sse("gpt-oss-20b", "colour blue SCHEMA-CANARY")),
        ],
    );

    let w = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(w.all().contains("Schema output failed"), "{}", w.all());
    assert!(!w.all().contains("SCHEMA-CANARY"), "{}", w.all());
    let row = probe_of(&home, &root, "local-lmstudio", "gpt-oss-20b").unwrap();
    assert!(row.tool_call_passed && !row.schema_output_passed && !row.passed);
    let why = row.why.unwrap_or_default();
    assert!(why.contains("not JSON"), "{why}");
    assert!(!why.contains("SCHEMA-CANARY"), "{why}");
    am_store::testing::set_writer_clock(None);
}

/// Row "Later failure": a pass, then a failed probe; the latest row wins,
/// so the chips are back to known.
#[tokio::test]
async fn a_later_failure_turns_tested_back_to_known() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    let mut answers = passing("gpt-oss-20b");
    answers.push(sse_answer(&text_sse("gpt-oss-20b", PROSE)));
    answers.push(sse_answer(&text_sse("gpt-oss-20b", GOOD_JSON)));
    wire.on_each(LMS_CHAT, answers);

    let first = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;
    assert_eq!(first.code, 0, "{}", first.all());
    let second = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;
    assert_eq!(second.code, 1, "{}", second.all());

    let c = chips(&home, &keychain, &root).await;
    let gpt = block(&c, "local-lmstudio", "gpt-oss-20b");
    assert_eq!(line(&gpt, "Tools"), "Tools ○ known (shipped model list)");
    assert!(!gpt.iter().any(|l| l.contains("tested")), "{gpt:?}");
    am_store::testing::set_writer_clock(None);
}

/// Row "Server down": no answer to judge, so nothing is stored; the words
/// say the local server is not answering, as `test` does. Exit 1.
#[tokio::test]
async fn a_server_that_is_down_stores_nothing() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);

    let w = probe(
        &home,
        &keychain,
        &LocalWire::new(),
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(w.err.contains("not answering"), "{}", w.all());
    assert!(probes(&home, &root).is_empty(), "nothing stored");
    assert!(w.calls.is_empty(), "{:?}", w.calls);
}

/// Review round 2 (low): a 429 (a rate limit, like a 408 timeout) is no
/// judgement of the model, so nothing is stored, exit 1.
#[tokio::test]
async fn an_http_429_stores_nothing() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    let mut answers = vec![Answer::body(
        429,
        "text/event-stream",
        tool_sse("gpt-oss-20b", "report_total", r#"{"total":5}"#).as_bytes(),
    )];
    answers.extend(passing("gpt-oss-20b"));
    wire.on_each(LMS_CHAT, answers);

    let w = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(w.err.contains("nothing was stored"), "{}", w.all());
    assert!(
        !w.all().contains("HTTP 429)"),
        "not a failed part: {}",
        w.all()
    );
    assert!(probes(&home, &root).is_empty(), "nothing stored");
}

/// Review round 2 (low): a hop the egress check blocks (a redirect off the
/// endpoint) is named in the words and written to the project's audit log
/// as `egress.blocked`; nothing is stored.
#[tokio::test]
async fn a_blocked_hop_reaches_the_projects_audit_log() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    let elsewhere = "http://127.0.0.1:9999/v1/chat/completions";
    wire.on(LMS_CHAT, Answer::redirect(307, elsewhere));
    wire.on_each(elsewhere, passing("gpt-oss-20b"));

    let w = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(
        !w.urls().iter().any(|u| u == elsewhere),
        "no hop off the endpoint: {:?}",
        w.urls()
    );
    assert!(w.err.contains("in the project's audit log"), "{}", w.all());
    assert!(probes(&home, &root).is_empty(), "nothing stored");
    let l = layout(&home, &root).expect("the project has an id");
    let mut export = Vec::new();
    Reader::open(&l.state_db())
        .unwrap()
        .export_audit_jsonl(&mut export)
        .unwrap();
    let export = String::from_utf8(export).unwrap();
    let blocks: Vec<&str> = export
        .lines()
        .filter(|e| e.contains(r#""action":"egress.blocked""#))
        .collect();
    assert_eq!(blocks.len(), 1, "{export}");
    assert!(blocks[0].contains(r#""port":"9999""#), "{}", blocks[0]);
}

/// Review round 2 (low): a window warning from call 1 is still said when
/// call 2 then gets no answer (the server went away); nothing is stored.
#[tokio::test]
async fn a_window_warning_is_said_when_a_later_call_fails() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(
        root.join("models/capabilities.yaml"),
        "schema_version: 2\nmodels:\n  - provider: ollama\n    model: qwen3.5:4b\n    context_window: 65536\n",
    )
    .unwrap();
    let wire = LocalWire::new();
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    wire.on(OLL_PS, Answer::fixture(OLL_PS_LOADED));
    wire.on_each(
        OLL_CHAT,
        vec![
            Answer::native_body(&tool_sse("qwen3.5:4b", "report_total", r#"{"total":5}"#)),
            Answer::refused(),
        ],
    );

    let w = probe(&home, &keychain, &wire, &root, "local-ollama", "qwen3.5:4b").await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(w.err.contains("not answering"), "{}", w.all());
    assert!(
        w.all().contains("models/capabilities.yaml says 65,536"),
        "the window warning is said: {}",
        w.all()
    );
    assert!(probes(&home, &root).is_empty(), "nothing stored");
}

/// Review round 2 (low, rule C7): a project waiting for a config fix is
/// refused before it is opened: no runtime folder, no marker, no id.
#[tokio::test]
async fn invalid_config_is_refused_before_the_project_is_opened() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    std::fs::write(
        root.join("seats/zeta.md"),
        "---\nschema_version: 2\nname: [Zeta\n---\nBroken.\n",
    )
    .unwrap();
    let wire = LocalWire::new();
    wire.on_each(LMS_CHAT, passing("gpt-oss-20b"));
    let before = home.tree();

    let w = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(w.err.contains("agentic validate"), "{}", w.all());
    assert!(w.hops.is_empty(), "nothing sent: {:?}", w.urls());
    assert_nothing_opened(&home, &before);
}

/// Every path added since `before`, but for the user store's files.
fn added(home: &Home, before: &std::collections::BTreeMap<PathBuf, Vec<u8>>) -> Vec<PathBuf> {
    home.tree()
        .into_iter()
        .filter(|(p, bytes)| before.get(p) != Some(bytes))
        .map(|(p, _)| p)
        .filter(|p| !p.to_string_lossy().contains("user.db"))
        .collect()
}

/// No runtime folder, no open marker and no project id written.
fn assert_nothing_opened(home: &Home, before: &std::collections::BTreeMap<PathBuf, Vec<u8>>) {
    let added = added(home, before);
    assert!(
        added.iter().all(|p| !p.starts_with(home.places.base.dir())),
        "no runtime folder: {added:?}"
    );
    assert!(
        added.iter().all(|p| p
            .file_name()
            .is_none_or(|n| n != am_domain::runtime::OPEN_MARKER && n != "company.yaml")),
        "no marker and no project id: {added:?}"
    );
}

/// Story 12.48 (DR-634): a key typed as the model is refused, whatever the
/// server would answer. Nothing is sent, and no byte of the key is in a file
/// (the database, its WAL and the log among them), the audit export or the
/// output. An ordinary probe first makes all of those.
#[tokio::test]
async fn a_key_typed_as_the_model_is_not_sent_and_not_stored() {
    am_app::logging::install_stderr();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    wire.on_each(LMS_CHAT, passing("qwen3.5:9b"));
    let id = "local-lmstudio";
    let w = probe(&home, &keychain, &wire, &root, id, "qwen3.5:9b").await;
    assert_eq!(w.code, 0, "{}", w.all());
    let layout = layout(&home, &root).unwrap();
    let log = layout.logs().join(am_app::logging::LOG_FILE);
    assert!(log.exists(), "the log is among the files");

    let mut kept = Vec::new();
    let mut said = Vec::new();
    for canary in CANARIES {
        for answers in [
            vec![Answer::json(400, "{}"), Answer::json(400, "{}")],
            passing(canary),
        ] {
            let wire = LocalWire::new();
            wire.on_each(LMS_CHAT, answers);
            let w = probe(&home, &keychain, &wire, &root, id, canary).await;
            assert_eq!(w.calls, Vec::<String>::new(), "no Keychain call");
            kept.push((
                canary,
                w.hops.len(),
                probes(&home, &root).len(),
                places_of(&home.tree(), Some(&layout.state_db()), canary),
            ));
            said.push((w.code, w.all(), canary));
        }
    }
    // Calls sent, models with a stored probe, and where the key stands.
    let none = |canary| (canary, 0, 1, Vec::<String>::new());
    let want: Vec<_> = CANARIES
        .into_iter()
        .flat_map(|canary| [none(canary), none(canary)])
        .collect();
    assert_eq!(kept, want);
    for (code, words, canary) in said {
        assert_eq!(code, 1, "{words}");
        refuses_a_key(&words, canary);
    }
}

/// Story 12.48: the refusal comes before the project is opened, so a folder
/// that was never opened stays so. The same for an Account added on this Mac.
#[tokio::test]
async fn a_key_typed_as_the_model_opens_no_project() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyless(&home, &keychain, "bench", BENCH_URL).await;
    let root = project(&home, true);
    let before = home.tree();
    for id in ["local-lmstudio", "local-ollama", "bench", "no-such"] {
        for canary in CANARIES {
            let wire = LocalWire::both_running();
            let w = probe(&home, &keychain, &wire, &root, id, canary).await;
            assert_eq!(w.code, 1, "{id}: {}", w.all());
            assert!(w.hops.is_empty(), "{id}: {:?}", w.urls());
            assert_nothing_opened(&home, &before);
            refuses_a_key(&w.all(), canary);
        }
    }
}

/// Story 12.48 (owner, 2027-01-01): every real model's name is still probed.
#[tokio::test]
async fn every_real_models_name_is_still_probed() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    for name in real_names() {
        let wire = LocalWire::new();
        wire.on_each(LMS_CHAT, passing(&name));
        let w = probe(&home, &keychain, &wire, &root, "local-lmstudio", &name).await;
        assert_eq!(w.code, 0, "{name}: {}", w.all());
        assert_eq!(w.hops.len(), 2, "{name}: {:?}", w.urls());
        let row = probe_of(&home, &root, "local-lmstudio", &name);
        assert!(row.is_some_and(|r| r.passed), "{name} is stored");
    }
}

/// Row "HTTP 4xx from server": the server refusing the tool call is a
/// failed probe in the app's words; its body is never shown or stored.
#[tokio::test]
async fn an_http_400_is_stored_failed_without_its_body() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    wire.on_each(
        LMS_CHAT,
        vec![
            Answer::json(
                400,
                r#"{"error":"BODY-CANARY-9d1e: this model does not support tools"}"#,
            ),
            sse_answer(&text_sse("gpt-oss-20b", GOOD_JSON)),
        ],
    );

    let w = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(
        w.all()
            .contains("the server refused the tool call (HTTP 400)"),
        "{}",
        w.all()
    );
    assert!(!w.all().contains("BODY-CANARY"), "{}", w.all());
    let row = probe_of(&home, &root, "local-lmstudio", "gpt-oss-20b").expect("a failed row");
    assert!(!row.passed && !row.tool_call_passed);
    let why = row.why.unwrap_or_default();
    assert!(why.contains("HTTP 400"), "{why}");
    assert!(!why.contains("BODY-CANARY"), "{why}");
    am_store::testing::set_writer_clock(None);
}

/// Row "Thinking cut": the output limit was spent thinking and no answer
/// came; stored failed with the thinking words, no thinking text.
#[tokio::test]
async fn a_thinking_cut_is_stored_failed_without_the_thinking() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    wire.on(LMS_CHAT, Answer::sse("ollama/chat_thinking_cut.sse"));

    let w = probe(
        &home,
        &keychain,
        &wire,
        &root,
        "local-lmstudio",
        "gpt-oss-20b",
    )
    .await;

    assert_eq!(w.code, 1, "{}", w.all());
    let row = probe_of(&home, &root, "local-lmstudio", "gpt-oss-20b").expect("a failed row");
    assert!(!row.passed);
    let why = row.why.unwrap_or_default();
    assert!(why.contains("thinking"), "{why}");
    assert!(!why.contains("Thinking Process"), "no thinking text: {why}");
    assert!(!w.all().contains("Thinking Process"), "{}", w.all());
    am_store::testing::set_writer_clock(None);
}

/// `local-ollama` goes through Ollama's native `/api/chat` with the
/// window am-engine checked (`num_ctx` set), two calls, no credential.
#[tokio::test]
async fn a_local_ollama_probe_goes_through_api_chat() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    wire.on(OLL_PS, Answer::fixture(OLL_PS_LOADED));
    wire.on_each(
        OLL_CHAT,
        vec![
            Answer::native_body(&tool_sse("qwen3.5:4b", "report_total", r#"{"total":5}"#)),
            Answer::native_body(&text_sse("qwen3.5:4b", GOOD_JSON)),
        ],
    );

    let w = probe(&home, &keychain, &wire, &root, "local-ollama", "qwen3.5:4b").await;

    assert_eq!(w.code, 0, "{}", w.all());
    let chat: Vec<_> = w.hops.iter().filter(|h| h.url == OLL_CHAT).collect();
    assert_eq!(chat.len(), 2, "{:?}", w.urls());
    assert!(
        !w.urls().iter().any(|u| u.ends_with("/v1/chat/completions")),
        "never the compatible API: {:?}",
        w.urls()
    );
    for hop in &chat {
        assert!(!hop.carries_a_credential());
        let body = String::from_utf8_lossy(&hop.body);
        assert!(
            body.contains("\"num_ctx\""),
            "the checked window is sent: {body}"
        );
    }
    let row = probe_of(&home, &root, "local-ollama", "qwen3.5:4b").expect("a row");
    assert!(row.passed);
    let c = chips(&home, &keychain, &root).await;
    let q = block(&c, "local-ollama", "qwen3.5:4b");
    assert_eq!(line(&q, "Tools"), format!("Tools ✓ tested {DATE}"));
    am_store::testing::set_writer_clock(None);
}

/// Owner, 2026-12-07: a `local-ollama` probe answered HTTP 500 also says
/// the model may not fit in memory; nothing is stored.
#[tokio::test]
async fn a_local_ollama_probe_answered_500_says_the_model_may_not_fit() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let wire = LocalWire::new();
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    wire.on(OLL_PS, Answer::fixture(OLL_PS_LOADED));
    wire.on(OLL_CHAT, Answer::json(500, "{}"));

    let w = probe(&home, &keychain, &wire, &root, "local-ollama", "qwen3.5:4b").await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(w.err.contains("HTTP 500"), "{}", w.all());
    assert!(
        w.err
            .contains("the model may not fit in this computer's memory; try a smaller model"),
        "{}",
        w.all()
    );
    assert!(probes(&home, &root).is_empty(), "nothing stored");
}

// ---------------------------------------------------------------- probe, keyless

/// A keyless loopback Account goes through Key use and the compatible
/// adapter, with no credential and no Keychain call; its pass marks only
/// `bench › gpt-oss-20b`, never `local-lmstudio › gpt-oss-20b` (row "Other
/// Account/model"). Row "Account changed": after `accounts change` moves
/// its address, the chips are no longer tested.
#[tokio::test]
async fn a_keyless_probe_passes_and_an_address_change_unmarks_it() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyless(&home, &keychain, "bench", BENCH_URL).await;
    let root = project(&home, true);
    let wire = LocalWire::new();
    wire.on_each(BENCH_CHAT, passing("gpt-oss-20b"));

    let w = probe(&home, &keychain, &wire, &root, "bench", "gpt-oss-20b").await;

    assert_eq!(w.code, 0, "{}", w.all());
    let chat: Vec<_> = w.hops.iter().filter(|h| h.url == BENCH_CHAT).collect();
    assert_eq!(chat.len(), 2, "{:?}", w.urls());
    assert!(chat.iter().all(|h| !h.carries_a_credential()));
    assert!(w.calls.is_empty(), "no Keychain call: {:?}", w.calls);
    let row = probe_of(&home, &root, "bench", "gpt-oss-20b").expect("a row");
    assert!(row.passed);
    assert!(
        row.destination.contains("127.0.0.1:8080"),
        "{}",
        row.destination
    );

    let c = chips(&home, &keychain, &root).await;
    let bench = block(&c, "bench", "gpt-oss-20b");
    assert_eq!(line(&bench, "Tools"), format!("Tools ✓ tested {DATE}"));
    assert_eq!(line(&bench, "Cost"), "Cost Free (local)");
    let lms = block(&c, "local-lmstudio", "gpt-oss-20b");
    assert_eq!(
        line(&lms, "Tools"),
        "Tools ○ known (shipped model list)",
        "another Account, same model"
    );

    let (code, words) = typed(
        &home,
        &keychain,
        &["bench", "yes"],
        &["change", "bench", "--base-url", BENCH_9090],
    )
    .await;
    assert_eq!(code, 0, "setup: change bench: {words}");

    let c = chips(&home, &keychain, &root).await;
    let bench = block(&c, "bench", "gpt-oss-20b");
    assert!(
        !bench.iter().any(|l| l.contains("tested")),
        "a probe at the old address is not this Account's: {bench:?}"
    );
    am_store::testing::set_writer_clock(None);
}

/// A keyless entry written by hand (no confirmation record) is refused by
/// Key use, as `test` refuses it: nothing sent, nothing stored.
#[tokio::test]
async fn an_unconfirmed_keyless_account_is_refused_by_key_use() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let dir = home.places.user.dir();
    std::fs::create_dir_all(dir).unwrap();
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    std::fs::write(
        home.places.user.accounts_file(),
        format!(
            "schema_version: 2\naccounts:\n  - id: bench\n    provider: openai-compatible\n    base_url: {BENCH_URL}\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(
        home.places.user.accounts_file(),
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    let root = project(&home, true);
    let wire = LocalWire::new();
    wire.on_each(BENCH_CHAT, passing("gpt-oss-20b"));

    let w = probe(&home, &keychain, &wire, &root, "bench", "gpt-oss-20b").await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(w.hops.is_empty(), "nothing sent: {:?}", w.urls());
    assert!(probes(&home, &root).is_empty());
}

// ---------------------------------------------------------------- probe, refused

/// Row "Cloud Account" (acceptance 4): a keyed Anthropic Account and a
/// keyed remote compatible Account are refused, with no Keychain call, no
/// request and no row. Story 4.18d: no longer for good, but because no
/// person approved where they send this project's calls (the project has
/// never been opened on this Mac); `probe_cloud.rs` pins the probe that
/// goes through.
#[tokio::test]
async fn a_cloud_account_is_refused_before_any_keychain_read() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "cloud", "anthropic", None, CLOUD_CANARY).await;
    add_keyed(
        &home,
        &keychain,
        "router",
        "openai-compatible",
        Some("https://models.example/v1"),
        ROUTER_CANARY,
    )
    .await;
    let root = project(&home, false);

    for (account, model) in [("cloud", "claude-haiku-5-5"), ("router", "some-model")] {
        let w = probe(&home, &keychain, &LocalWire::new(), &root, account, model).await;
        assert_eq!(w.code, 1, "{account}: {}", w.all());
        assert!(w.err.contains("has not approved"), "{account}: {}", w.all());
        assert!(
            w.calls.is_empty(),
            "{account}: no Keychain call: {:?}",
            w.calls
        );
        assert!(w.hops.is_empty(), "{account}: nothing sent: {:?}", w.urls());
        assert!(w.lookups.is_empty(), "{account}: {:?}", w.lookups);
        assert!(!w.all().contains(CLOUD_CANARY) && !w.all().contains(ROUTER_CANARY));
    }
    assert!(probes(&home, &root).is_empty(), "nothing stored");
}

/// Row "Unknown Account": refused as `test` refuses it, exit 1, nothing
/// sent or stored.
#[tokio::test]
async fn an_unknown_account_is_refused() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);

    let w = probe(&home, &keychain, &LocalWire::new(), &root, "nosuch", "m").await;

    assert_eq!(w.code, 1, "{}", w.all());
    // Story 4.49: the id may be a key, so it is not repeated.
    assert!(
        w.err.contains("no Account with the id given"),
        "{}",
        w.all()
    );
    assert!(!w.all().contains("nosuch"), "{}", w.all());
    assert!(w.hops.is_empty() && w.calls.is_empty());
    assert!(probes(&home, &root).is_empty());
}

/// Review round 2 (low, rule C7): the cloud, unknown-Account and own-port
/// refusals come before the project is opened, so they leave no runtime
/// folder, no marker and no project id.
#[tokio::test]
async fn refusals_leave_no_runtime_folder() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "cloud", "anthropic", None, CLOUD_CANARY).await;
    let root = project(&home, false);
    am_app::runtime::record_serving(&home.places.app_data, 1234).unwrap();
    let before = home.tree();

    for (account, model, words) in [
        ("cloud", "claude-haiku-5-5", "has not approved"),
        ("nosuch", "m", "no Account with the id given"),
        (
            "local-lmstudio",
            "gpt-oss-20b",
            "the app's own server is listening on port 1234",
        ),
    ] {
        let w = probe(&home, &keychain, &LocalWire::new(), &root, account, model).await;
        assert_eq!(w.code, 1, "{account}: {}", w.all());
        assert!(w.err.contains(words), "{account}: {}", w.all());
        assert!(w.hops.is_empty(), "{account}: {:?}", w.urls());
        assert_nothing_opened(&home, &before);
    }
    am_app::runtime::clear_serving(&home.places.app_data);
}

/// Row "Bad usage": exit 2 with the usage, nothing sent; `--project`
/// stays refused on the other verbs.
#[tokio::test]
async fn bad_usage_exits_2() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home, false);
    let p = project_arg(&root);

    for args in [
        vec!["probe"],
        vec!["probe", "local-lmstudio"],
        vec![
            "probe",
            "local-lmstudio",
            "gpt-oss-20b",
            "extra",
            "--project",
            &p,
        ],
        vec!["probe", "local-lmstudio", "gpt-oss-20b", "--project"],
        vec!["probe", "local-lmstudio", "gpt-oss-20b", "--model", "x"],
        vec!["chips", "extra", "--project", &p],
        vec!["chips", "--project"],
        vec!["chips", "--show-thinking", "--project", &p],
        vec!["list", "--project", &p],
        vec!["test", "local-lmstudio", "--project", &p],
    ] {
        let w = on_wire(&home, &keychain, &LocalWire::new(), &args).await;
        assert_eq!(w.code, 2, "{args:?}: {}", w.all());
        assert!(w.hops.is_empty(), "{args:?}: {:?}", w.urls());
    }
    // The usage names the two new verbs.
    let w = on_wire(&home, &keychain, &LocalWire::new(), &["probe"]).await;
    assert!(
        w.err.contains("accounts probe <account> <model>"),
        "{}",
        w.all()
    );
    assert!(w.err.contains("accounts chips"), "{}", w.all());
    assert!(probes(&home, &root).is_empty());
}
