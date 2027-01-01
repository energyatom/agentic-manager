//! Story 2.4 (R2, AD-31, AD-12, AD-15; owner answers Q1-Q5, 2026-11-25;
//! owner change, 2026-11-29): LM Studio and Ollama appear on their own.
//! One test per row of the story's I/O & Edge-Case Matrix that runs through
//! `agentic accounts` (rows 1, 2, 4, 5, 7 to 16, 18 and 19), and row 3's
//! guard on `agentic validate`.
//!
//! - `list` shows the reserved local Accounts first, each badged On this
//!   Mac, `healthy` with its models and each loaded context window, or
//!   `unhealthy` with the reason. The user's Accounts follow, as before.
//!   It exits 0 whatever the local health.
//! - `test local-lmstudio|local-ollama [--model M]` streams one reply
//!   through the compatible adapter, with no credential and no Keychain
//!   call. Without `--model`, it uses the server's one loaded model.
//! - Everything a local port sends is untrusted: bounded, escaped and never
//!   kept. `test`'s error words stay on one line (DR-194).
//!
//! The commands run in process through `am_app::cli::accounts`. Each runs
//! on a real `am_net::NetEgress` built with `with_seams` over the directory
//! the command builds, with am-e2e's `local_servers` fakes: a scripted
//! transport for the two ports (a port with nothing scripted refuses the
//! connection), a resolver that answers no name, and a Keychain that
//! records every call. Each test has its own temporary HOME. Fixtures:
//! `fixtures/http/lmstudio/` was built from LM Studio's documented API
//! (DR-216); `fixtures/http/ollama/` was trimmed from the owner's capture
//! (Q5). No network, no socket, no real server, no key.
//!
//! Decisions these tests make (tester, 2026-11-29; the plan leaves words,
//! layout and test structure to the build):
//!
//! - A local row's first line is `<id>  <LM Studio|Ollama>  127.0.0.1:<port>
//!   On this Mac · healthy`, or `… On this Mac · unhealthy: <why>`.
//!   Everything else about the Account (model lines, counts, the no-model
//!   sentences) is on lines indented under it.
//! - A model line names the id, then `loaded · context <n>` (with the
//!   ceiling when the server gives one), `loaded · context not reported`,
//!   `loaded twice · contexts <a> and <b>`, or `not loaded`.
//! - Counts: `and 1 embedding model, not used for chat`; `and <n> more`
//!   past the 100 shown; `<n> not shown` for dropped ids.
//! - A stopped server reads `unhealthy: not answering (connection
//!   refused)`, plus what to start: `LM Studio's server on port 1234`, or
//!   `start Ollama`.
//! - A block `list` meets is printed, saying it is not in the audit log
//!   (`list` opens no store, as `test` does).
//! - `list` builds one egress client, over a directory that answers the two
//!   reserved Accounts only, with the app's own ports. It makes no Keychain
//!   call for a reserved Account. Row 6's "the recording store sees no
//!   call" reads as no call for discovery: the user rows still read their
//!   masked key, as today.
//! - A reserved `test`'s answered line holds `answered from
//!   http://127.0.0.1:<port>/v1 (model <m>` and `it is a local Account, so
//!   no credential was sent`.
//!
//! Written before the change.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use am_domain::SecretStore;
use am_testkit::FakeSecretStore;

#[path = "../../am-e2e/tests/trust/support/local_servers.rs"]
mod local_servers;

use local_servers::*;

/// The keyed Anthropic Account `cloud` of row 1.
const CLOUD_CANARY: &str = "canary-local-cloud-4d2a-CLWD";
/// What a Keychain entry under a reserved id would hold (never read).
const LMS_LEFTOVER: &str = "canary-local-lmstudio-8e1f-LMSX";
const OLL_LEFTOVER: &str = "canary-local-ollama-3c9b-OLLX";
/// Text a squatter puts in a body: never shown.
const MARKER: &str = "squatter-marker-5b8e";

/// Today's `list` lines of row 1's user Accounts.
const CLOUD_LINE: &str = "cloud  anthropic  api.anthropic.com  ••••••••CLWD";
const LLAMA_LINE: &str =
    "llama  openai-compatible  127.0.0.1:8080  keyless (no key; its calls carry no credential)";

const LMS_HEALTHY: &str = "local-lmstudio  LM Studio  127.0.0.1:1234  On this Mac · healthy";
const OLL_HEALTHY: &str = "local-ollama  Ollama  127.0.0.1:11434  On this Mac · healthy";
const LMS_UNHEALTHY: &str = "local-lmstudio  LM Studio  127.0.0.1:1234  On this Mac · unhealthy: ";
const OLL_UNHEALTHY: &str = "local-ollama  Ollama  127.0.0.1:11434  On this Mac · unhealthy: ";

const LMS_NO_MODEL: &str = "LM Studio is running, but no model is loaded. Load one in LM Studio, then run `agentic accounts list` again";
const OLL_NO_MODEL: &str = "Ollama is running, but no model is pulled. Run `ollama pull <model>`, then run `agentic accounts list` again";

// ---------------------------------------------------------------- helpers

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Writes the user Accounts file by hand, owner-only, with no History.
fn write_user_file(home: &Home, text: &str) {
    let dir = home.places.user.dir();
    std::fs::create_dir_all(dir).unwrap();
    set_mode(dir, 0o700);
    std::fs::write(home.places.user.accounts_file(), text).unwrap();
    set_mode(&home.places.user.accounts_file(), 0o600);
}

/// The model line of `id` in a row: indented, starting with the id.
fn model_line(row: &[String], id: &str) -> String {
    row.iter()
        .skip(1)
        .find(|l| l.starts_with(' ') && l.trim_start().starts_with(&format!("{id}  ")))
        .unwrap_or_else(|| panic!("no model line for {id}:\n{}", row.join("\n")))
        .clone()
}

/// The files added, removed or changed between two snapshots of the tree,
/// but SQLite's `-wal` and `-shm` files, which a read-only open touches
/// (the user store's content is compared through a reader instead).
fn changed(
    before: &std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
    after: &std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
) -> Vec<String> {
    let mut paths: Vec<String> = before
        .keys()
        .chain(after.keys())
        .filter(|p| before.get(*p) != after.get(*p))
        .filter(|p| {
            let name = p.to_string_lossy();
            !name.ends_with("-wal") && !name.ends_with("-shm")
        })
        .map(|p| p.display().to_string())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Every Keychain call naming a reserved local Account.
fn reserved_calls(calls: &[String]) -> Vec<String> {
    calls
        .iter()
        .filter(|c| c.ends_with(":local-lmstudio") || c.ends_with(":local-ollama"))
        .cloned()
        .collect()
}

/// The hops, sorted, as `METHOD url`.
fn sorted_hops(ran: &Wired) -> Vec<String> {
    let mut hops: Vec<String> = ran.hops.iter().map(SeenHop::line).collect();
    hops.sort();
    hops
}

/// Story 4.20, review round 2: a `local-ollama` test call: its window read
/// (the pulled and the loaded models), then the call, sorted.
fn ollama_hops() -> Vec<String> {
    let mut hops = vec![get(OLL_TAGS), get(OLL_PS), post(OLL_CHAT)];
    hops.sort();
    hops
}

fn get(url: &str) -> String {
    format!("Get {url}")
}

fn post(url: &str) -> String {
    format!("Post {url}")
}

/// An LM Studio `llm` entry as JSON text: `key` is a JSON value as text, and
/// each loaded window is one too.
fn lm_entry(key: &str, contexts: &[&str], max: &str) -> String {
    let instances = contexts
        .iter()
        .map(|c| format!(r#"{{"id":"instance","config":{{"context_length":{c}}}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"type":"llm","publisher":"example","key":{key},"display_name":"Example","loaded_instances":[{instances}],"max_context_length":{max},"format":"gguf","capabilities":{{"vision":false,"trained_for_tool_use":true}}}}"#
    )
}

fn models_body(entries: &[String]) -> String {
    format!(r#"{{"models":[{}]}}"#, entries.join(","))
}

/// A JSON string value as text.
fn quoted(id: &str) -> String {
    format!("\"{id}\"")
}

/// Row 8's LM Studio answer: 150 entries, 3 of them with ids that are not
/// shown (an escape sequence, a newline forging a line, 201 characters);
/// the first loaded twice, the second loaded with a window of 0.
fn row_8_lm_studio() -> String {
    let mut entries: Vec<String> = (0..147)
        .map(|n| match n {
            0 => lm_entry(&quoted("example/model-000"), &["32768", "8192"], "131072"),
            1 => lm_entry(&quoted("example/model-001"), &["0"], "null"),
            n => lm_entry(&quoted(&format!("example/model-{n:03}")), &[], "4096"),
        })
        .collect();
    entries.insert(50, lm_entry(r#""esc\u001b[2Kid""#, &[], "4096"));
    entries.insert(120, lm_entry(r#""two\nagentic: forged line""#, &[], "4096"));
    entries.push(lm_entry(&quoted(&"a".repeat(201)), &[], "4096"));
    models_body(&entries)
}

/// A body over 1 MiB, in 64 KiB chunks.
fn over_1_mib() -> Answer {
    let mut chunks = vec![b"{\"models\":[".to_vec()];
    chunks.extend((0..17).map(|_| vec![b' '; 64 * 1024]));
    Answer::chunks(chunks)
}

/// The user lines of `list` (not a local row and not indented under one).
fn user_lines(ran: &Wired) -> Vec<String> {
    ran.out
        .lines()
        .filter(|l| !l.starts_with(' '))
        .filter(|l| {
            let first = l.split_whitespace().next();
            first != Some("local-lmstudio") && first != Some("local-ollama")
        })
        .map(str::to_string)
        .collect()
}

/// The line index of the row starting with `id`.
fn at(ran: &Wired, id: &str) -> usize {
    ran.out
        .lines()
        .position(|l| l.split_whitespace().next() == Some(id))
        .unwrap_or_else(|| panic!("no row for {id}:\n{}", ran.all()))
}

/// The directory of `list`'s one client answers the two reserved Accounts
/// and nothing else.
fn assert_local_only(ran: &Wired) {
    assert_eq!(
        ran.directories.len(),
        1,
        "one egress client for discovery: {}",
        ran.all()
    );
    let directory = &ran.directories[0];
    for id in ["local-lmstudio", "local-ollama"] {
        assert_eq!(
            directory.account_endpoint(id),
            am_domain::net::reserved_local_account(id),
            "{id}"
        );
    }
    for id in ["cloud", "llama", "router", "anthropic"] {
        assert_eq!(directory.account_endpoint(id), None, "{id} is not answered");
    }
    assert!(directory.seat_hosts("s1").is_none(), "no seat");
    assert!(directory.mcp_endpoint("notes").is_none(), "no MCP server");
}

// ------------------------------------------------------------------- list

/// Row 1 (the ticket): both servers running. The local rows come first,
/// healthy and badged On this Mac, with each chat model and its loaded
/// window, the embedding model counted apart; then the user's Accounts as
/// today. Exit 0; only discovery's GETs; no Keychain call for discovery.
#[tokio::test]
async fn list_shows_both_local_accounts_healthy_on_this_mac_with_models_and_context() {
    let home = home();
    let keychain = FakeSecretStore::new();
    row_1_accounts(&home, &keychain, CLOUD_CANARY).await;
    let wire = LocalWire::both_running();

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        user_lines(&ran),
        [CLOUD_LINE, LLAMA_LINE],
        "the user's Accounts as today: {}",
        ran.all()
    );
    assert!(!ran.all().contains(CLOUD_CANARY), "{}", ran.all());

    let lms = ran.row("local-lmstudio");
    assert_eq!(lms[0], LMS_HEALTHY, "{}", ran.all());
    let gemma = model_line(&lms, "google/gemma-4-e4b");
    assert!(gemma.contains("loaded · context 32768"), "{gemma}");
    assert!(gemma.contains("131072"), "its ceiling: {gemma}");
    let qwen = model_line(&lms, "qwen/qwen3.5-9b");
    assert!(qwen.contains("not loaded"), "{qwen}");
    assert!(!qwen.contains("loaded ·"), "{qwen}");
    let lms_text = lms.join("\n");
    assert!(
        lms_text.contains("and 1 embedding model, not used for chat"),
        "{lms_text}"
    );
    assert!(
        !lms_text.contains("text-embedding-bge-small-en-v1.5"),
        "the embedding model is counted, not listed: {lms_text}"
    );
    assert!(!lms_text.contains(LMS_NO_MODEL), "{lms_text}");

    let oll = ran.row("local-ollama");
    assert_eq!(oll[0], OLL_HEALTHY, "{}", ran.all());
    let loaded = model_line(&oll, "qwen3.5:4b");
    assert!(loaded.contains("loaded · context 32768"), "{loaded}");
    let pulled = model_line(&oll, "qwen3.8:27b");
    assert!(pulled.contains("not loaded"), "{pulled}");

    assert!(at(&ran, "local-lmstudio") < at(&ran, "local-ollama"));
    assert!(
        at(&ran, "local-ollama") < at(&ran, "cloud"),
        "local rows first"
    );
    assert!(at(&ran, "cloud") < at(&ran, "llama"));

    assert_eq!(
        sorted_hops(&ran),
        [get(OLL_PS), get(OLL_TAGS), get(LMS_MODELS)],
        "only discovery's three GETs"
    );
    assert!(ran.lookups.is_empty(), "{:?}", ran.lookups);
    assert!(
        reserved_calls(&ran.calls).is_empty(),
        "no Keychain call for a reserved Account: {:?}",
        ran.calls
    );
    assert_local_only(&ran);
}

/// Row 2 (the ticket): both servers stopped. Each local row reads
/// unhealthy, not answering (connection refused), and says what to start;
/// the user's rows are as today; exit 0; Ollama's second GET is not sent.
#[tokio::test]
async fn list_shows_both_local_accounts_unhealthy_when_stopped_and_exits_0() {
    let home = home();
    let keychain = FakeSecretStore::new();
    row_1_accounts(&home, &keychain, CLOUD_CANARY).await;
    let wire = LocalWire::new();

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "exit 0 with both stopped: {}", ran.all());
    assert_eq!(user_lines(&ran), [CLOUD_LINE, LLAMA_LINE], "{}", ran.all());

    let lms = ran.row("local-lmstudio").join("\n");
    assert!(
        lms.starts_with(&format!("{LMS_UNHEALTHY}not answering")),
        "{lms}"
    );
    assert!(lms.to_lowercase().contains("connection refused"), "{lms}");
    assert!(
        lms.contains("LM Studio's server on port 1234"),
        "says what to start: {lms}"
    );
    let oll = ran.row("local-ollama").join("\n");
    assert!(
        oll.starts_with(&format!("{OLL_UNHEALTHY}not answering")),
        "{oll}"
    );
    assert!(oll.to_lowercase().contains("connection refused"), "{oll}");
    assert!(oll.contains("start Ollama"), "says what to start: {oll}");

    assert_eq!(
        sorted_hops(&ran),
        [get(OLL_TAGS), get(LMS_MODELS)],
        "no /api/ps when /api/tags did not answer"
    );
    assert!(reserved_calls(&ran.calls).is_empty(), "{:?}", ran.calls);
}

/// Rows 4 and 5: LM Studio running with no model loaded says so in
/// EXPERIENCE.md's words, with each downloaded model not loaded. Ollama
/// with its models pulled and none loaded lists each as not loaded (it
/// loads one on its first call). With none pulled it says so, and
/// `/api/ps` is not sent.
#[tokio::test]
async fn list_names_the_no_model_states_of_lm_studio_and_ollama() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on(LMS_MODELS, Answer::fixture(LMS_NONE_LOADED));
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    wire.on(OLL_PS, Answer::fixture(OLL_PS_EMPTY));

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms = ran.row("local-lmstudio");
    assert_eq!(lms[0], LMS_HEALTHY, "{}", ran.all());
    assert!(lms.join("\n").contains(LMS_NO_MODEL), "{}", lms.join("\n"));
    for id in ["google/gemma-4-e4b", "qwen/qwen3.5-9b"] {
        let line = model_line(&lms, id);
        assert!(line.contains("not loaded"), "{line}");
    }
    let oll = ran.row("local-ollama");
    assert_eq!(oll[0], OLL_HEALTHY, "{}", ran.all());
    for id in ["qwen3.5:4b", "qwen3.8:27b"] {
        let line = model_line(&oll, id);
        assert!(line.contains("not loaded"), "{line}");
    }
    assert!(!oll.join("\n").contains(OLL_NO_MODEL), "{}", oll.join("\n"));

    let wire = LocalWire::new();
    wire.on(LMS_MODELS, Answer::fixture(LMS_LOADED));
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_EMPTY));
    wire.on(OLL_PS, Answer::fixture(OLL_PS_LOADED));

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let oll = ran.row("local-ollama");
    assert_eq!(oll[0], OLL_HEALTHY, "{}", ran.all());
    assert!(oll.join("\n").contains(OLL_NO_MODEL), "{}", oll.join("\n"));
    assert!(
        !ran.urls().iter().any(|u| u == OLL_PS),
        "no /api/ps with nothing pulled: {:?}",
        ran.urls()
    );
}

/// Row 7 (Q4): a port that answers, but not as the server's model list
/// (404, 401 or 403, HTML, another shape), is unhealthy in words naming the
/// address and the status. For 401 or 403 the words say that the local
/// Accounts send no credential. Nothing of the body is shown; exit 0.
#[tokio::test]
async fn list_says_what_answers_on_a_local_port_when_it_is_not_the_server() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on(
        LMS_MODELS,
        Answer::json(404, &format!("Unexpected endpoint or method. {MARKER}")),
    );
    wire.on(
        OLL_TAGS,
        Answer::json(401, &format!("{{\"error\":\"{MARKER}\"}}")),
    );

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms = ran.row("local-lmstudio").join("\n");
    assert!(
        lms.starts_with(&format!(
            "{LMS_UNHEALTHY}something answers on 127.0.0.1:1234, but not as LM Studio's model list (HTTP 404)"
        )),
        "{lms}"
    );
    let oll = ran.row("local-ollama").join("\n");
    assert!(
        oll.starts_with(&format!(
            "{OLL_UNHEALTHY}something answers on 127.0.0.1:11434, but not as Ollama's model list (HTTP 401)"
        )),
        "{oll}"
    );
    assert!(
        oll.contains("token") && oll.contains("send no credential"),
        "a token is asked for, and none is sent: {oll}"
    );
    assert!(!ran.all().contains(MARKER), "no body shown: {}", ran.all());

    let wire = LocalWire::new();
    wire.on(
        LMS_MODELS,
        Answer::body(
            200,
            "text/html",
            format!("<html>{MARKER}</html>").as_bytes(),
        ),
    );
    wire.on(
        OLL_TAGS,
        Answer::json(
            200,
            &format!("{{\"object\":\"list\",\"data\":[{{\"id\":\"{MARKER}\"}}]}}"),
        ),
    );

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms = ran.row("local-lmstudio").join("\n");
    assert!(
        lms.starts_with(&format!(
            "{LMS_UNHEALTHY}something answers on 127.0.0.1:1234, but not as LM Studio's model list"
        )),
        "{lms}"
    );
    let oll = ran.row("local-ollama").join("\n");
    assert!(
        oll.starts_with(&format!(
            "{OLL_UNHEALTHY}something answers on 127.0.0.1:11434, but not as Ollama's model list"
        )),
        "{oll}"
    );
    assert!(!ran.all().contains(MARKER), "no body shown: {}", ran.all());
}

/// Row 8 (Q4): 100 models shown and the rest counted, bad ids dropped and
/// counted, bad windows not reported, a body over 1 MiB cut; no hidden
/// character or forged line from a server reaches the terminal; exit 0.
#[tokio::test]
async fn list_bounds_and_escapes_what_a_local_port_answers() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on(LMS_MODELS, Answer::json(200, &row_8_lm_studio()));
    wire.on(OLL_TAGS, over_1_mib());
    wire.on(OLL_PS, Answer::fixture(OLL_PS_LOADED));

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms = ran.row("local-lmstudio");
    assert_eq!(lms[0], LMS_HEALTHY, "{}", ran.all());
    let shown = lms
        .iter()
        .filter(|l| l.trim_start().starts_with("example/model-"))
        .count();
    assert_eq!(shown, 100, "100 models shown");
    model_line(&lms, "example/model-099");
    assert!(
        !lms.iter().any(|l| l.contains("example/model-100")),
        "the 101st good model is not shown"
    );
    let text = lms.join("\n");
    assert!(text.contains("and 47 more"), "{text}");
    assert!(
        text.contains("3 not shown"),
        "the dropped ids, counted: {text}"
    );
    let twice = model_line(&lms, "example/model-000");
    assert!(
        twice.contains("loaded twice") && twice.contains("32768 and 8192"),
        "{twice}"
    );
    let zero = model_line(&lms, "example/model-001");
    assert!(zero.contains("context not reported"), "{zero}");

    let oll = ran.row("local-ollama").join("\n");
    assert!(
        oll.starts_with(&format!("{OLL_UNHEALTHY}its answer is over 1 MiB")),
        "{oll}"
    );
    assert!(!ran.urls().iter().any(|u| u == OLL_PS), "{:?}", ran.urls());

    let all = ran.all();
    assert_eq!(
        am_domain::text::escape_hidden(&all).1,
        0,
        "no hidden character reaches the terminal: {all:?}"
    );
    assert!(
        !all.contains("forged"),
        "a dropped id is never shown: {all}"
    );
    assert!(
        !all.lines().any(|l| l.starts_with("agentic: forged")),
        "{all}"
    );
    assert!(!all.contains(&"a".repeat(201)), "{all}");
}

/// Rows 9 and 10: while a running `agentic serve` records port 1234, LM
/// Studio's row names the app's own server and no hop goes to 1234 (Ollama
/// is probed as usual). A redirect off LM Studio's endpoint (another port,
/// another host) or onto LM Studio's port from Ollama is refused by am-net's
/// pinned rule and named. Each block is printed, not audited. No name is
/// looked up.
#[tokio::test]
async fn list_names_the_apps_own_port_and_a_refused_redirect() {
    let home = home();
    let keychain = FakeSecretStore::new();
    am_app::runtime::record_serving(&home.places.app_data, 1234).unwrap();
    let wire = LocalWire::both_running();

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    am_app::runtime::clear_serving(&home.places.app_data);
    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms = ran.row("local-lmstudio").join("\n");
    assert!(
        lms.starts_with(&format!(
            "{LMS_UNHEALTHY}the app's own server is listening on port 1234"
        )),
        "{lms}"
    );
    assert!(
        !ran.hops.iter().any(|h| h.addr.port() == 1234),
        "no hop to the app's own port: {:?}",
        ran.urls()
    );
    assert!(
        ran.all().contains("not in the audit log"),
        "the block is printed, not audited: {}",
        ran.all()
    );
    assert_eq!(ran.row("local-ollama")[0], OLL_HEALTHY, "{}", ran.all());
    assert_eq!(ran.directories.len(), 1, "{}", ran.all());
    assert!(
        ran.directories[0].own_ports().contains(&1234),
        "the directory holds the app's own ports"
    );

    for (location, named) in [
        ("http://127.0.0.1:9999/", "127.0.0.1:9999"),
        (
            "https://elsewhere.example/api/v1/models",
            "elsewhere.example",
        ),
    ] {
        let wire = LocalWire::both_running();
        wire.on(LMS_MODELS, Answer::redirect(302, location));
        wire.on(location, Answer::fixture(LMS_LOADED));

        let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

        assert_eq!(ran.code, 0, "{location}: {}", ran.all());
        let lms = ran.row("local-lmstudio").join("\n");
        assert!(lms.starts_with(LMS_UNHEALTHY), "{location}: {lms}");
        assert!(lms.contains(named), "{location}: names the block: {lms}");
        assert!(
            ran.all().contains("not in the audit log"),
            "{location}: {}",
            ran.all()
        );
        assert_eq!(
            ran.hops.iter().filter(|h| h.addr.port() == 1234).count(),
            1,
            "{location}: one hop to LM Studio, and none off it: {:?}",
            ran.urls()
        );
        assert!(
            ran.hops
                .iter()
                .all(|h| [1234, 11434].contains(&h.addr.port())),
            "{location}: {:?}",
            ran.urls()
        );
        assert!(ran.lookups.is_empty(), "{location}: {:?}", ran.lookups);
        assert_eq!(ran.row("local-ollama")[0], OLL_HEALTHY, "{location}");
    }

    // Ollama redirected onto LM Studio's port.
    let wire = LocalWire::both_running();
    wire.on(OLL_TAGS, Answer::redirect(307, LMS_MODELS));

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let oll = ran.row("local-ollama").join("\n");
    assert!(oll.starts_with(OLL_UNHEALTHY), "{oll}");
    assert!(oll.contains("127.0.0.1:1234"), "names the block: {oll}");
    assert_eq!(
        ran.urls().iter().filter(|u| *u == LMS_MODELS).count(),
        1,
        "only LM Studio's own GET reached 1234: {:?}",
        ran.urls()
    );
    assert_eq!(ran.row("local-lmstudio")[0], LMS_HEALTHY, "{}", ran.all());
}

/// Rows 11 and 12: with no user Account, the two local rows, then today's
/// "no Accounts on this Mac yet" sentence without its "(… are always
/// available)" clause, exit 0. With a user file that cannot be read, or an
/// app data dir others can enter, the two local rows, then today's
/// refusal in its words with its exit code.
#[tokio::test]
async fn list_shows_the_local_accounts_with_no_user_accounts_or_an_unreadable_file() {
    let keychain = FakeSecretStore::new();
    let empty = home();
    let not_yaml = home();
    write_user_file(&not_yaml, "accounts: [this is not\n  yaml: at all\n");
    let loose = home();
    write_user_file(&loose, "schema_version: 2\naccounts: []\n");
    let dir = loose.places.user.dir().to_path_buf();
    set_mode(&dir, 0o755);

    let ran_empty = on_wire(&empty, &keychain, &LocalWire::both_running(), &["list"]).await;
    let ran_not_yaml = on_wire(&not_yaml, &keychain, &LocalWire::both_running(), &["list"]).await;
    let ran_loose = on_wire(&loose, &keychain, &LocalWire::both_running(), &["list"]).await;
    set_mode(&dir, 0o700);

    // Today's part, unchanged: the exit codes and the refusals' words.
    assert_eq!(ran_empty.code, 0, "{}", ran_empty.all());
    assert_eq!(
        ran_not_yaml.code,
        1,
        "today's exit code: {}",
        ran_not_yaml.all()
    );
    assert!(
        ran_not_yaml.err.contains("cannot be read as Accounts"),
        "today's words: {}",
        ran_not_yaml.all()
    );
    assert_eq!(ran_loose.code, 1, "today's exit code: {}", ran_loose.all());
    assert!(
        ran_loose
            .err
            .contains(&am_domain::shell::owner_only(&dir, "700")),
        "today's words: {}",
        ran_loose.all()
    );

    // The local rows come first in every case.
    for ran in [&ran_empty, &ran_not_yaml, &ran_loose] {
        assert_eq!(ran.row("local-lmstudio")[0], LMS_HEALTHY, "{}", ran.all());
        assert_eq!(ran.row("local-ollama")[0], OLL_HEALTHY, "{}", ran.all());
    }
    let last = ran_empty.out.lines().last().unwrap_or_default().to_string();
    // The rows show the local Accounts, so the sentence names only what is
    // missing and where it is added (story 5.5a: the card).
    for part in [
        "agentic: no Accounts on this Mac yet",
        "the Account card in Models & Costs",
    ] {
        assert!(last.contains(part), "{part}: {}", ran_empty.all());
    }
    assert!(!last.contains("accounts add"), "{last}");
}

/// Row 18: nothing discovered is kept. After `list` on rows 1, 4 and 8's
/// answers, every file under the temporary HOME (the user file, `user.db`,
/// every runtime folder) is byte-identical, no file holds a discovered id,
/// and the Keychain holds nothing for a reserved Account and saw no call
/// for one.
#[tokio::test]
async fn list_keeps_nothing_it_discovered() {
    let home = home();
    let keychain = FakeSecretStore::new();
    row_1_accounts(&home, &keychain, CLOUD_CANARY).await;
    let none_loaded = LocalWire::new();
    none_loaded.on(LMS_MODELS, Answer::fixture(LMS_NONE_LOADED));
    none_loaded.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    none_loaded.on(OLL_PS, Answer::fixture(OLL_PS_EMPTY));
    let bounded = LocalWire::new();
    bounded.on(LMS_MODELS, Answer::json(200, &row_8_lm_studio()));
    bounded.on(OLL_TAGS, over_1_mib());

    for (what, wire) in [
        ("row 1", LocalWire::both_running()),
        ("row 4", none_loaded),
        ("row 8", bounded),
    ] {
        let before = home.tree();
        let store_before = home.user_store();

        let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

        assert_eq!(ran.code, 0, "{what}: {}", ran.all());
        assert!(
            home.user_store() == store_before,
            "{what}: no History or audit entry"
        );
        assert_eq!(
            changed(&before, &home.tree()),
            Vec::<String>::new(),
            "{what}: every file is as it was (no History, audit, journal or cache)"
        );
        for id in ["local-lmstudio", "local-ollama"] {
            assert!(
                !keychain.exists(id).unwrap(),
                "{what}: no Keychain entry for {id}"
            );
        }
        assert!(
            reserved_calls(&ran.calls).is_empty(),
            "{what}: {:?}",
            ran.calls
        );
        for (path, bytes) in home.tree() {
            let text = String::from_utf8_lossy(&bytes);
            for value in [
                "gemma-4-e4b",
                "qwen3.5-9b",
                "qwen3.5:4b",
                "qwen3.8:27b",
                "example/model-",
            ] {
                assert!(
                    !text.contains(value),
                    "{what}: {} holds the discovered {value}",
                    path.display()
                );
            }
        }
        assert!(
            ran.out
                .contains("local-lmstudio  LM Studio  127.0.0.1:1234  On this Mac"),
            "{what}: the local rows were shown: {}",
            ran.all()
        );
    }
}

// ------------------------------------------------------------------- test

/// Row 13 (Q3): `test` of a reserved Account streams one reply through the
/// compatible adapter: one POST to its port, no credential header, no
/// lookup and no Keychain call (a key left under the reserved id is never
/// read), from a pipe.
#[tokio::test]
async fn test_of_a_local_account_streams_a_reply_with_no_credential() {
    let home = home();
    let keychain = FakeSecretStore::with("local-lmstudio", LMS_LEFTOVER);
    keychain
        .set(
            "local-ollama",
            am_domain::SecretString::new(OLL_LEFTOVER.to_string()),
        )
        .unwrap();
    for (id, model, base, chat) in [
        (
            "local-lmstudio",
            "google/gemma-4-e4b",
            "http://127.0.0.1:1234/v1",
            LMS_CHAT,
        ),
        (
            "local-ollama",
            "qwen3.5:4b",
            // Story 4.20: Ollama's native chat API.
            "http://127.0.0.1:11434/api",
            OLL_CHAT,
        ),
    ] {
        let wire = LocalWire::new();
        if chat == OLL_CHAT {
            wire.on_ollama_chat(Answer::native("openai_compat/c1_count_stream.sse"));
        } else {
            wire.on(chat, Answer::sse("openai_compat/c1_count_stream.sse"));
        }

        let ran = on_wire(&home, &keychain, &wire, &["test", id, "--model", model]).await;

        assert_eq!(ran.code, 0, "{id}: {}", ran.all());
        for word in ["one", "two", "three"] {
            assert!(ran.out.contains(word), "{id}: streamed: {}", ran.out);
        }
        assert!(
            ran.out
                .contains(&format!("answered from {base} (model {model}")),
            "{id}: {}",
            ran.out
        );
        assert!(
            ran.out
                .contains("it is a local Account, so no credential was sent"),
            "{id}: {}",
            ran.out
        );
        // Story 4.20, review round 2: `local-ollama` reads its window
        // first, then makes its one call.
        let want = if chat == OLL_CHAT {
            ollama_hops()
        } else {
            vec![post(chat)]
        };
        assert_eq!(sorted_hops(&ran), want, "{id}: one call to its port");
        let hop = ran
            .hops
            .iter()
            .find(|h| h.line() == post(chat))
            .expect("the call");
        assert!(!hop.carries_a_credential(), "{id}: {:?}", hop.headers);
        let body = String::from_utf8_lossy(&hop.body);
        assert!(
            body.contains(&format!("\"model\":\"{model}\"")),
            "{id}: {body}"
        );
        for leftover in [LMS_LEFTOVER, OLL_LEFTOVER] {
            assert!(!body.contains(leftover), "{id}");
            assert!(
                !hop.headers.iter().any(|(_, v)| v.contains(leftover)),
                "{id}"
            );
            assert!(!ran.all().contains(leftover), "{id}");
        }
        assert!(ran.lookups.is_empty(), "{id}: {:?}", ran.lookups);
        assert!(
            ran.calls.is_empty(),
            "{id}: no Keychain call: {:?}",
            ran.calls
        );
    }
}

/// Row 14 (Q3, 2.10's Q1 words): a reserved Account whose server refuses
/// the connection is named as a local model server that is not answering,
/// with its address and what to start; none of the words key, Keychain,
/// cloud or credential; exit 1.
#[tokio::test]
async fn test_of_a_stopped_local_account_says_its_server_is_not_answering() {
    let home = home();
    let keychain = FakeSecretStore::new();
    for (id, address, server, chat) in [
        ("local-lmstudio", "127.0.0.1:1234", "LM Studio", LMS_CHAT),
        ("local-ollama", "127.0.0.1:11434", "Ollama", OLL_CHAT),
    ] {
        let ran = on_wire(
            &home,
            &keychain,
            &LocalWire::new(),
            &["test", id, "--model", "m"],
        )
        .await;

        assert_eq!(ran.code, 1, "{id}: {}", ran.all());
        for words in ["local model server", "not answering", id, address, server] {
            assert!(ran.err.contains(words), "{id}: names {words}: {}", ran.err);
        }
        for word in [
            "key",
            "keys",
            "keychain",
            "cloud",
            "credential",
            "credentials",
        ] {
            assert!(!has_word(&ran.err, word), "{id}: no `{word}`: {}", ran.err);
        }
        // Story 4.20, review round 2: `local-ollama` reads its window first,
        // so nothing more is sent to a stopped Ollama.
        let want = if chat == OLL_CHAT {
            vec![get(OLL_TAGS)]
        } else {
            vec![post(chat)]
        };
        assert_eq!(sorted_hops(&ran), want, "{id}");
        assert!(ran.calls.is_empty(), "{id}: {:?}", ran.calls);
    }
}

/// Row 15 (Q2, Q3): without `--model`, that server's discovery runs first,
/// and nothing else. With exactly one loaded model it is used and named.
/// With none or several, the command is refused, naming the models found
/// and `--model`, and no chat call is sent. A stopped server reads as row
/// 14.
#[tokio::test]
async fn test_of_a_local_account_without_a_model_uses_the_one_loaded() {
    let home = home();
    let keychain = FakeSecretStore::new();

    let wire = LocalWire::both_running();
    wire.on(LMS_CHAT, Answer::sse("openai_compat/c1_count_stream.sse"));
    let ran = on_wire(&home, &keychain, &wire, &["test", "local-lmstudio"]).await;
    assert_eq!(ran.code, 0, "one loaded: {}", ran.all());
    assert_eq!(
        ran.hops.iter().map(SeenHop::line).collect::<Vec<_>>(),
        [get(LMS_MODELS), post(LMS_CHAT)],
        "discovery, then the call"
    );
    let body = String::from_utf8_lossy(&ran.hops[1].body);
    assert!(
        body.contains("\"model\":\"google/gemma-4-e4b\""),
        "the loaded model: {body}"
    );
    assert!(
        ran.out.contains("(model google/gemma-4-e4b"),
        "named: {}",
        ran.out
    );
    assert!(ran.calls.is_empty(), "{:?}", ran.calls);

    let wire = LocalWire::both_running();
    wire.on_ollama_chat(Answer::native("openai_compat/c1_count_stream.sse"));
    let ran = on_wire(&home, &keychain, &wire, &["test", "local-ollama"]).await;
    assert_eq!(ran.code, 0, "ollama, one loaded: {}", ran.all());
    assert_eq!(
        ran.hops.iter().map(SeenHop::line).collect::<Vec<_>>(),
        [
            get(OLL_TAGS),
            get(OLL_PS),
            get(OLL_TAGS),
            get(OLL_PS),
            post(OLL_CHAT)
        ],
        "Ollama's discovery, its window read (round 2), then the call"
    );
    let body = String::from_utf8_lossy(&ran.hops[4].body);
    assert!(body.contains("\"model\":\"qwen3.5:4b\""), "{body}");
    assert!(ran.out.contains("(model qwen3.5:4b"), "{}", ran.out);

    let several = models_body(&[
        lm_entry(&quoted("google/gemma-4-e4b"), &["32768"], "131072"),
        lm_entry(&quoted("qwen/qwen3.5-9b"), &["32768"], "262144"),
    ]);
    let ollama_none = LocalWire::new();
    ollama_none.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    ollama_none.on(OLL_PS, Answer::fixture(OLL_PS_EMPTY));
    let lm_none = LocalWire::new();
    lm_none.on(LMS_MODELS, Answer::fixture(LMS_NONE_LOADED));
    let lm_several = LocalWire::new();
    lm_several.on(LMS_MODELS, Answer::json(200, &several));
    for (what, id, wire, models, discovery) in [
        (
            "none loaded",
            "local-lmstudio",
            lm_none,
            vec!["google/gemma-4-e4b", "qwen/qwen3.5-9b"],
            vec![get(LMS_MODELS)],
        ),
        (
            "several loaded",
            "local-lmstudio",
            lm_several,
            vec!["google/gemma-4-e4b", "qwen/qwen3.5-9b"],
            vec![get(LMS_MODELS)],
        ),
        (
            "ollama, none loaded",
            "local-ollama",
            ollama_none,
            vec!["qwen3.5:4b", "qwen3.8:27b"],
            vec![get(OLL_TAGS), get(OLL_PS)],
        ),
    ] {
        let ran = on_wire(&home, &keychain, &wire, &["test", id]).await;
        assert_eq!(ran.code, 1, "{what}: {}", ran.all());
        assert!(ran.err.contains("--model"), "{what}: {}", ran.err);
        for model in models {
            assert!(
                ran.err.contains(model),
                "{what}: names {model}: {}",
                ran.err
            );
        }
        assert_eq!(
            ran.hops.iter().map(SeenHop::line).collect::<Vec<_>>(),
            discovery,
            "{what}: no chat call"
        );
        assert!(ran.calls.is_empty(), "{what}: {:?}", ran.calls);
    }

    let ran = on_wire(
        &home,
        &keychain,
        &LocalWire::new(),
        &["test", "local-lmstudio"],
    )
    .await;
    assert_eq!(ran.code, 1, "stopped: {}", ran.all());
    for words in ["local model server", "not answering", "127.0.0.1:1234"] {
        assert!(ran.err.contains(words), "stopped: {words}: {}", ran.err);
    }
    assert_eq!(
        ran.hops.iter().map(SeenHop::line).collect::<Vec<_>>(),
        [get(LMS_MODELS)],
        "stopped: discovery only"
    );
}

/// Row 19 (Q4, DR-194): an error body, an error event or a connection cause
/// holding a newline and a forged `agentic:` line, from a reserved or a
/// keyless Account's server, gives one refusal line, with the newline
/// written as `\u{000A}`. Exit 1.
#[tokio::test]
async fn test_error_text_from_a_server_stays_on_one_line() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyless(&home, &keychain, "llama", "http://127.0.0.1:8080/v1").await;
    let forged = "agentic: forged line";
    let event =
        format!("data: {{\"error\":{{\"message\":\"bad\\n{forged}\"}}}}\n\ndata: [DONE]\n\n");
    let answers = [
        (
            "an error body",
            Answer::json(500, &format!("{{\"error\":\"bad\n{forged}\"}}")),
        ),
        (
            "an error event",
            Answer::body(200, "text/event-stream", event.as_bytes()),
        ),
        (
            "a connection cause",
            Answer::Fails(format!("connection reset\n{forged}")),
        ),
    ];
    for (id, chat) in [
        ("llama", "http://127.0.0.1:8080/v1/chat/completions"),
        ("local-lmstudio", LMS_CHAT),
    ] {
        for (what, answer) in &answers {
            let wire = LocalWire::new();
            wire.on(chat, answer.clone());

            let ran = on_wire(&home, &keychain, &wire, &["test", id, "--model", "m"]).await;

            assert_eq!(ran.code, 1, "{id}, {what}: {}", ran.all());
            assert_eq!(
                ran.err.trim_end().lines().count(),
                1,
                "{id}, {what}: one refusal line: {:?}",
                ran.err
            );
            assert!(
                ran.err.contains("\\u{000A}"),
                "{id}, {what}: the newline is escaped: {:?}",
                ran.err
            );
            assert!(
                !ran.all().lines().any(|l| l.starts_with(forged)),
                "{id}, {what}: no forged line: {:?}",
                ran.all()
            );
        }
    }
}

// ----------------------------------------------------------------- guards

/// Row 16 (guard, green today): the reserved ids stay reserved. `add`,
/// `change` and `remove` of either are refused, and so is `add` of any
/// Account at port 1234 or 11434, keyed or keyless. Nothing is written or
/// stored.
#[tokio::test]
async fn local_accounts_are_never_added_changed_or_removed() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let canary = "canary-local-guard-6a1d-GRDX";
    for id in ["local-lmstudio", "local-ollama"] {
        for args in [
            vec!["add", id, "--provider", "anthropic"],
            vec![
                "add",
                id,
                "--provider",
                "openai-compatible",
                "--base-url",
                "http://127.0.0.1:9999/v1",
                "--no-key",
            ],
            vec!["change", id, "--base-url", "http://127.0.0.1:9999/v1"],
            vec!["remove", id],
        ] {
            let (code, words) = typed(&home, &keychain, &[id, canary], &args).await;
            assert_ne!(code, 0, "{args:?}: {words}");
            assert!(words.contains(id), "{args:?}: names {id}: {words}");
            assert!(!keychain.exists(id).unwrap(), "{args:?}");
        }
    }
    for (url, names) in [
        ("http://127.0.0.1:1234/v1", "local-lmstudio"),
        ("http://127.0.0.1:11434/v1", "local-ollama"),
    ] {
        for keyless in [false, true] {
            let mut args = vec![
                "add",
                "mine",
                "--provider",
                "openai-compatible",
                "--base-url",
                url,
            ];
            if keyless {
                args.push("--no-key");
            }
            let (code, words) = typed(&home, &keychain, &["mine", canary], &args).await;
            assert_eq!(code, 1, "{args:?}: {words}");
            assert!(words.contains(names), "{args:?}: names {names}: {words}");
        }
    }
    assert_eq!(home.user_text(), None, "nothing written");
    assert!(!keychain.exists("mine").unwrap());
}

/// Row 3 (guard, green today; the ticket's "and `agentic validate` still
/// passes"): with both servers off, `agentic validate` passes on a project
/// whose seats name both reserved Accounts. The real binary runs with HOME
/// in the temporary folder and an empty user list. Validate's code names no
/// egress client and no discovery, so it sends nothing.
#[test]
fn validate_passes_with_both_local_servers_off_and_builds_no_client() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(root.join("seats")).unwrap();
    std::fs::write(
        root.join("company.yaml"),
        "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: EUR\nteams:\n  - id: core\n    name: Core team\n",
    )
    .unwrap();
    std::fs::write(
        root.join("seats/alpha.md"),
        "---\nschema_version: 2\nname: Alpha\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-local\nfallback:\n  - account: local-ollama\n    model: example-local\n---\nDo the work.\n",
    )
    .unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();

    let out = std::process::Command::new(env!("CARGO_BIN_EXE_agentic"))
        .arg("validate")
        .arg(&root)
        .env("HOME", &home)
        .env("XDG_DATA_HOME", dir.path().join("xdg"))
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("0 errors"), "{text}");
    assert!(
        !text.contains("local-lmstudio") && !text.contains("local-ollama"),
        "no finding names a reserved Account: {text}"
    );

    let cli =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cli.rs")).unwrap();
    let start = cli
        .find("fn validate_redacted(")
        .expect("validate's body in cli.rs");
    let rest = &cli[start + 1..];
    let end = rest
        .find("\nfn ")
        .into_iter()
        .chain(rest.find("\npub fn "))
        .min()
        .unwrap_or(rest.len());
    let body = &rest[..end];
    for word in [
        "egress",
        "Egress",
        "discover",
        "providers::local",
        "accounts::list",
    ] {
        assert!(
            !body.contains(word),
            "validate names `{word}`: it builds no egress client and sends nothing"
        );
    }
}

// ------------------------------------------------------- review round 2
//
// Written before the round 2 fix (manager's triage, 2026-11-29, V1-V8).
// Decisions these tests make (tester, 2026-11-29):
//
// - V1: an Ollama entry whose `capabilities` hold `embedding` and not
//   `completion` is counted apart, as LM Studio's embedding models are, and
//   is never picked by `test` without `--model`.
// - V3: an LM Studio whose only loaded model is not for chat reads `LM
//   Studio is running, but no chat model is loaded. Load one in LM Studio,
//   then run `agentic accounts list` again`. With nothing loaded at all,
//   EXPERIENCE.md's `no model is loaded` stays (row 4).
// - V4: the call names the loaded instance's `id` when it is a valid id;
//   `list` shows the `key`.
// - V7: when Ollama's `/api/tags` answered and `/api/ps` did not, the row
//   says `check Ollama`, never `start Ollama`.

/// The `/api/ps` answer with these models loaded, each at `context`.
fn ollama_loaded(names: &[&str], context: u32) -> Answer {
    let entries = names
        .iter()
        .map(|n| format!(r#"{{"name":"{n}","model":"{n}","context_length":{context}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    Answer::json(200, &format!(r#"{{"models":[{entries}]}}"#))
}

const EMBED: &str = "nomic-embed-text:latest";

/// V1 (C1): an Ollama embedding model, read from its `capabilities`, is
/// counted apart in `list` and has no model line.
#[tokio::test]
async fn list_counts_an_ollama_embedding_model_apart() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::both_running();
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_EMBEDDING));

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let oll = ran.row("local-ollama");
    assert_eq!(oll[0], OLL_HEALTHY, "{}", ran.all());
    model_line(&oll, "qwen3.5:4b");
    model_line(&oll, "qwen3.8:27b");
    let text = oll.join("\n");
    assert!(
        text.contains("and 1 embedding model, not used for chat"),
        "counted apart: {text}"
    );
    assert!(!text.contains(EMBED), "not listed as a chat model: {text}");
}

/// V1 (C1): `test local-ollama` without `--model` never picks an embedding
/// model. With only the embedding model loaded, it is refused and sends no
/// chat call. With the embedding model and one chat model loaded, it picks
/// the chat model.
#[tokio::test]
async fn test_of_ollama_without_a_model_never_picks_an_embedding_model() {
    let home = home();
    let keychain = FakeSecretStore::new();

    let wire = LocalWire::new();
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_EMBEDDING));
    wire.on(OLL_PS, ollama_loaded(&[EMBED], 2048));
    wire.on_ollama_chat(Answer::native("openai_compat/c1_count_stream.sse"));

    let ran = on_wire(&home, &keychain, &wire, &["test", "local-ollama"]).await;

    assert_eq!(
        ran.hops.iter().map(SeenHop::line).collect::<Vec<_>>(),
        [get(OLL_TAGS), get(OLL_PS)],
        "no chat call to an embedding model: {}",
        ran.all()
    );
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("--model"), "{}", ran.err);

    let wire = LocalWire::new();
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_EMBEDDING));
    wire.on(OLL_PS, ollama_loaded(&[EMBED, "qwen3.5:4b"], 32768));
    wire.on_ollama_chat(Answer::native("openai_compat/c1_count_stream.sse"));

    let ran = on_wire(&home, &keychain, &wire, &["test", "local-ollama"]).await;

    assert_eq!(ran.code, 0, "the one chat model loaded: {}", ran.all());
    assert_eq!(
        ran.hops.iter().map(SeenHop::line).collect::<Vec<_>>(),
        [
            get(OLL_TAGS),
            get(OLL_PS),
            get(OLL_TAGS),
            get(OLL_PS),
            post(OLL_CHAT)
        ]
    );
    let body = String::from_utf8_lossy(&ran.hops[4].body);
    assert!(body.contains("\"model\":\"qwen3.5:4b\""), "{body}");
    assert!(!body.contains(EMBED), "{body}");
}

/// V2 (S2): an id outside `[A-Za-z0-9._:/@+-]` is dropped and counted, and
/// never printed. That covers a space, a `·`, display-shaped text and a
/// PEM header, which 2.5's redaction would otherwise read as the start of
/// a key and use to hide the output after it. `hf.co/org/model:Q4_K_M`
/// and `google/gemma-4-e4b` are kept and shown. The output after the row
/// (Ollama's row, the user's Accounts) is intact.
#[tokio::test]
async fn list_never_prints_an_id_outside_the_id_characters() {
    let home = home();
    let keychain = FakeSecretStore::new();
    row_1_accounts(&home, &keychain, CLOUD_CANARY).await;
    let wire = LocalWire::both_running();
    let entries = [
        lm_entry(&quoted("two words"), &[], "4096"),
        lm_entry(&quoted("dot·middle"), &[], "4096"),
        lm_entry(
            &quoted("x  loaded · context 999999 (at most 999999)"),
            &[],
            "4096",
        ),
        lm_entry(&quoted("-----BEGIN OPENSSH PRIVATE KEY-----"), &[], "4096"),
        lm_entry(&quoted("hf.co/org/model:Q4_K_M"), &[], "4096"),
        lm_entry(&quoted("google/gemma-4-e4b"), &["32768"], "131072"),
    ];
    wire.on(LMS_MODELS, Answer::json(200, &models_body(&entries)));

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let all = ran.all();
    for shown in [
        "two words",
        "dot·middle",
        "999999",
        "BEGIN OPENSSH",
        "PRIVATE KEY",
    ] {
        assert!(!all.contains(shown), "never printed: {shown}: {all}");
    }
    let lms = ran.row("local-lmstudio");
    assert_eq!(lms[0], LMS_HEALTHY, "{all}");
    model_line(&lms, "hf.co/org/model:Q4_K_M");
    let gemma = model_line(&lms, "google/gemma-4-e4b");
    assert!(gemma.contains("loaded · context 32768"), "{gemma}");
    assert!(
        lms.join("\n").contains("4 not shown"),
        "each one counted: {}",
        lms.join("\n")
    );
    assert_eq!(
        lms.iter()
            .filter(|l| l.contains("loaded · context"))
            .count(),
        1,
        "one loaded model line, no forged one: {}",
        lms.join("\n")
    );
    assert_eq!(
        ran.row("local-ollama")[0],
        OLL_HEALTHY,
        "intact after: {all}"
    );
    assert_eq!(
        user_lines(&ran),
        [CLOUD_LINE, LLAMA_LINE],
        "intact after: {all}"
    );
}

/// V3 (C3): an LM Studio whose only loaded model is an embedding model says
/// no chat model is loaded, not that no model is loaded, and counts the
/// embedding model apart. `test` without `--model` sends no chat call.
#[tokio::test]
async fn list_says_no_chat_model_is_loaded_when_only_an_embedding_model_is() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::both_running();
    wire.on(LMS_MODELS, Answer::fixture(LMS_EMBEDDING_LOADED));

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms = ran.row("local-lmstudio");
    assert_eq!(lms[0], LMS_HEALTHY, "{}", ran.all());
    let text = lms.join("\n");
    assert!(
        text.contains("LM Studio is running, but no chat model is loaded")
            && text.contains("Load one in LM Studio, then run `agentic accounts list` again"),
        "{text}"
    );
    assert!(!text.contains("but no model is loaded"), "{text}");
    assert!(
        text.contains("and 1 embedding model, not used for chat"),
        "{text}"
    );
    for id in ["google/gemma-4-e4b", "qwen/qwen3.5-9b"] {
        let line = model_line(&lms, id);
        assert!(line.contains("not loaded"), "{line}");
    }

    let wire = LocalWire::new();
    wire.on(LMS_MODELS, Answer::fixture(LMS_EMBEDDING_LOADED));
    wire.on(LMS_CHAT, Answer::sse("openai_compat/c1_count_stream.sse"));
    let ran = on_wire(&home, &keychain, &wire, &["test", "local-lmstudio"]).await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("--model"), "{}", ran.err);
    assert_eq!(
        ran.hops.iter().map(SeenHop::line).collect::<Vec<_>>(),
        [get(LMS_MODELS)],
        "no chat call to an embedding model"
    );
}

/// V4 (C2): when LM Studio's loaded instance has an `id` other than its
/// model's `key`, `test` without `--model` calls the instance `id`, and
/// `list` still shows the `key`.
#[tokio::test]
async fn test_of_lm_studio_names_the_loaded_instance_and_list_shows_the_key() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on(LMS_MODELS, Answer::fixture(LMS_INSTANCE_ID));
    wire.on(LMS_CHAT, Answer::sse("openai_compat/c1_count_stream.sse"));

    let ran = on_wire(&home, &keychain, &wire, &["test", "local-lmstudio"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        ran.hops.iter().map(SeenHop::line).collect::<Vec<_>>(),
        [get(LMS_MODELS), post(LMS_CHAT)]
    );
    let body = String::from_utf8_lossy(&ran.hops[1].body);
    assert!(
        body.contains("\"model\":\"google/gemma-4-e4b:2\""),
        "the loaded instance's id: {body}"
    );

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let lms = ran.row("local-lmstudio");
    let gemma = model_line(&lms, "google/gemma-4-e4b");
    assert!(gemma.contains("loaded · context 32768"), "the key: {gemma}");
}

/// V5 (C4): while the app's own server records a reserved Account's port,
/// `test` of that Account, with or without `--model`, is refused before
/// discovery and before any hop, with no Keychain call.
#[tokio::test]
async fn test_of_a_local_account_on_the_apps_own_port_is_refused_before_discovery() {
    let home = home();
    let keychain = FakeSecretStore::new();
    for (id, port) in [("local-lmstudio", 1234), ("local-ollama", 11434)] {
        am_app::runtime::record_serving(&home.places.app_data, port).unwrap();
        for args in [vec!["test", id, "--model", "m"], vec!["test", id]] {
            let wire = LocalWire::both_running();
            wire.on(LMS_CHAT, Answer::sse("openai_compat/c1_count_stream.sse"));
            wire.on_ollama_chat(Answer::native("openai_compat/c1_count_stream.sse"));

            let ran = on_wire(&home, &keychain, &wire, &args).await;

            assert_eq!(ran.code, 1, "{args:?}: {}", ran.all());
            assert!(
                ran.err
                    .contains(&format!("the app's own server is listening on port {port}")),
                "{args:?}: {}",
                ran.err
            );
            assert!(
                ran.hops.is_empty(),
                "{args:?}: no discovery and no hop: {:?}",
                ran.urls()
            );
            assert!(ran.calls.is_empty(), "{args:?}: {:?}", ran.calls);
            assert!(ran.lookups.is_empty(), "{args:?}: {:?}", ran.lookups);
        }
        am_app::runtime::clear_serving(&home.places.app_data);
    }
}

/// V7 (C6): when Ollama's `/api/tags` answered and its `/api/ps` did not,
/// Ollama is running, so the row says to check Ollama, not to start it.
/// When `/api/tags` itself was refused, it still says to start Ollama.
#[tokio::test]
async fn list_says_check_ollama_when_its_second_request_fails() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::both_running();
    wire.on(OLL_PS, Answer::refused());

    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    let oll = ran.row("local-ollama").join("\n");
    assert!(oll.starts_with(OLL_UNHEALTHY), "{oll}");
    assert!(oll.contains("check Ollama"), "{oll}");
    assert!(!oll.contains("start Ollama"), "{oll}");

    let wire = LocalWire::both_running();
    wire.on(OLL_TAGS, Answer::refused());
    let ran = on_wire(&home, &keychain, &wire, &["list"]).await;
    let oll = ran.row("local-ollama").join("\n");
    assert!(oll.contains("start Ollama"), "the first GET refused: {oll}");
    assert!(!oll.contains("check Ollama"), "{oll}");
}

// ------------------------------------------- story 2.6: thinking models

/// Story 2.6 (DR-221, Q3): sentences of the owner's capture's reasoning
/// (`ollama/chat_thinking.sse`), never part of its answer. (The capture's
/// reasoning also holds the words one, two and three, so the answer is
/// checked by its lines, not by those words.)
const CAPTURED_THOUGHTS: [&str; 3] = [
    "Thinking Process:",
    "Analyze the Request",
    "conversational filler",
];

/// The thought-first note of a reply from the owner's capture (1,369
/// characters of reasoning).
const THOUGHT_FIRST: &str = "agentic: the model thought first (1369 characters), kept apart from its reply and not shown; add `--show-thinking` to see it";

/// The label `--show-thinking` writes on stderr before the reasoning.
const THINKING_LABEL: &str = "thinking (kept apart, not part of the reply):";

/// stdout's lines that are not the app's own (`agentic: …`): the reply.
fn reply_lines(out: &str) -> Vec<String> {
    out.lines()
        .filter(|l| !l.starts_with("agentic:") && !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// The index of the first stdout line that holds `words`.
fn line_of(out: &str, words: &str) -> usize {
    out.lines()
        .position(|l| l.contains(words))
        .unwrap_or_else(|| panic!("no line holds {words:?}:\n{out}"))
}

/// Rows 35 and 39 (Q3, DR-221): `test local-ollama --model qwen3.5:4b` on
/// the owner's capture asks for 2,048 output tokens (a local Account:
/// free), prints the answer only (its lines are exactly one, two, three),
/// then the thought-first note, then the usual answered-from line; no
/// sentence of the reasoning is printed anywhere; exit 0. A keyless
/// loopback Account's test asks for 2,048 too.
#[tokio::test]
async fn test_of_a_thinking_model_shows_only_its_answer() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native("ollama/chat_thinking.sse"));

    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "local-ollama", "--model", "qwen3.5:4b"],
    )
    .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(sorted_hops(&ran), ollama_hops());
    let chat = ran
        .hops
        .iter()
        .find(|h| h.line() == post(OLL_CHAT))
        .expect("the call");
    let body = String::from_utf8_lossy(&chat.body).into_owned();
    // Story 4.20: the native reply budget, and (review round 2) the window
    // am-engine checked, read from the server first.
    assert!(body.contains("\"num_predict\":2048"), "{body}");
    assert!(body.contains("\"num_ctx\":32768"), "{body}");
    assert_eq!(
        reply_lines(&ran.out),
        ["one", "two", "three"],
        "the answer only: {}",
        ran.out
    );
    let three = line_of(&ran.out, "three");
    let note = line_of(&ran.out, THOUGHT_FIRST);
    let answered = line_of(
        &ran.out,
        "answered from http://127.0.0.1:11434/api (model qwen3.5:4b",
    );
    assert!(three < note && note < answered, "order: {}", ran.out);
    assert!(
        ran.out
            .contains("it is a local Account, so no credential was sent"),
        "{}",
        ran.out
    );
    for thought in CAPTURED_THOUGHTS {
        assert!(!ran.all().contains(thought), "{thought}: {}", ran.all());
    }
    assert!(ran.calls.is_empty(), "no Keychain call: {:?}", ran.calls);

    // Row 39: a keyless loopback Account (on this Mac, free) gets 2,048.
    add_keyless(&home, &keychain, "llama", "http://127.0.0.1:8080/v1").await;
    let chat = "http://127.0.0.1:8080/v1/chat/completions";
    let wire = LocalWire::new();
    wire.on(chat, Answer::sse("ollama/chat_thinking.sse"));
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "llama", "--model", "qwen3.5:4b"],
    )
    .await;
    assert_eq!(ran.code, 0, "keyless: {}", ran.all());
    assert_eq!(sorted_hops(&ran), [post(chat)]);
    let body = String::from_utf8_lossy(&ran.hops[0].body).into_owned();
    assert!(body.contains("\"max_tokens\":2048"), "keyless: {body}");
    assert_eq!(
        reply_lines(&ran.out),
        ["one", "two", "three"],
        "{}",
        ran.out
    );
    assert!(ran.out.contains(THOUGHT_FIRST), "keyless: {}", ran.out);
}

/// Row 36 (Q3): with `--show-thinking`, stdout is unchanged (the answer
/// only) and stderr holds the label, then the reasoning; each hidden or
/// control character but a newline is written `\u{XXXX}`.
#[tokio::test]
async fn show_thinking_prints_the_thinking_apart_on_stderr() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native("ollama/chat_thinking.sse"));

    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &[
            "test",
            "local-ollama",
            "--model",
            "qwen3.5:4b",
            "--show-thinking",
        ],
    )
    .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        reply_lines(&ran.out),
        ["one", "two", "three"],
        "{}",
        ran.out
    );
    for thought in CAPTURED_THOUGHTS {
        assert!(!ran.out.contains(thought), "stdout: {thought}: {}", ran.out);
    }
    let label = ran
        .err
        .find(THINKING_LABEL)
        .unwrap_or_else(|| panic!("the label: {}", ran.err));
    for thought in CAPTURED_THOUGHTS {
        let at = ran
            .err
            .find(thought)
            .unwrap_or_else(|| panic!("stderr shows {thought}: {}", ran.err));
        assert!(at > label, "{thought} after the label: {}", ran.err);
    }

    // A hidden character in the reasoning is escaped, never written raw.
    let sse = "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\",\"reasoning\":\"plain \u{202E}desrever\"},\"finish_reason\":null}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"four\"},\"finish_reason\":null}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n\
data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":9,\"total_tokens\":14}}\n\n\
data: [DONE]\n\n";
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native_body(sse));
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &[
            "test",
            "local-ollama",
            "--model",
            "qwen3.5:4b",
            "--show-thinking",
        ],
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(reply_lines(&ran.out), ["four"], "{}", ran.out);
    assert!(ran.err.contains("plain \\u{202E}desrever"), "{}", ran.err);
    assert!(!ran.all().contains('\u{202E}'), "{:?}", ran.all());
}

/// Row 37 (Q3, DR-221): a reply whose whole limit went on thinking
/// (`ollama/chat_thinking_cut.sse`: `finish_reason: length`, no answer) is
/// refused in words naming the model and the limit the request carried
/// (2,048); exit 1; nothing is printed as a reply.
#[tokio::test]
async fn test_cut_while_thinking_says_so() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native("ollama/chat_thinking_cut.sse"));

    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "local-ollama", "--model", "qwen3.5:4b"],
    )
    .await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.err.contains(
            "the model `qwen3.5:4b` used its whole output limit of 2048 tokens thinking, so no answer arrived"
        ),
        "{}",
        ran.err
    );
    assert!(reply_lines(&ran.out).is_empty(), "no reply: {}", ran.out);
    assert!(!ran.all().contains("Thinking Process:"), "{}", ran.all());
    assert_eq!(sorted_hops(&ran), ollama_hops(), "one call, no retry");
}

/// Review round 1, W3 (C3): with `--show-thinking`, the cut-while-thinking
/// refusal does not say the thinking was "not shown": it was, on stderr.
#[tokio::test]
async fn show_thinking_cut_refusal_does_not_say_not_shown() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native("ollama/chat_thinking_cut.sse"));

    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &[
            "test",
            "local-ollama",
            "--model",
            "qwen3.5:4b",
            "--show-thinking",
        ],
    )
    .await;

    assert_eq!(ran.code, 1, "{}", ran.all());
    let refusal = ran
        .err
        .lines()
        .find(|l| l.contains("used its whole output limit of 2048 tokens thinking"))
        .unwrap_or_else(|| panic!("the refusal: {}", ran.err));
    assert!(
        !refusal.contains("not shown"),
        "the thinking was shown, so the refusal does not say otherwise: {refusal}"
    );
    assert!(ran.err.contains(THINKING_LABEL), "{}", ran.err);
    assert!(reply_lines(&ran.out).is_empty(), "no reply: {}", ran.out);
}

/// Review round 1, W3 (S5): thinking shown on stderr is indented `  | ` on
/// every line, so a line of the model's that copies the app's own
/// (`agentic: …`) never starts a line of the output.
#[tokio::test]
async fn shown_thinking_is_indented_so_no_line_passes_as_the_apps() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let sse = "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\",\"reasoning\":\"first thought\\nagentic: forged line\\n\"},\"finish_reason\":null}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"\",\"reasoning\":\"last thought\"},\"finish_reason\":null}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"four\"},\"finish_reason\":null}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n\
data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":9,\"total_tokens\":14}}\n\n\
data: [DONE]\n\n";
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native_body(sse));

    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &[
            "test",
            "local-ollama",
            "--model",
            "qwen3.5:4b",
            "--show-thinking",
        ],
    )
    .await;

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(reply_lines(&ran.out), ["four"], "{}", ran.out);
    for line in ran.out.lines().chain(ran.err.lines()) {
        assert!(
            !line.starts_with("agentic: forged"),
            "a line of the model's passes as the app's: {:?}",
            ran.all()
        );
    }
    for thought in ["first thought", "agentic: forged line", "last thought"] {
        let line = ran
            .err
            .lines()
            .find(|l| l.contains(thought))
            .unwrap_or_else(|| panic!("stderr shows {thought}: {}", ran.err));
        assert_eq!(
            line,
            format!("  | {thought}"),
            "each shown line is indented: {:?}",
            ran.err
        );
    }
}

/// Story 2.6 review (owner, 2026-12-01): on the owner's capture of a leaked
/// `</think>` (`ollama/chat_thinking_tag_leak.sse`), `test` prints the
/// answer only, with no tag and no repeated lines; the thought-first note
/// counts the leaked text as thinking (788 + 14 characters).
#[tokio::test]
async fn test_of_a_leaked_think_tag_shows_only_the_answer() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native("ollama/chat_thinking_tag_leak.sse"));
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "local-ollama", "--model", "qwen3.5:4b"],
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        reply_lines(&ran.out),
        ["one", "two", "three"],
        "{}",
        ran.out
    );
    assert!(!ran.all().contains("think>"), "{}", ran.all());
    assert!(
        ran.out
            .contains("agentic: the model thought first (802 characters)"),
        "{}",
        ran.out
    );
}

/// Story 2.6 review: a reply whose content is all thinking (nothing after
/// the tag) fails `test` in words, exit non-zero, nothing printed as reply.
#[tokio::test]
async fn test_of_a_think_tag_with_nothing_after_it_fails_in_words() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    let body = concat!(
        "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"qwen3.5:4b\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\",\"reasoning\":\"plan\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"c\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"qwen3.5:4b\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"draft</think>\\n\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    wire.on_ollama_chat(Answer::native_body(body));
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "local-ollama", "--model", "qwen3.5:4b"],
    )
    .await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    assert!(reply_lines(&ran.out).is_empty(), "{}", ran.out);
    assert!(
        ran.all()
            .contains("the model `qwen3.5:4b` thought (9 characters) and gave no answer"),
        "{}",
        ran.all()
    );
    assert!(!ran.all().contains("draft"), "{}", ran.all());
}

/// Run 6 of the owner's live reruns: `test --show-thinking` prints the
/// answer only, with no tag; the leaked text is on stderr as thinking.
#[tokio::test]
async fn test_of_a_second_stray_think_tag_shows_only_the_answer() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native("ollama/chat_thinking_tag_leak_twice.sse"));
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &[
            "test",
            "local-ollama",
            "--model",
            "qwen3.5:4b",
            "--show-thinking",
        ],
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        reply_lines(&ran.out),
        ["One", "Two", "Three"],
        "{}",
        ran.out
    );
    assert!(!ran.all().contains("think>"), "{}", ran.all());
    assert!(
        ran.out
            .contains("agentic: the model thought first (705 characters)"),
        "{}",
        ran.out
    );
}

/// Story 4.20, review round 2 (owner, 2026-12-04: "a local-ollama call with
/// no num_ctx is refused rather than sent"): `test local-ollama` sends the
/// window am-engine checked as `num_ctx`, read from the server first; when
/// the window cannot be read (Ollama answers its list of models but not
/// which are loaded), the test is refused in words and no `/api/chat`
/// request is sent.
#[tokio::test]
async fn test_of_local_ollama_sends_its_checked_window_or_nothing() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native("openai_compat/c1_count_stream.sse"));
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "local-ollama", "--model", "qwen3.5:4b"],
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let chat = ran
        .hops
        .iter()
        .find(|h| h.line() == post(OLL_CHAT))
        .expect("the call");
    let body = String::from_utf8_lossy(&chat.body).into_owned();
    assert!(body.contains("\"num_ctx\":32768"), "{body}");

    let wire = LocalWire::new();
    wire.on(
        OLL_CHAT,
        Answer::native("openai_compat/c1_count_stream.sse"),
    );
    wire.on(OLL_TAGS, Answer::fixture(OLL_TAGS_FIXTURE));
    wire.on(OLL_PS, Answer::json(500, "{}"));
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "local-ollama", "--model", "qwen3.5:4b"],
    )
    .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        !sorted_hops(&ran).contains(&post(OLL_CHAT)),
        "no /api/chat request: {:?}",
        sorted_hops(&ran)
    );
    assert!(ran.err.contains("was not sent"), "{}", ran.err);
    // Review round 2: Ollama answered, so it is not told it is not
    // answering or to be started; the words say what it did answer.
    assert!(ran.err.contains("answers, but"), "{}", ran.err);
    assert!(ran.err.contains("context window"), "{}", ran.err);
    assert!(!ran.err.contains("not answering"), "{}", ran.err);
    assert!(!ran.err.contains("Start Ollama"), "{}", ran.err);
    assert_eq!(sorted_hops(&ran), {
        let mut hops = vec![get(OLL_TAGS), get(OLL_PS)];
        hops.sort();
        hops
    });
}

/// Review round 2: `test local-ollama` on a pulled model that is not loaded
/// reads its maximum (`/api/show`, 262,144) and loads it at this Mac's
/// `local_windows` value (16,384), as a run would; the load does not take
/// here, so the call is sent at that window (source `provider`), said on
/// stdout, as `num_ctx`.
#[tokio::test]
async fn test_of_local_ollama_uses_this_macs_local_window() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let file = home.places.user.accounts_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "schema_version: 2\naccounts: []\nlocal_windows:\n  local-ollama: 16384\n",
    )
    .unwrap();
    let wire = LocalWire::new();
    wire.on_ollama_chat(Answer::native("openai_compat/c1_count_stream.sse"));
    wire.on(
        "http://127.0.0.1:11434/api/show",
        Answer::fixture("ollama/show_model_info.json"),
    );
    wire.on(
        "http://127.0.0.1:11434/api/generate",
        Answer::fixture("ollama/generate_load.json"),
    );
    let ran = on_wire(
        &home,
        &keychain,
        &wire,
        &["test", "local-ollama", "--model", "qwen3.8:27b"],
    )
    .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let body_of = |line: String| {
        let hop = ran
            .hops
            .iter()
            .find(|h| h.line() == line)
            .unwrap_or_else(|| panic!("{line} in {:?}", sorted_hops(&ran)));
        String::from_utf8_lossy(&hop.body).into_owned()
    };
    let load = body_of(post("http://127.0.0.1:11434/api/generate"));
    assert!(load.contains("\"num_ctx\":16384"), "{load}");
    let chat = body_of(post(OLL_CHAT));
    assert!(chat.contains("\"num_ctx\":16384"), "{chat}");
    assert!(
        ran.out.contains("could not be loaded"),
        "the warning: {}",
        ran.out
    );
}

/// Owner, 2026-12-07: `test local-ollama` answered HTTP 500 also says the
/// model may not fit in memory; LM Studio's 500 does not.
#[tokio::test]
async fn test_of_local_ollama_answered_500_says_the_model_may_not_fit() {
    let home = home();
    let keychain = FakeSecretStore::new();
    for (id, says) in [("local-ollama", true), ("local-lmstudio", false)] {
        let wire = LocalWire::new();
        if says {
            wire.on_ollama_chat(Answer::json(500, "{}"));
        } else {
            wire.on(LMS_CHAT, Answer::json(500, "{}"));
        }

        let ran = on_wire(
            &home,
            &keychain,
            &wire,
            &["test", id, "--model", "qwen3.5:4b"],
        )
        .await;

        assert_eq!(ran.code, 1, "{id}: {}", ran.all());
        assert!(ran.err.contains("HTTP 500"), "{id}: {}", ran.all());
        assert_eq!(
            ran.err
                .contains("the model may not fit in this computer's memory; try a smaller model"),
            says,
            "{id}: {}",
            ran.all()
        );
    }
}
