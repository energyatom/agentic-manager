//! Story 2.9 ("Models take files: native file parts, file chips and Test
//! this model probes them"; R7, AD-30, AD-31, AD-35): `agentic accounts
//! probe` gains one synthetic-fixture call per claimed file chip, and
//! `agentic accounts chips` prints four file chips after 2.7's four.
//! Through `am_app::cli::accounts` on am-e2e's `local_servers` harness (a
//! real `NetEgress` over the scripted `LocalWire`, a recording Keychain, a
//! temporary HOME). No network, no socket, no real server, no key.
//!
//! The CLI pinned here (tests first, 2026-12-04; the plan's Code Map):
//!
//! ```text
//! agentic accounts probe <account> <model> [--project <folder>]
//!     after 2.7's two calls, for each claimed chip (the merged facts of
//!     shipped `templates/capabilities.yaml` under the project's
//!     `models/capabilities.yaml`) in pdf, images, office order: one call
//!     with the prompt "The attached file shows one word. Reply with that
//!     word only." and the app's fixture (`templates/probe-files/`:
//!     word.pdf MARIGOLD, word.png LANTERN, word.xlsx
//!     HARBOUR); it passes when the reply names the word (any case).
//!     prints "Reads images passed" / "Reads PDF failed: <why>." per chip;
//!     a claimed audio chip prints "Reads audio not probed: …" and stores
//!     no row; any not-judged error (network, 408/429) on any call stores
//!     nothing; exit 0 only when every judged part passed.
//!     stored: `RecordProbe { .., files }` (am_store::Reader::latest_file_probes)
//! agentic accounts chips [--project <folder>]
//!     each block: 2.7's four chip lines, then "Reads PDF", "Reads images",
//!     "Reads office files", "Reads audio" (`am_domain::chips::file_chips`,
//!     `Chip::words()`), e.g. "Reads images ✓ tested 2026-12-04",
//!     "Reads office files ○ known (models/capabilities.yaml)",
//!     "Reads PDF no ○ known (shipped model list)", "Reads audio not known".
//! ```
//!
//! On this Mac's servers only images can pass (LM Studio's compatible API
//! takes images only; cloud Accounts stay refused until epic 4 story 18),
//! so the CLI proves an image pass and a refused PDF; the PDF pass is
//! proven in am-engine (Design Notes, probe reach).
//!
//! The project is a copy of `fixtures/projects/thinking-local` plus a seat
//! on `local-lmstudio › qwen3-8b` (in no capabilities file), as story 2.7's
//! `accounts_probe.rs` builds it. The fixture bytes are read from
//! `templates/probe-files/` (the implementation ships them).
//!
//! Written before any of it exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::RuntimeLayout;
use am_store::{FileProbeRow, ProbeRow, Reader};
use am_testkit::FakeSecretStore;

#[path = "../../am-e2e/tests/trust/support/local_servers.rs"]
mod local_servers;

use local_servers::*;

const DATE: &str = "2026-12-04";
const MODEL: &str = "gpt-oss-20b";
const FILE_PROMPT: &str = "The attached file shows one word. Reply with that word only.";

// ---------------------------------------------------------------- helpers

fn writer_clock() {
    let at: jiff::Timestamp = format!("{DATE}T10:00:00Z").parse().unwrap();
    am_store::testing::set_writer_clock(Some(Box::new(move || at)));
}

fn project(home: &Home) -> PathBuf {
    let root = home.dir.path().join("projects").join("probe-files");
    am_testkit::copy_tree(&am_testkit::fixture("projects/thinking-local"), &root);
    let name = "Delta";
    std::fs::write(
        root.join("seats").join("delta.md"),
        format!(
            "---\nschema_version: 2\nname: {name}\nrole: Writer\nteam: core\ndescription: Answers on qwen3-8b.\nmodel:\n  account: local-lmstudio\n  model: qwen3-8b\n---\nAnswer in as few words as the question needs.\n"
        ),
    )
    .unwrap();
    root.canonicalize().unwrap()
}

/// `models/capabilities.yaml` with `lines` set on `lmstudio › gpt-oss-20b`.
fn override_lmstudio(root: &Path, lines: &[&str]) {
    std::fs::create_dir_all(root.join("models")).unwrap();
    let mut text =
        format!("schema_version: 2\nmodels:\n  - provider: lmstudio\n    model: {MODEL}\n");
    for l in lines {
        text.push_str(&format!("    {l}\n"));
    }
    std::fs::write(root.join("models/capabilities.yaml"), text).unwrap();
}

fn layout(home: &Home, root: &Path) -> Option<RuntimeLayout> {
    let id = am_config::read_company(root).unwrap().project_id?;
    Some(home.places.base.project(&id))
}

fn reader(home: &Home, root: &Path) -> Option<Reader> {
    let l = layout(home, root)?;
    if !l.state_db().exists() {
        return None;
    }
    Some(Reader::open(&l.state_db()).unwrap())
}

fn probes(home: &Home, root: &Path) -> Vec<ProbeRow> {
    reader(home, root).map_or_else(Vec::new, |r| r.latest_probes().unwrap())
}

fn file_probes(home: &Home, root: &Path) -> Vec<FileProbeRow> {
    reader(home, root).map_or_else(Vec::new, |r| r.latest_file_probes().unwrap())
}

fn file_probe_of(home: &Home, root: &Path, chip: &str) -> Option<FileProbeRow> {
    file_probes(home, root)
        .into_iter()
        .find(|p| p.account_id == "local-lmstudio" && p.model == MODEL && p.chip == chip)
}

fn project_arg(root: &Path) -> String {
    root.to_string_lossy().into_owned()
}

async fn probe(
    home: &Home,
    keychain: &Arc<FakeSecretStore>,
    wire: &Arc<LocalWire>,
    root: &Path,
) -> Wired {
    let p = project_arg(root);
    on_wire(
        home,
        keychain,
        wire,
        &["probe", "local-lmstudio", MODEL, "--project", &p],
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
    w
}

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

fn json_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn chunk(delta: &str, finish: Option<&str>) -> String {
    let finish = finish.map_or("null".to_string(), |f| format!("\"{f}\""));
    format!(
        "data: {{\"id\":\"chatcmpl-probe\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"{MODEL}\",\"choices\":[{{\"index\":0,\"delta\":{delta},\"finish_reason\":{finish}}}]}}\n\n"
    )
}

fn tool_sse(name: &str, args: &str) -> String {
    let args = json_string(args);
    let mut s = chunk(
        &format!(
            "{{\"role\":\"assistant\",\"content\":null,\"tool_calls\":[{{\"index\":0,\"id\":\"call_probe_1\",\"type\":\"function\",\"function\":{{\"name\":\"{name}\",\"arguments\":\"\"}}}}]}}"
        ),
        None,
    );
    s.push_str(&chunk(
        &format!("{{\"tool_calls\":[{{\"index\":0,\"function\":{{\"arguments\":{args}}}}}]}}"),
        None,
    ));
    s.push_str(&chunk("{}", Some("tool_calls")));
    s.push_str("data: [DONE]\n\n");
    s
}

fn text_sse(text: &str) -> String {
    let content = json_string(text);
    let mut s = chunk(
        &format!("{{\"role\":\"assistant\",\"content\":{content}}}"),
        None,
    );
    s.push_str(&chunk("{}", Some("stop")));
    s.push_str("data: [DONE]\n\n");
    s
}

fn sse_answer(body: &str) -> Answer {
    Answer::body(200, "text/event-stream", body.as_bytes())
}

/// 2.7's two calls, both passing.
fn passing() -> Vec<Answer> {
    vec![
        sse_answer(&tool_sse("report_total", r#"{"total":5}"#)),
        sse_answer(&text_sse(r#"{"colour":"blue","count":3}"#)),
    ]
}

fn chat_hops(w: &Wired) -> Vec<&SeenHop> {
    w.hops.iter().filter(|h| h.url == LMS_CHAT).collect()
}

/// The app's fixture bytes, as the implementation ships them.
fn probe_file(name: &str) -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../templates/probe-files")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("the probe fixture {}: {e}", p.display()))
}

/// Standard base64 (the test's own encoder; no dependency).
fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

// ---------------------------------------------------------------- chips

/// `chips` prints the four file chips after 2.7's four: shipped facts read
/// known from the shipped list (a false fact "no"), an override reads
/// known from `models/capabilities.yaml`, a model in no file not known.
#[tokio::test]
async fn chips_show_the_four_file_chips() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home);
    override_lmstudio(&root, &["reads_office: true"]);

    let w = chips(&home, &keychain, &root).await;

    let gpt = block(&w, "local-lmstudio", MODEL);
    assert_eq!(gpt.len(), 8, "{gpt:?}");
    assert_eq!(
        gpt[4..].to_vec(),
        vec![
            "Reads PDF no ○ known (shipped model list)".to_string(),
            "Reads images no ○ known (shipped model list)".to_string(),
            "Reads office files ○ known (models/capabilities.yaml)".to_string(),
            "Reads audio no ○ known (shipped model list)".to_string(),
        ],
        "{}",
        w.all()
    );
    let qwen = block(&w, "local-lmstudio", "qwen3-8b");
    for label in [
        "Reads PDF",
        "Reads images",
        "Reads office files",
        "Reads audio",
    ] {
        assert_eq!(line(&qwen, label), format!("{label} not known"));
    }
    // Plan change C1: the Account id `anthropic` is not on this test's Mac,
    // so its provider is unknown and its facts read not known, as 2.7's
    // Tools chip in the same block does; the shipped Anthropic file facts
    // are pinned in am-config's `capabilities_file_inputs`.
    let haiku = block(&w, "anthropic", "claude-haiku-5-5");
    assert_eq!(line(&haiku, "Reads PDF"), "Reads PDF not known");
    assert_eq!(line(&haiku, "Tools"), "Tools not known");
}

// ---------------------------------------------------------------- probe

/// Row "File probe pass" (AC 4): an override `reads_images: true` gets a
/// third call carrying the PNG fixture as an `image_url` data URL with the
/// file prompt; answering "lantern" passes; exit 0; one file row, passed;
/// `chips` shows Reads images tested on the date for that pair only.
#[tokio::test]
async fn an_image_probe_that_names_the_word_marks_reads_images_tested() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home);
    override_lmstudio(&root, &["reads_images: true"]);
    let wire = LocalWire::new();
    let mut answers = passing();
    answers.push(sse_answer(&text_sse("It says lantern.")));
    wire.on_each(LMS_CHAT, answers);

    let w = probe(&home, &keychain, &wire, &root).await;

    assert_eq!(w.code, 0, "{}", w.all());
    assert!(w.all().contains("Reads images passed"), "{}", w.all());
    let chat = chat_hops(&w);
    assert_eq!(chat.len(), 3, "a third call: {:?}", w.urls());
    assert!(chat.iter().all(|h| !h.carries_a_credential()));
    let third = String::from_utf8_lossy(&chat[2].body).to_string();
    let url = format!("data:image/png;base64,{}", b64(&probe_file("word.png")));
    assert!(third.contains(&url), "the PNG fixture as a data URL");
    assert!(
        third.contains("\"image_url\""),
        "{}",
        &third[..third.len().min(400)]
    );
    assert!(third.contains(FILE_PROMPT), "the file prompt");
    for hop in &chat[..2] {
        let body = String::from_utf8_lossy(&hop.body);
        assert!(!body.contains("image_url"), "2.7's calls carry no file");
    }

    let row = file_probe_of(&home, &root, "images").expect("a file row");
    assert!(row.passed);
    assert_eq!(row.why, None);
    assert!(row.probed_at.starts_with(DATE), "{}", row.probed_at);
    assert_eq!(file_probes(&home, &root).len(), 1, "only the claimed chip");
    assert!(probes(&home, &root)[0].passed);

    let c = chips(&home, &keychain, &root).await;
    let gpt = block(&c, "local-lmstudio", MODEL);
    assert_eq!(
        line(&gpt, "Reads images"),
        format!("Reads images ✓ tested {DATE}")
    );
    assert_eq!(
        line(&gpt, "Reads PDF"),
        "Reads PDF no ○ known (shipped model list)"
    );
    let qwen = block(&c, "local-lmstudio", "qwen3-8b");
    assert_eq!(
        line(&qwen, "Reads images"),
        "Reads images not known",
        "another model"
    );
    am_store::testing::set_writer_clock(None);
}

/// Row "File probe miss": a reply without the word stores a failed file
/// row, prints "Reads images failed: …" in the app's words (not the
/// reply), exits 1, and the chip stays known.
#[tokio::test]
async fn an_image_probe_that_misses_the_word_stays_known() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home);
    override_lmstudio(&root, &["reads_images: true"]);
    let wire = LocalWire::new();
    let mut answers = passing();
    answers.push(sse_answer(&text_sse("A drawing of MISS-CANARY-5e2a.")));
    wire.on_each(LMS_CHAT, answers);

    let w = probe(&home, &keychain, &wire, &root).await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(
        w.all()
            .contains("Reads images failed: the reply did not name the word in the file."),
        "{}",
        w.all()
    );
    assert!(
        !w.all().contains("MISS-CANARY"),
        "no model text: {}",
        w.all()
    );
    let row = file_probe_of(&home, &root, "images").expect("a failed row");
    assert!(!row.passed);
    let why = row.why.unwrap_or_default();
    assert!(why.contains("did not name the word"), "{why}");
    assert!(!why.contains("MISS-CANARY"), "{why}");
    assert!(
        home.tree()
            .values()
            .all(|b| !String::from_utf8_lossy(b).contains("MISS-CANARY")),
        "the reply is kept nowhere"
    );

    let c = chips(&home, &keychain, &root).await;
    let gpt = block(&c, "local-lmstudio", MODEL);
    assert_eq!(
        line(&gpt, "Reads images"),
        "Reads images ○ known (models/capabilities.yaml)"
    );
    am_store::testing::set_writer_clock(None);
}

/// Row "File probe refused": LM Studio with an override `reads_pdf: true`;
/// the compatible adapter refuses the PDF fixture, so no third request is
/// sent and the PDF never leaves; `Reads PDF failed:` with the refusal's
/// words; a failed row; exit 1.
#[tokio::test]
async fn a_claimed_pdf_on_lm_studio_is_refused_before_any_byte() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home);
    override_lmstudio(&root, &["reads_pdf: true"]);
    let wire = LocalWire::new();
    wire.on_each(LMS_CHAT, passing());

    let w = probe(&home, &keychain, &wire, &root).await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(w.all().contains("Reads PDF failed:"), "{}", w.all());
    assert!(
        w.all().contains("word.pdf"),
        "the refusal names the file: {}",
        w.all()
    );
    let chat = chat_hops(&w);
    assert_eq!(chat.len(), 2, "no third request: {:?}", w.urls());
    let pdf = b64(&probe_file("word.pdf"));
    assert!(
        w.hops
            .iter()
            .all(|h| !String::from_utf8_lossy(&h.body).contains(&pdf[..40])),
        "the PDF is sent nowhere"
    );
    let row = file_probe_of(&home, &root, "pdf").expect("a failed row");
    assert!(!row.passed);
    assert!(
        row.why.unwrap_or_default().contains("word.pdf"),
        "the adapter's words"
    );
    am_store::testing::set_writer_clock(None);
}

/// Row "File probe HTTP 4xx": the server refusing the file (not 408/429)
/// is a failed row in the app's words, its body nowhere; exit 1.
#[tokio::test]
async fn a_server_refusing_the_file_is_a_failed_row() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home);
    override_lmstudio(&root, &["reads_images: true"]);
    let wire = LocalWire::new();
    let mut answers = passing();
    answers.push(Answer::json(
        400,
        r#"{"error":"BODY-CANARY-77aa: images are not supported"}"#,
    ));
    wire.on_each(LMS_CHAT, answers);

    let w = probe(&home, &keychain, &wire, &root).await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert!(
        w.all().contains("the server refused the file (HTTP 400)"),
        "{}",
        w.all()
    );
    assert!(!w.all().contains("BODY-CANARY"), "{}", w.all());
    let row = file_probe_of(&home, &root, "images").expect("a failed row");
    assert!(!row.passed);
    assert!(!row.why.unwrap_or_default().contains("BODY-CANARY"));
    am_store::testing::set_writer_clock(None);
}

/// Row "Audio claimed": an override `reads_audio: true` prints that audio
/// is not probed and stores no audio row; the chip stays known; no effect
/// on the exit code (2.7's two calls passed).
#[tokio::test]
async fn a_claimed_audio_chip_is_not_probed() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home);
    override_lmstudio(&root, &["reads_audio: true"]);
    let wire = LocalWire::new();
    wire.on_each(LMS_CHAT, passing());

    let w = probe(&home, &keychain, &wire, &root).await;

    assert_eq!(w.code, 0, "{}", w.all());
    assert!(w.all().contains("Reads audio not probed"), "{}", w.all());
    assert!(w.all().contains("stays known"), "{}", w.all());
    assert_eq!(chat_hops(&w).len(), 2, "no audio call: {:?}", w.urls());
    assert!(
        file_probe_of(&home, &root, "audio").is_none(),
        "no audio row"
    );
    let c = chips(&home, &keychain, &root).await;
    let gpt = block(&c, "local-lmstudio", MODEL);
    assert_eq!(
        line(&gpt, "Reads audio"),
        "Reads audio ○ known (models/capabilities.yaml)"
    );
    am_store::testing::set_writer_clock(None);
}

/// Row "Not judged": a network failure on the file call means nothing was
/// judged: nothing is stored at all (no tool, schema or file row); exit 1.
#[tokio::test]
async fn a_network_failure_on_the_file_call_stores_nothing() {
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home);
    override_lmstudio(&root, &["reads_images: true"]);
    let wire = LocalWire::new();
    // Two answers, then the URL refuses the connection.
    wire.on_each(LMS_CHAT, passing());

    let w = probe(&home, &keychain, &wire, &root).await;

    assert_eq!(w.code, 1, "{}", w.all());
    assert_eq!(chat_hops(&w).len(), 3, "the file call was tried");
    assert!(probes(&home, &root).is_empty(), "no probe row");
    assert!(file_probes(&home, &root).is_empty(), "no file row");
}

/// Row "No file claim": the shipped `gpt-oss-20b` claims no file chip, so
/// the probe is exactly 2.7's two calls, its output and exit code
/// unchanged, and no file row.
#[tokio::test]
async fn a_model_with_no_file_claim_makes_only_the_two_calls() {
    writer_clock();
    let home = home();
    let keychain = FakeSecretStore::new();
    let root = project(&home);
    let wire = LocalWire::new();
    wire.on_each(LMS_CHAT, passing());

    let w = probe(&home, &keychain, &wire, &root).await;

    assert_eq!(w.code, 0, "{}", w.all());
    assert_eq!(chat_hops(&w).len(), 2, "{:?}", w.urls());
    assert!(w.all().contains("Tool call passed"), "{}", w.all());
    assert!(w.all().contains("Schema output passed"), "{}", w.all());
    assert!(!w.all().contains("Reads "), "no file line: {}", w.all());
    assert!(file_probes(&home, &root).is_empty());
    assert_eq!(probes(&home, &root).len(), 1);
    am_store::testing::set_writer_clock(None);
}
