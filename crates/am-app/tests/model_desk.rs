//! Story 5.4 (R4; AD-15, AD-31; DR-181, DR-278, DR-279, DR-288): the seat
//! sheet's model desk, `am_app::model_desk`, called as am-server's routes
//! call it: the grouped picker, a pick on the Model or the Fallback slot
//! through the config writer, and "Test this model" on epic 2's probe. Each
//! test names its rows of the plan's I/O matrix.
//!
//! In process, over a synthetic project opened as the app opens it, with
//! am-e2e's scripted wire for this Mac's servers and `FakeEgress` for a
//! cloud Account. No network, no real server, canary keys only. Written
//! before the desk exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;

use am_api::{ModelGroupDto, ModelPickerDto, ModelRefDto, ModelRowDto};
use am_app::accounts::EgressFactory;
use am_app::config_edit::{self, Editor};
use am_app::model_desk::{ModelDeskParts, desk};
use am_app::runtime::{OpenRequest, Opened, Prompt, open_project};
use am_domain::net::EgressDirectory;
use am_domain::widening::WideningConsent;
use am_domain::{Actor, AuditSink, BoxFuture, EgressClient, EgressError, HttpResponse};
use am_engine::scheduler::UnsavedStop;
use am_net::{Hop, NetEgress, Seams, Transport};
use am_server::{
    ConfigEditor, EditRefusalKind, ModelDesk, ModelSlot, SetModelAsk, TestModelAsk, TestRefusalKind,
};
use am_store::{ApprovedDestination, GrantApproval, GrantReason, Store};
use am_testkit::{FakeEgress, FakeProjectIdentity, FakeSecretStore};
use tokio::sync::Semaphore;

#[path = "../../am-e2e/tests/trust/support/local_servers.rs"]
mod local_servers;

use local_servers::{
    Answer, Home, LMS_CHAT, LMS_LOADED, LMS_MODELS, LocalWire, Lookups, Recording, add_keyed,
    add_keyless, home, on_wire, typed,
};

#[path = "support/pasted.rs"]
mod pasted;

#[path = "support/key_names.rs"]
mod key_names;

use key_names::{CANARIES, files_under, places_of, refuses_a_key};
use pasted::{CONTROL_NAMES, ODD, ODD_NAMES, assert_suggests_value};

const LMSTUDIO: &str = "local-lmstudio";
const OLLAMA: &str = "local-ollama";
/// Loaded at 32,768 in the recorded LM Studio list, which says it reads
/// images; in no capabilities file.
const LOADED: &str = "google/gemma-4-e4b";
/// In the same list, not loaded.
const RESTING: &str = "qwen/qwen3.5-9b";
const FREE: &str = "Free (local)";
const SHIPPED: &str = "Known from the shipped model list";
const HAIKU: &str = "claude-haiku-5-5";
const MESSAGES: &str = "https://api.anthropic.com/v1/messages";
const KEY: &str = "canary-model-desk-cloud-4f1a";
const LOOPBACK: &str = "http://127.0.0.1:8080/v1";
const SCOUT: &str = "seats/scout.md";
const GOOD_JSON: &str = r#"{"colour":"blue","count":3}"#;
const PROSE: &str = "The total is five. PROSE-CANARY-54aa";

// ------------------------------------------------------------- the project

/// company.yaml in `currency`, with the default model `default` if any.
fn company(currency: &str, default: Option<(&str, &str)>) -> String {
    let default = default.map_or(String::new(), |(account, model)| {
        format!("default_model:\n  account: {account}\n  model: {model}\n")
    });
    format!(
        "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: {currency}\n{default}teams:\n  - id: core\n    name: Core team\n"
    )
}

/// A seat file; `more` is its other front matter lines.
fn seat(name: &str, role: &str, more: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: {name}\nrole: {role}\nteam: core\n{more}---\nDo the work.\n"
    )
}

fn model(account: &str, model: &str) -> String {
    format!("model:\n  account: {account}\n  model: {model}\n")
}

const USES: &str = "capabilities:\n  tables:\n    on: true\n";

struct Rig {
    home: Home,
    root: PathBuf,
    opened: Opened,
    editor: Arc<Editor>,
    desk: Arc<dyn ModelDesk>,
    secrets: Arc<Recording>,
    unsaved: UnsavedStop,
}

/// The desk over `files`, opened, with `egress` built from the Keychain the
/// desk is given.
fn rig(
    home: Home,
    keychain: &Arc<FakeSecretStore>,
    files: &[(&str, String)],
    egress: impl FnOnce(Arc<Recording>) -> EgressFactory,
) -> Rig {
    rig_holding(home, keychain, files, egress, UnsavedStop::default())
}

/// [`rig`], whose server holds once `unsaved` does (story 12.40).
fn rig_holding(
    home: Home,
    keychain: &Arc<FakeSecretStore>,
    files: &[(&str, String)],
    egress: impl FnOnce(Arc<Recording>) -> EgressFactory,
    unsaved: UnsavedStop,
) -> Rig {
    let root = home.dir.path().join("project");
    for (file, text) in files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let root = root.canonicalize().unwrap();
    let opened = open_project(
        &home.places,
        &FakeProjectIdentity::new("Test Mac"),
        &OpenRequest {
            root: root.clone(),
            confirm_move: false,
            take_over: false,
        },
        &mut Quiet,
    )
    .unwrap_or_else(|_| panic!("the project opens"));
    let store: Arc<Store> = Arc::new(opened.store.handle());
    let editor = config_edit::open(&root, &opened.store);
    let secrets = Recording::new(keychain);
    let desk = desk(ModelDeskParts {
        places: home.places.clone(),
        root: root.clone(),
        store,
        secrets: secrets.clone(),
        egress: egress(secrets.clone()),
        editor: editor.clone(),
        unsaved: unsaved.clone(),
    });
    Rig {
        home,
        root,
        opened,
        editor,
        desk,
        secrets,
        unsaved,
    }
}

struct Quiet;

impl Prompt for Quiet {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

/// The real egress client over a scripted wire.
fn over(transport: Arc<dyn Transport>) -> impl FnOnce(Arc<Recording>) -> EgressFactory {
    move |secrets| {
        Arc::new(
            move |directory: Arc<dyn EgressDirectory>, audit: Arc<dyn AuditSink>| {
                Arc::new(NetEgress::with_seams(
                    directory,
                    secrets.clone(),
                    audit,
                    Seams {
                        resolver: Arc::new(Lookups::default()),
                        transport: transport.clone(),
                        limits: am_net::Limits::default(),
                    },
                )) as Arc<dyn EgressClient>
            },
        )
    }
}

fn faked(fake: &Arc<FakeEgress>) -> impl FnOnce(Arc<Recording>) -> EgressFactory {
    let fake = fake.clone();
    move |_| {
        Arc::new(move |_: Arc<dyn EgressDirectory>, _: Arc<dyn AuditSink>| {
            fake.clone() as Arc<dyn EgressClient>
        })
    }
}

/// A project of one seat, `scout`, over this Mac's servers.
fn local_rig(wire: &Arc<LocalWire>, scout: String, more: &[(&str, String)]) -> Rig {
    let mut files = vec![("company.yaml", company("EUR", None)), (SCOUT, scout)];
    for (file, text) in more {
        files.retain(|(f, _)| f != file);
        files.push((file, text.clone()));
    }
    rig(home(), &FakeSecretStore::new(), &files, over(wire.clone()))
}

/// The day the tests test on, in the words the picker shows.
fn on_4_december() {
    let at: jiff::Timestamp = "2026-12-04T10:00:00Z".parse().unwrap();
    am_store::testing::set_writer_clock(Some(Box::new(move || at)));
    am_app::runtime::testing::display_zone(Some("UTC"));
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn agent() -> Actor {
    Actor::Seat {
        seat: "scout".into(),
        step: "s1".into(),
        run: uuid::Uuid::nil(),
    }
}

impl Rig {
    async fn picker(&self, seat: &str) -> ModelPickerDto {
        self.desk
            .models(seat)
            .await
            .expect("the picker reads")
            .expect("the seat is there")
    }

    fn text(&self, file: &str) -> String {
        std::fs::read_to_string(self.root.join(file)).unwrap()
    }

    fn sha(&self, file: &str) -> String {
        am_config::sha256_hex(&std::fs::read(self.root.join(file)).unwrap())
    }

    fn ask(&self, slot: ModelSlot, choice: Option<(&str, &str)>) -> SetModelAsk {
        SetModelAsk {
            seat: "scout".into(),
            slot,
            choice: choice.map(|(account, model)| ModelRefDto {
                account: account.into(),
                model: model.into(),
            }),
            before_sha256: self.sha(SCOUT),
        }
    }

    /// History's entries of the seat's file, newest first: (who, kind).
    fn history(&self) -> Vec<(String, String)> {
        let all = self.editor.history().unwrap().entries;
        all.into_iter()
            .filter(|e| e.file == SCOUT)
            .map(|e| (e.who, e.kind))
            .collect()
    }

    fn probes(&self) -> usize {
        let reader = self.opened.store.reader().unwrap();
        reader.latest_probes().unwrap().len()
    }

    /// The owner approves the project's files and `destinations`.
    fn approve(&self, destinations: Vec<ApprovedDestination>) {
        self.opened
            .store
            .writer()
            .approve_grant_set_with_destinations(
                am_domain::HumanActor::new("owner", "Owner").into(),
                GrantApproval {
                    reason: GrantReason::FirstLoad,
                    files: am_config::grant_files(&self.root),
                    outside_edits: Vec::new(),
                    widened: Vec::new(),
                },
                destinations,
            )
            .expect("the owner approves");
    }
}

fn test_ask(account: &str, model: &str, cost: &str) -> TestModelAsk {
    TestModelAsk {
        seat: "scout".into(),
        account: account.into(),
        model: model.into(),
        cost: cost.into(),
    }
}

fn group<'a>(p: &'a ModelPickerDto, account: &str) -> &'a ModelGroupDto {
    p.groups
        .iter()
        .find(|g| g.account == account)
        .unwrap_or_else(|| panic!("no group {account}: {:?}", p.groups))
}

fn row<'a>(p: &'a ModelPickerDto, account: &str, model: &str) -> &'a ModelRowDto {
    let g = group(p, account);
    g.rows
        .iter()
        .find(|r| r.model == model)
        .unwrap_or_else(|| panic!("no row {account} › {model}: {:?}", g.rows))
}

/// `(mark, source)` of the chip whose words begin with `label`.
fn chip(row: &ModelRowDto, label: &str) -> Option<(String, String)> {
    row.chips
        .iter()
        .find(|c| c.words.starts_with(label))
        .map(|c| (c.mark.clone(), c.source.clone()))
}

fn known(source: &str) -> Option<(String, String)> {
    Some(("known".into(), source.into()))
}

fn struggles(row: &ModelRowDto) -> bool {
    row.warnings
        .iter()
        .any(|w| w.starts_with("May struggle with tool calls"))
}

fn capabilities(provider: &str, model: &str, facts: &str) -> (&'static str, String) {
    (
        "models/capabilities.yaml",
        format!(
            "schema_version: 2\nmodels:\n  - provider: {provider}\n    model: {model}\n{facts}"
        ),
    )
}

// ------------------------------------------------------- scripted answers

fn json_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn chunk(delta: &str, finish: Option<&str>) -> String {
    let finish = finish.map_or("null".to_string(), |f| format!("\"{f}\""));
    format!(
        "data: {{\"id\":\"chatcmpl-probe\",\"object\":\"chat.completion.chunk\",\"created\":1795000000,\"model\":\"m\",\"choices\":[{{\"index\":0,\"delta\":{delta},\"finish_reason\":{finish}}}]}}\n\n"
    )
}

fn sse(chunks: &[String]) -> Answer {
    let body = format!("{}data: [DONE]\n\n", chunks.concat());
    Answer::body(200, "text/event-stream", body.as_bytes())
}

fn tool_call() -> Answer {
    let args = json_string(r#"{"total":5}"#);
    sse(&[
        chunk(
            "{\"role\":\"assistant\",\"content\":null,\"tool_calls\":[{\"index\":0,\"id\":\"call_probe_1\",\"type\":\"function\",\"function\":{\"name\":\"report_total\",\"arguments\":\"\"}}]}",
            None,
        ),
        chunk(
            &format!("{{\"tool_calls\":[{{\"index\":0,\"function\":{{\"arguments\":{args}}}}}]}}"),
            None,
        ),
        chunk("{}", Some("tool_calls")),
    ])
}

fn says(text: &str) -> Answer {
    sse(&[
        chunk(
            &format!(
                "{{\"role\":\"assistant\",\"content\":{}}}",
                json_string(text)
            ),
            None,
        ),
        chunk("{}", Some("stop")),
    ])
}

/// How many chat calls LM Studio got.
fn chats(wire: &LocalWire) -> usize {
    wire.hops().iter().filter(|h| h.url == LMS_CHAT).count()
}

// ------------------------------------------------------------- the picker

/// Row "Local first": both of this Mac's servers, a keyless loopback
/// Account `zed`, then the cloud Account `abc`. An OpenAI-compatible group
/// takes a typed model; Anthropic's does not.
#[tokio::test]
async fn accounts_on_this_mac_come_first() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "abc", "anthropic", None, KEY).await;
    add_keyless(&home, &keychain, "zed", LOOPBACK).await;
    let files = [
        ("company.yaml", company("EUR", None)),
        (SCOUT, seat("Scout", "Analyst", "")),
    ];
    let r = rig(home, &keychain, &files, over(LocalWire::both_running()));
    let p = r.picker("scout").await;
    let got: Vec<(&str, bool, bool)> = p
        .groups
        .iter()
        .map(|g| (g.account.as_str(), g.on_this_mac, g.typed))
        .collect();
    assert_eq!(
        got,
        [
            (LMSTUDIO, true, false),
            (OLLAMA, true, false),
            ("zed", true, true),
            ("abc", false, false),
        ]
    );
    assert_eq!(group(&p, LMSTUDIO).label, "LM Studio");
    assert_eq!(group(&p, LMSTUDIO).words, None);
    let listed: Vec<&str> = group(&p, LMSTUDIO)
        .rows
        .iter()
        .map(|r| r.model.as_str())
        .collect();
    assert!(listed.contains(&LOADED) && listed.contains(&RESTING));
    assert!(
        !listed.iter().any(|m| m.contains("embedding")),
        "{listed:?}"
    );
    assert_eq!(row(&p, LMSTUDIO, LOADED).cost, FREE);
    assert_eq!(p.before_sha256, r.sha(SCOUT));
    assert_eq!((p.seat_name.as_str(), p.human), ("Scout", false));
}

/// Row "Local first", its error: a server that does not answer keeps its
/// group, with no rows and words that say so; nothing else is lost.
#[tokio::test]
async fn a_server_that_is_down_keeps_its_group() {
    let wire = LocalWire::new();
    wire.on(LMS_MODELS, Answer::fixture(LMS_LOADED));
    let r = local_rig(&wire, seat("Scout", "Analyst", ""), &[]);
    let p = r.picker("scout").await;
    let down = group(&p, OLLAMA);
    assert!(down.rows.is_empty(), "{:?}", down.rows);
    assert!(down.words.as_deref().is_some_and(|w| !w.is_empty()));
    assert!(!group(&p, LMSTUDIO).rows.is_empty());
}

/// Row "Known facts" (DR-278, DR-279): a model that no seat names and no
/// price holds is a row of each Account of its provider, with the shipped
/// list's facts and no guessed Context.
#[tokio::test]
async fn shipped_facts_reach_each_account_of_the_provider() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "first", "anthropic", None, KEY).await;
    add_keyed(&home, &keychain, "second", "anthropic", None, KEY).await;
    let files = [
        ("company.yaml", company("EUR", None)),
        (SCOUT, seat("Scout", "Analyst", "")),
    ];
    let r = rig(home, &keychain, &files, over(LocalWire::new()));
    let p = r.picker("scout").await;
    for account in ["first", "second"] {
        let row = row(&p, account, HAIKU);
        for label in ["Tools", "Structured output", "Reads PDF", "Reads images"] {
            assert_eq!(chip(row, label), known(SHIPPED), "{account} {label}");
        }
        assert_eq!(chip(row, "Context"), None, "no window is guessed");
        assert_eq!(row.files, None, "it reads files");
    }
}

/// The project's own capabilities file wins, and its facts say so.
#[tokio::test]
async fn the_projects_facts_win_over_the_shipped_ones() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "first", "anthropic", None, KEY).await;
    let files = [
        ("company.yaml", company("EUR", None)),
        (SCOUT, seat("Scout", "Analyst", "")),
        capabilities(
            "anthropic",
            HAIKU,
            "    context_window: 65536\n    reads_images: false\n",
        ),
    ];
    let r = rig(home, &keychain, &files, over(LocalWire::new()));
    let p = r.picker("scout").await;
    let row = row(&p, "first", HAIKU);
    assert_eq!(
        chip(row, "Context 65,536"),
        known("Known from models/capabilities.yaml")
    );
    assert_eq!(chip(row, "Reads images"), None, "a no is not a chip");
    assert_eq!(chip(row, "Reads PDF"), known(SHIPPED));
}

/// Rows "Loaded context" and "Text-only model": LM Studio's own list gives
/// the loaded window; its word that a model reads images is no file chip.
#[tokio::test]
async fn the_loaded_window_is_a_chip_and_a_servers_vision_is_not() {
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", ""),
        &[],
    );
    let p = r.picker("scout").await;
    let loaded = row(&p, LMSTUDIO, LOADED);
    let words: Vec<&str> = loaded.chips.iter().map(|c| c.words.as_str()).collect();
    assert!(words.contains(&"Context 32,768 (loaded)"), "{words:?}");
    assert_eq!(
        chip(loaded, "Context"),
        known("Known from LM Studio's own list")
    );
    assert!(!words.iter().any(|w| w.starts_with("Reads")), "{words:?}");
    assert_eq!(loaded.files.as_deref(), Some("Files: text only"));

    let resting = row(&p, LMSTUDIO, RESTING);
    assert!(
        !resting.chips.iter().any(|c| c.words.contains("loaded")),
        "{:?}",
        resting.chips
    );
}

/// Row "Tool warning": a seat that uses a capability is warned about a local
/// model whose tool calls are not tested here, or are known not to work;
/// a seat that uses none is not.
#[tokio::test]
async fn an_untested_local_model_warns_a_seat_that_uses_tools() {
    // Folder access is on by default (AD-46), so a seat without any says so.
    let none = "capabilities:\n  folder_access:\n    on: false\n";
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", USES),
        &[
            ("seats/plain.md", seat("Plain", "Analyst", none)),
            capabilities("lmstudio", RESTING, "    tools: false\n"),
        ],
    );
    let p = r.picker("scout").await;
    assert!(struggles(row(&p, LMSTUDIO, LOADED)), "not tested here");
    assert!(struggles(row(&p, LMSTUDIO, RESTING)), "known not to work");
    let warned = &row(&p, LMSTUDIO, LOADED).warnings;
    assert!(warned.iter().any(|w| w.contains("Scout")), "{warned:?}");
    let plain = r.picker("plain").await;
    assert!(!struggles(row(&plain, LMSTUDIO, LOADED)));
    assert!(!struggles(row(&plain, LMSTUDIO, RESTING)));
}

/// Row "Unpriced cloud" (DR-181): the row says so and why a run refuses it,
/// has no test cost and says why it cannot be tested. It is still a row.
#[tokio::test]
async fn a_cloud_model_with_no_price_says_so() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "cloud", "anthropic", None, KEY).await;
    let files = [
        ("company.yaml", company("USD", None)),
        (SCOUT, seat("Scout", "Analyst", "")),
    ];
    let r = rig(home, &keychain, &files, over(LocalWire::new()));
    let p = r.picker("scout").await;
    let row = row(&p, "cloud", HAIKU);
    assert_eq!(row.cost, "No price known");
    assert!(
        row.warnings
            .iter()
            .any(|w| w.contains("models/prices.yaml")),
        "{:?}",
        row.warnings
    );
    assert_eq!(row.test_cost, None);
    assert!(row.test_blocked.as_deref().is_some_and(|w| !w.is_empty()));
}

/// Row "Company default": a seat with no model shows the default, named as
/// such, and nothing is written.
#[tokio::test]
async fn a_seat_with_no_model_shows_the_company_default() {
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", ""),
        &[("company.yaml", company("EUR", Some((LMSTUDIO, LOADED))))],
    );
    let before = r.text(SCOUT);
    let p = r.picker("scout").await;
    assert_eq!(p.source.as_deref(), Some("company-default"));
    let current = p.current.as_ref().expect("the default");
    assert_eq!(
        (current.account.as_str(), current.model.as_str()),
        (LMSTUDIO, LOADED)
    );
    let label = p.current_label.as_deref().unwrap();
    assert!(
        label.contains("LM Studio") && label.contains(LOADED),
        "{label}"
    );
    assert_eq!(r.text(SCOUT), before, "reading writes nothing");
    assert!(r.history().is_empty());
}

/// Row "Company default", its error: with no default either, there is no
/// current model and resolution's warning says what to do.
#[tokio::test]
async fn a_seat_with_no_model_and_no_default_is_told() {
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", ""),
        &[],
    );
    let p = r.picker("scout").await;
    assert_eq!(p.current, None);
    assert_eq!(p.current_label, None);
    assert_eq!(p.source, None);
    let want = "Scout has no model and the company has no default model; choose one for it.";
    assert!(p.warnings.iter().any(|w| w == want), "{:?}", p.warnings);
}

/// A seat's own model is `seat`, and its fallbacks are named in order.
#[tokio::test]
async fn a_seats_own_model_and_fallbacks_are_shown() {
    let own = format!(
        "{}fallback:\n  - account: {OLLAMA}\n    model: qwen3.5:4b\n",
        model(LMSTUDIO, LOADED)
    );
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", &own),
        &[],
    );
    let p = r.picker("scout").await;
    assert_eq!(p.source.as_deref(), Some("seat"));
    assert_eq!(p.current.as_ref().unwrap().model, LOADED);
    assert_eq!(p.fallback.len(), 1);
    assert_eq!(p.fallback[0].model, "qwen3.5:4b");
    assert!(p.fallback[0].label.contains("Ollama"));
    assert_eq!(p.review, None, "a model on this Mac needs no approval");
}

/// Story 12.49 (security review), story 12.67 (4): the picker's JSON for a
/// seat whose file holds a key as its model and its fallback shows it nowhere.
/// The page finds the value in use by the marker.
#[tokio::test]
async fn the_picker_does_not_show_a_key_shaped_name() {
    // A project with the first, a whole key, does not load.
    for canary in &CANARIES[1..] {
        for account in [LMSTUDIO, OLLAMA] {
            let own = format!(
                "model:\n  account: {account}\n  model: \"{canary}\"\nfallback:\n  - account: {account}\n    model: \"{canary}\"\n"
            );
            let r = local_rig(
                &LocalWire::both_running(),
                seat("Scout", "Analyst", &own),
                &[],
            );
            let p = r.picker("scout").await;
            assert!(
                p.warnings
                    .iter()
                    .any(|w| w.contains("does not list [redacted]")),
                "{:?}",
                p.warnings
            );
            let json = serde_json::to_string(&p).unwrap();
            assert!(!json.contains("Q7z"), "{json}");
            assert!(!json.contains("ollama pull"), "{json}");
            assert_eq!(p.current.as_ref().unwrap().model, HIDDEN);
            assert_eq!(p.fallback[0].model, HIDDEN);
        }
    }
}

/// What the picker says for a key-shaped name.
const HIDDEN: &str = "[redacted]";

/// Story 12.67 (4): the names of an Account's rows come from every file of the
/// project. Hidden ones are one row, which the page finds as the current one.
#[tokio::test]
async fn hidden_names_of_an_account_are_one_row() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyless(&home, &keychain, "box", LOOPBACK).await;
    let own = "model:\n  account: box\n  model: \"sk-Q7zcanary9\"\nfallback:\n  - account: box\n    model: \"vendor/sk-Q7zcanary9\"\n  - account: box\n    model: real-model\n";
    let files = [
        ("company.yaml", company("EUR", None)),
        (SCOUT, seat("Scout", "Analyst", "")),
    ];
    let r = rig(home, &keychain, &files, over(LocalWire::new()));
    // A project that holds such a default does not open: edited afterwards.
    let default = company("EUR", Some(("box", "Q7z4canary8Kd02w9KxTm31PbV5canar")));
    std::fs::write(r.root.join("company.yaml"), default).unwrap();
    std::fs::write(r.root.join(SCOUT), seat("Scout", "Analyst", own)).unwrap();
    let (file, facts) = capabilities(
        "openai-compatible",
        "sk-Q7zcanary9",
        "    context_window: 65536\n",
    );
    std::fs::create_dir_all(r.root.join("models")).unwrap();
    std::fs::write(r.root.join(file), facts).unwrap();
    let p = r.picker("scout").await;
    let json = serde_json::to_string(&p).unwrap();
    assert!(!json.contains("Q7z"), "{json}");
    let mut names: Vec<&str> = group(&p, "box")
        .rows
        .iter()
        .map(|r| r.model.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, [HIDDEN, "real-model"]);
    // The row is the current model's own, not another hidden one's.
    let current = p.current.as_ref().unwrap();
    assert_eq!(row(&p, "box", HIDDEN), current);
    assert_eq!(
        chip(current, "Context 65,536"),
        known("Known from models/capabilities.yaml")
    );
}

/// Story 12.67 (4): the marker is no model's name. A pick or a test of it is
/// refused in the words for a key, and the file keeps what it had.
#[tokio::test]
async fn the_marker_is_not_picked_or_tested() {
    let own = model(LMSTUDIO, LOADED);
    let wire = LocalWire::both_running();
    let r = local_rig(&wire, seat("Scout", "Analyst", &own), &[]);
    let before = r.text(SCOUT);
    for slot in [ModelSlot::Model, ModelSlot::Fallback] {
        for name in [HIDDEN, "vendor/[redacted]"] {
            let ask = r.ask(slot, Some((LMSTUDIO, name)));
            let plan = r.desk.plan_set(&ask).unwrap_err();
            let set = r.desk.set(owner(), ask, None).unwrap_err();
            for e in [plan, set] {
                assert_eq!(e.kind, EditRefusalKind::Invalid, "{}", e.words);
                refuses_a_key(&e.words, "sk-Q7zcanary9");
            }
        }
    }
    let hops = wire.hops().len();
    let e = r
        .desk
        .test(owner(), test_ask(LMSTUDIO, HIDDEN, FREE))
        .await
        .expect_err("refused");
    assert_eq!(e.kind, TestRefusalKind::Refused, "{}", e.words);
    refuses_a_key(&e.words, "sk-Q7zcanary9");
    assert_eq!(wire.hops().len(), hops, "nothing is sent");
    assert_eq!(r.probes(), 0);
    assert_eq!(r.text(SCOUT), before);
    assert!(r.history().is_empty());
}

/// Story 12.67 (4): a save of the card that leaves the model alone does not
/// touch it. The writer refuses every save of a file that holds a key, and
/// does not show it.
#[tokio::test]
async fn a_save_of_the_card_leaves_a_hidden_model_as_it_is() {
    let own = format!("model:\n  account: {LMSTUDIO}\n  model: \"sk-Q7zcanary9\"\n");
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", &own),
        &[],
    );
    let saved = r.editor.edit(
        owner(),
        "scout",
        "instructions",
        "Other words.",
        &r.sha(SCOUT),
    );
    let e = saved.expect_err("the file holds a key");
    assert!(e.words.contains("secret-looking value"), "{}", e.words);
    assert!(!e.words.contains("Q7z"), "{}", e.words);
    let text = r.text(SCOUT);
    assert!(text.contains(&own), "{text}");
    assert!(!text.contains(HIDDEN), "{text}");
}

/// Row "Human seat": no groups and no model. A seat there is not is `None`.
#[tokio::test]
async fn a_human_seat_has_no_models() {
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Human seat", ""),
        &[],
    );
    let p = r.picker("scout").await;
    assert!(p.human);
    assert!(p.groups.is_empty(), "{:?}", p.groups);
    assert_eq!(p.current, None);
    assert!(r.desk.models("nobody").await.unwrap().is_none());
}

/// RULE-20: with an empty Keychain and only this Mac's servers, the picker,
/// a pick and a test all work, and the Keychain is never asked.
#[tokio::test]
async fn this_macs_models_need_no_keychain() {
    let wire = LocalWire::both_running();
    wire.on_each(LMS_CHAT, vec![tool_call(), says(GOOD_JSON)]);
    let r = local_rig(&wire, seat("Scout", "Analyst", ""), &[]);
    r.picker("scout").await;
    let ask = r.ask(ModelSlot::Model, Some((LMSTUDIO, LOADED)));
    r.desk.set(owner(), ask, None).unwrap();
    let done = r
        .desk
        .test(owner(), test_ask(LMSTUDIO, LOADED, FREE))
        .await
        .unwrap();
    assert!(done.passed, "{:?}", done.lines);
    assert!(r.secrets.calls().is_empty(), "{:?}", r.secrets.calls());
}

// --------------------------------------------------------------- the pick

/// Row "Pick local" (acceptance 1): a warned row can be picked; the file
/// changes, History reads You, and Undo gives the old bytes.
#[tokio::test]
async fn a_warned_local_pick_is_saved_and_undone() {
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", USES),
        &[],
    );
    let before = r.text(SCOUT);
    assert!(struggles(row(&r.picker("scout").await, LMSTUDIO, LOADED)));
    let ask = r.ask(ModelSlot::Model, Some((LMSTUDIO, LOADED)));
    let plan = r.desk.plan_set(&ask).unwrap();
    assert!(plan.widenings.is_empty(), "{:?}", plan.widenings);
    assert_eq!(r.text(SCOUT), before, "a plan writes nothing");

    let done = r.desk.set(owner(), ask, None).unwrap();
    assert_eq!(done.review, None);
    assert_eq!(done.edited.sha256, r.sha(SCOUT));
    assert!(r.text(SCOUT).contains(&model(LMSTUDIO, LOADED)));
    assert_eq!(r.history(), [("You".to_string(), "edit".to_string())]);
    let p = r.picker("scout").await;
    assert_eq!(p.source.as_deref(), Some("seat"));

    r.editor.undo(owner(), None).unwrap();
    assert_eq!(r.text(SCOUT), before, "the old bytes");
}

/// Row "Pick local", its error: an old hash, or a file changed outside the
/// app, is `Changed`, and nothing is written.
#[tokio::test]
async fn a_pick_on_a_changed_file_is_refused() {
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", ""),
        &[],
    );
    let mut old = r.ask(ModelSlot::Model, Some((LMSTUDIO, LOADED)));
    old.before_sha256 = "0".repeat(64);
    let e = r.desk.set(owner(), old, None).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Changed, "{}", e.words);

    let read = r.ask(ModelSlot::Model, Some((LMSTUDIO, LOADED)));
    let theirs = r.text(SCOUT).replace("Do the work.", "Do other work.");
    std::fs::write(r.root.join(SCOUT), &theirs).unwrap();
    let e = r.desk.set(owner(), read, None).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Changed, "{}", e.words);
    // Even at the new bytes' hash: the outside change waits for Reload.
    let now = r.ask(ModelSlot::Model, Some((LMSTUDIO, LOADED)));
    let e = r.desk.set(owner(), now, None).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Changed, "{}", e.words);
    assert_eq!(r.text(SCOUT), theirs, "never overwritten");
}

/// Acceptance 6: an instruction edit and a pick one after the other each
/// build on the hash the last one gave; neither meets a false change.
#[tokio::test]
async fn an_instruction_edit_and_a_pick_follow_each_other() {
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", ""),
        &[],
    );
    let edit = |text: &str, sha: &str| {
        r.editor
            .edit(owner(), "scout", "instructions", text, sha)
            .unwrap_or_else(|e| panic!("{}", e.words))
            .sha256
    };
    let sha = edit("First words.", &r.sha(SCOUT));
    let mut ask = r.ask(ModelSlot::Model, Some((LMSTUDIO, LOADED)));
    ask.before_sha256 = sha;
    let done = r
        .desk
        .set(owner(), ask, None)
        .unwrap_or_else(|e| panic!("{}", e.words));
    edit("Second words.", &done.edited.sha256);
    let text = r.text(SCOUT);
    assert!(text.contains("Second words.") && text.contains(LOADED));
}

/// Rows "Pick cloud" and "Unrecorded destination": the plan holds the
/// writer's sentence; without a consent to that list nothing is written;
/// with it the pick applies, and the picker says the Account's destination
/// was never reviewed.
#[tokio::test]
async fn a_cloud_pick_needs_the_consent_to_its_widening() {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "cloud", "anthropic", None, KEY).await;
    let files = [
        ("company.yaml", company("EUR", None)),
        (SCOUT, seat("Scout", "Analyst", "")),
    ];
    let r = rig(home, &keychain, &files, over(LocalWire::both_running()));
    let before = r.text(SCOUT);
    let ask = r.ask(ModelSlot::Model, Some(("cloud", HAIKU)));
    let plan = r.desk.plan_set(&ask).unwrap();
    let sentences: Vec<&str> = plan.widenings.iter().map(|w| w.sentence.as_str()).collect();
    assert_eq!(sentences, ["Lets seat scout call the Account cloud."]);
    assert!(plan.diff.contains("cloud"), "{}", plan.diff);

    for consent in [None, Some(WideningConsent::listed(&[]))] {
        let e = r.desk.set(owner(), ask.clone(), consent).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    }
    assert_eq!(r.text(SCOUT), before);
    assert!(r.history().is_empty());

    let consent = WideningConsent::listed(&plan.widenings);
    let done = r.desk.set(owner(), ask, Some(consent)).unwrap();
    assert!(r.text(SCOUT).contains(&model("cloud", HAIKU)));
    let review = done.review.expect("its destination is not recorded");
    assert!(!review.is_empty() && !review.contains(KEY));
    assert!(r.picker("scout").await.review.is_some());
}

/// Row "Fallback": a pick replaces the first of two and keeps the second;
/// an empty choice removes the first; the model slot cannot be emptied.
#[tokio::test]
async fn the_fallback_slot_changes_the_first_only() {
    let two = format!(
        "{}fallback:\n  - account: {OLLAMA}\n    model: qwen3.5:4b\n  - account: {OLLAMA}\n    model: qwen3.8:27b\n",
        model(LMSTUDIO, LOADED)
    );
    let r = local_rig(
        &LocalWire::both_running(),
        seat("Scout", "Analyst", &two),
        &[],
    );
    let pick = r.ask(ModelSlot::Fallback, Some((LMSTUDIO, RESTING)));
    r.desk.set(owner(), pick, None).unwrap();
    let p = r.picker("scout").await;
    let named: Vec<&str> = p.fallback.iter().map(|f| f.model.as_str()).collect();
    assert_eq!(named, [RESTING, "qwen3.8:27b"]);

    r.desk
        .set(owner(), r.ask(ModelSlot::Fallback, None), None)
        .unwrap();
    let p = r.picker("scout").await;
    let named: Vec<&str> = p.fallback.iter().map(|f| f.model.as_str()).collect();
    assert_eq!(named, ["qwen3.8:27b"]);
    assert_eq!(p.current.unwrap().model, LOADED, "the model is untouched");

    let before = r.text(SCOUT);
    assert!(
        r.desk
            .set(owner(), r.ask(ModelSlot::Model, None), None)
            .is_err()
    );
    assert_eq!(r.text(SCOUT), before);
}

const PLAIN: &str = "seats/plain.md";

/// Scout and Plain with the cloud Account on this Mac; Scout's front matter
/// holds `more`.
async fn clouded(more: &str) -> Rig {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "cloud", "anthropic", None, KEY).await;
    let files = [
        ("company.yaml", company("EUR", None)),
        (SCOUT, seat("Scout", "Analyst", more)),
        (PLAIN, seat("Plain", "Analyst", "")),
    ];
    rig(home, &keychain, &files, over(LocalWire::both_running()))
}

impl Rig {
    fn write(&self, seat: &str, text: &str) {
        let sha = self.sha(&format!("seats/{seat}.md"));
        self.editor
            .edit(owner(), seat, "instructions", text, &sha)
            .unwrap_or_else(|e| panic!("{}", e.words));
    }

    /// The next Undo (or redo), confirmed.
    fn put_back(&self, redo: bool) {
        let plan = self.editor.plan_undo(None, redo).unwrap();
        assert!(
            plan.widenings[0].sentence.contains("Account cloud"),
            "{:?}",
            plan.widenings
        );
        let consent = WideningConsent::listed(&plan.widenings);
        self.editor
            .undo_confirmed(owner(), &plan.entry, redo, &consent)
            .unwrap_or_else(|e| panic!("{}", e.words));
    }

    /// The pick, confirmed when it widens.
    fn pick(&self, slot: ModelSlot, choice: Option<(&str, &str)>) {
        let ask = self.ask(slot, choice);
        let plan = self.desk.plan_set(&ask).unwrap();
        let consent =
            (!plan.widenings.is_empty()).then(|| WideningConsent::listed(&plan.widenings));
        self.desk
            .set(owner(), ask, consent)
            .unwrap_or_else(|e| panic!("{}", e.words));
    }
}

/// Story 5.10 (owner, 2026-12-30): an Undo that would name a cloud Account
/// again is written only with the consent to its own sentences; until then
/// it stays the next one, and the older edits follow it.
#[tokio::test]
async fn an_undo_that_names_a_cloud_account_again_is_confirmed() {
    let fallback = "fallback:\n  - account: cloud\n    model: claude-haiku-5-5\n";
    for (more, slot, choice) in [
        (
            model("cloud", HAIKU),
            ModelSlot::Model,
            Some((LMSTUDIO, LOADED)),
        ),
        (fallback.to_string(), ModelSlot::Fallback, None),
    ] {
        let r = clouded(&more).await;
        let plain = r.text(PLAIN);
        r.write("plain", "Other words.");
        r.write("scout", "New words.");
        let written = r.text(SCOUT);
        r.pick(slot, choice);
        let picked = r.text(SCOUT);

        let e = r.editor.undo(owner(), None).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
        assert_eq!(r.text(SCOUT), picked, "nothing is written");
        r.put_back(false);
        assert_eq!(r.text(SCOUT), written);

        r.editor.undo(owner(), None).unwrap();
        assert_ne!(r.text(SCOUT), written, "the older edit is undone");
        r.editor.undo(owner(), None).unwrap();
        assert_eq!(r.text(PLAIN), plain);
    }
}

/// The same for a redo of a confirmed cloud pick that was undone.
#[tokio::test]
async fn a_redo_that_names_a_cloud_account_again_is_confirmed() {
    let r = clouded("").await;
    r.pick(ModelSlot::Model, Some(("cloud", HAIKU)));
    let picked = r.text(SCOUT);
    r.write("plain", "Other words.");
    let plain = r.text(PLAIN);
    r.editor.undo(owner(), None).unwrap();
    r.editor.undo(owner(), None).unwrap();
    // The pick was undone last, so Redo meets it first.
    let e = r.editor.redo(owner()).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    r.put_back(true);
    assert_eq!(r.text(SCOUT), picked);
    r.editor.redo(owner()).unwrap();
    assert_eq!(r.text(PLAIN), plain, "the other edit is put back");
}

/// Only a person sets or tests: an agent is refused, nothing is written and
/// nothing is sent.
#[tokio::test]
async fn an_agent_neither_sets_nor_tests() {
    let wire = LocalWire::both_running();
    let r = local_rig(&wire, seat("Scout", "Analyst", ""), &[]);
    let before = r.text(SCOUT);
    let ask = r.ask(ModelSlot::Model, Some((LMSTUDIO, LOADED)));
    let e = r.desk.set(agent(), ask, None).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    let e = r
        .desk
        .test(agent(), test_ask(LMSTUDIO, LOADED, FREE))
        .await
        .unwrap_err();
    assert_eq!(e.kind, TestRefusalKind::Refused, "{}", e.words);
    assert_eq!(r.text(SCOUT), before);
    assert_eq!(chats(&wire), 0);
}

// --------------------------------------------------------------- the test

/// Row "Test passes" (acceptance 2): both calls and the claimed image
/// fixture pass; the three chips are tested with the date, for that Account
/// and model only, and the tool warning goes.
#[tokio::test]
async fn a_passing_test_marks_that_pair_tested() {
    on_4_december();
    let wire = LocalWire::both_running();
    wire.on_each(
        LMS_CHAT,
        vec![tool_call(), says(GOOD_JSON), says("LANTERN")],
    );
    let r = local_rig(
        &wire,
        seat("Scout", "Analyst", USES),
        &[capabilities("lmstudio", LOADED, "    reads_images: true\n")],
    );
    let before = r.picker("scout").await;
    let claimed = row(&before, LMSTUDIO, LOADED);
    assert_eq!(
        chip(claimed, "Reads images"),
        known("Known from models/capabilities.yaml")
    );
    assert_eq!(claimed.test_cost.as_deref(), Some(FREE));

    let done = r
        .desk
        .test(owner(), test_ask(LMSTUDIO, LOADED, FREE))
        .await
        .unwrap();
    assert!(done.passed, "{:?}", done.lines);
    assert_eq!(done.lines.len(), 3, "one line a part: {:?}", done.lines);
    assert!(done.lines[0].starts_with("Tool call passed"));
    assert!(done.lines[1].starts_with("Schema output passed"));
    assert!(done.lines[2].starts_with("Reads images passed"));
    assert_eq!(chats(&wire), 3);

    let after = r.picker("scout").await;
    let tested = row(&after, LMSTUDIO, LOADED);
    let want = Some((
        "tested".to_string(),
        "Tested on this Mac, 4 Dec 2026".to_string(),
    ));
    for label in ["Tools", "Structured output", "Reads images"] {
        assert_eq!(chip(tested, label), want, "{label}");
    }
    assert!(!struggles(tested), "{:?}", tested.warnings);
    for g in &after.groups {
        for other in g.rows.iter().filter(|r| r.model != LOADED) {
            assert!(
                other.chips.iter().all(|c| c.mark == "known"),
                "{} › {}: {:?}",
                g.account,
                other.model,
                other.chips
            );
        }
    }
}

/// Acceptance 2: the image chip needs its own pass. Both calls pass and the
/// image fixture's word is not named: Reads images stays known.
#[tokio::test]
async fn a_failed_image_fixture_leaves_its_chip_known() {
    on_4_december();
    let wire = LocalWire::both_running();
    wire.on_each(
        LMS_CHAT,
        vec![tool_call(), says(GOOD_JSON), says("A kettle.")],
    );
    let r = local_rig(
        &wire,
        seat("Scout", "Analyst", ""),
        &[capabilities("lmstudio", LOADED, "    reads_images: true\n")],
    );
    let done = r
        .desk
        .test(owner(), test_ask(LMSTUDIO, LOADED, FREE))
        .await
        .unwrap();
    assert!(
        done.lines
            .iter()
            .any(|l| l.starts_with("Reads images failed")),
        "{:?}",
        done.lines
    );
    let p = r.picker("scout").await;
    assert_eq!(
        chip(row(&p, LMSTUDIO, LOADED), "Reads images"),
        known("Known from models/capabilities.yaml")
    );
}

/// Row "Test fails": prose for the tool call. The sentence says so, the
/// model's own text is nowhere, and no chip turns tested.
#[tokio::test]
async fn a_failing_test_leaves_the_chips_known() {
    let wire = LocalWire::both_running();
    wire.on_each(LMS_CHAT, vec![says(PROSE), says(GOOD_JSON)]);
    let r = local_rig(&wire, seat("Scout", "Analyst", USES), &[]);
    let done = r
        .desk
        .test(owner(), test_ask(LMSTUDIO, LOADED, FREE))
        .await
        .unwrap();
    assert!(!done.passed);
    assert!(
        done.sentence
            .starts_with("Tool call failed: the model answered in prose."),
        "{}",
        done.sentence
    );
    assert!(!format!("{done:?}").contains("PROSE-CANARY"));
    let p = r.picker("scout").await;
    let tried = row(&p, LMSTUDIO, LOADED);
    assert!(
        tried.chips.iter().all(|c| c.mark == "known"),
        "{:?}",
        tried.chips
    );
    assert!(struggles(tried));
}

/// The latest test decides: one that fails after a pass turns the chips back
/// to known, and its sentence does not say they stayed.
#[tokio::test]
async fn a_failed_test_after_a_pass_turns_the_chips_back() {
    let wire = LocalWire::both_running();
    wire.on_each(
        LMS_CHAT,
        vec![tool_call(), says(GOOD_JSON), says(PROSE), says(GOOD_JSON)],
    );
    let r = local_rig(&wire, seat("Scout", "Analyst", USES), &[]);
    let ask = || test_ask(LMSTUDIO, LOADED, FREE);
    assert!(r.desk.test(owner(), ask()).await.unwrap().passed);
    let mark = |p: &ModelPickerDto| chip(row(p, LMSTUDIO, LOADED), "Tools").map(|(mark, _)| mark);
    assert_eq!(mark(&r.picker("scout").await).as_deref(), Some("tested"));

    let done = r.desk.test(owner(), ask()).await.unwrap();
    assert!(!done.passed);
    assert_ne!(mark(&r.picker("scout").await).as_deref(), Some("tested"));
    assert!(
        done.sentence
            .ends_with("Its Tools and Structured output chips do not read tested."),
        "{}",
        done.sentence
    );
    assert!(!done.sentence.contains("as before"), "{}", done.sentence);
}

/// A model the files say calls no tools passed its test here: the seat is no
/// longer warned, as its row is not. Its other warnings stay.
#[tokio::test]
async fn a_passed_test_ends_the_seats_tool_warning() {
    let wire = LocalWire::both_running();
    wire.on_each(LMS_CHAT, vec![tool_call(), says(GOOD_JSON)]);
    let own = format!(
        "{USES}{}fallback:\n  - account: gone\n    model: m\n",
        model(LMSTUDIO, LOADED)
    );
    let r = local_rig(
        &wire,
        seat("Scout", "Analyst", &own),
        &[capabilities("lmstudio", LOADED, "    tools: false\n")],
    );
    let told = |p: &ModelPickerDto, words: &str| p.warnings.iter().any(|w| w.contains(words));
    let p = r.picker("scout").await;
    assert!(told(&p, "May struggle") && told(&p, "the Account gone"));

    let ask = test_ask(LMSTUDIO, LOADED, FREE);
    assert!(r.desk.test(owner(), ask).await.unwrap().passed);
    let p = r.picker("scout").await;
    assert!(!told(&p, "May struggle"), "{:?}", p.warnings);
    assert!(told(&p, "the Account gone"), "{:?}", p.warnings);
}

/// Row "Not judged": the server is down. The probe's own words, and nothing
/// stored.
#[tokio::test]
async fn a_test_with_no_answer_is_refused_and_not_stored() {
    let r = local_rig(&LocalWire::new(), seat("Scout", "Analyst", ""), &[]);
    let e = r
        .desk
        .test(owner(), test_ask(LMSTUDIO, LOADED, FREE))
        .await
        .unwrap_err();
    assert_eq!(e.kind, TestRefusalKind::Refused);
    assert!(e.words.contains("not answering"), "{}", e.words);
    assert_eq!(r.probes(), 0);
}

/// Row "Cost shown": the words in the body are not the cost now, so nothing
/// is sent.
#[tokio::test]
async fn a_test_at_another_cost_sends_nothing() {
    let wire = LocalWire::both_running();
    wire.on_each(LMS_CHAT, vec![tool_call(), says(GOOD_JSON)]);
    let r = local_rig(&wire, seat("Scout", "Analyst", ""), &[]);
    for cost in ["Up to 0.04 EUR", ""] {
        let e = r
            .desk
            .test(owner(), test_ask(LMSTUDIO, LOADED, cost))
            .await
            .unwrap_err();
        assert_eq!(e.kind, TestRefusalKind::CostChanged, "{}", e.words);
    }
    assert_eq!(chats(&wire), 0);
    assert_eq!(r.probes(), 0);
}

/// A wire whose chat answers wait until the test lets them go.
struct Gated {
    wire: Arc<LocalWire>,
    asked: Semaphore,
    go: Arc<Semaphore>,
}

impl Transport for Gated {
    fn send(&self, hop: Hop) -> BoxFuture<Result<HttpResponse, EgressError>> {
        let waits = hop.url == LMS_CHAT;
        let answer = self.wire.send(hop);
        if !waits {
            return answer;
        }
        self.asked.add_permits(1);
        let go = self.go.clone();
        Box::pin(async move {
            let _open = go.acquire().await;
            answer.await
        })
    }
}

/// Row "Second test": while one runs, another is refused and sends nothing;
/// when it ends, a test runs again.
#[tokio::test]
async fn a_second_test_waits_its_turn() {
    let wire = LocalWire::both_running();
    let pass = || vec![tool_call(), says(GOOD_JSON)];
    wire.on_each(LMS_CHAT, [pass(), pass()].concat());
    let gated = Arc::new(Gated {
        wire: wire.clone(),
        asked: Semaphore::new(0),
        go: Arc::new(Semaphore::new(0)),
    });
    let files = [
        ("company.yaml", company("EUR", None)),
        (SCOUT, seat("Scout", "Analyst", "")),
    ];
    let r = rig(home(), &FakeSecretStore::new(), &files, over(gated.clone()));
    let ask = || test_ask(LMSTUDIO, LOADED, FREE);
    let first = tokio::spawn(r.desk.test(owner(), ask()));
    gated.asked.acquire().await.unwrap().forget();

    let e = r.desk.test(owner(), ask()).await.unwrap_err();
    assert_eq!(e.kind, TestRefusalKind::Running, "{}", e.words);
    assert_eq!(chats(&wire), 1, "only the first test's call");

    gated.go.add_permits(1);
    assert!(first.await.unwrap().unwrap().passed);
    assert!(r.desk.test(owner(), ask()).await.unwrap().passed);
}

// ------------------------------------------- a model's name in a command

/// The files of a project that imported a department whose seat `scout`
/// names the model `name` on this Mac's Ollama.
fn imported(home: &Home, name: &str) -> Vec<(String, String)> {
    let write = |root: &std::path::Path, file: &str, text: &str| {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let source = home.dir.path().join("source");
    write(&source, "company.yaml", &company("EUR", None));
    // A JSON string is a YAML one, its escapes included.
    let quoted = serde_json::to_string(name).unwrap();
    let scout = seat("Scout", "Analyst", &model(OLLAMA, &quoted));
    write(&source, SCOUT, &scout);
    let target = home.dir.path().join("target");
    let own = "schema_version: 2\nname: Receiving\ntimezone: UTC\ncurrency: EUR\n";
    write(&target, "company.yaml", own);

    let department = am_config::department::export(&source, "core").unwrap();
    let plan = am_config::department::plan_import(&target, &department.files).unwrap();
    assert!(plan.can_apply(), "{:#?}", plan.errors);
    let files: Vec<(String, String)> = plan
        .writes
        .into_iter()
        .map(|w| (w.path, String::from_utf8(w.after).unwrap()))
        .collect();
    assert!(files.iter().any(|(file, _)| file == SCOUT));
    files
}

/// What is said of the model `name` of an imported seat: in its picker, that
/// Ollama does not list it, and by `agentic accounts probe`, that an added
/// Ollama Account is not probed.
async fn words_for(name: &str) -> (String, String) {
    let home = home();
    let keychain = FakeSecretStore::new();
    let base = "http://127.0.0.1:11500";
    let add = ["add", "olla", "--provider", "ollama", "--base-url", base];
    let (code, all) = typed(&home, &keychain, &["olla"], &add).await;
    assert_eq!(code, 0, "{all}");
    let files = imported(&home, name);
    let files: Vec<(&str, String)> = files
        .iter()
        .map(|(file, text)| (file.as_str(), text.clone()))
        .collect();
    let wire = LocalWire::both_running();
    let r = rig(home, &keychain, &files, over(wire));

    let p = r.picker("scout").await;
    assert_eq!(p.current.as_ref().map(|c| c.model.as_str()), Some(name));
    let pull = p
        .warnings
        .iter()
        .find(|w| w.starts_with("Ollama does not list"))
        .unwrap_or_else(|| panic!("{:?}", p.warnings))
        .clone();
    let root = r.root.to_str().unwrap();
    let args = ["probe", "olla", name, "--project", root];
    let ran = on_wire(&r.home, &keychain, &LocalWire::new(), &args).await;
    assert!(ran.hops.is_empty(), "{:?}", ran.urls());
    // A name with a leading dash is no model to the command line.
    let code = if name.starts_with('-') { 2 } else { 1 };
    assert_eq!(ran.code, code, "{}", ran.all());
    (pull, ran.err.trim_end_matches('\n').to_string())
}

/// Story 12.48 (DR-634): "Test this model" with a key for a model is refused
/// before anything is sent, whatever the server would answer. The project is
/// open, so its WAL is there, and no byte of the key is in it.
#[tokio::test]
async fn a_key_named_as_the_model_of_a_test_is_not_sent_and_not_stored() {
    for canary in CANARIES {
        for answers in [
            vec![Answer::json(400, "{}"), Answer::json(400, "{}")],
            vec![tool_call(), says(GOOD_JSON)],
        ] {
            let wire = LocalWire::new();
            wire.on_each(LMS_CHAT, answers);
            let r = local_rig(&wire, seat("Scout", "Analyst", ""), &[]);
            let db = r.opened.layout.state_db();
            assert!(db.with_extension("db-wal").exists(), "the WAL is there");
            let done = r.desk.test(owner(), test_ask(LMSTUDIO, canary, FREE)).await;
            let kept = (
                wire.hops().len(),
                r.probes(),
                places_of(&r.home.tree(), Some(&db), canary),
            );
            assert_eq!(kept, (0, 0, vec![]), "calls, probes and the key's places");
            let e = done.expect_err("refused");
            assert_eq!(e.kind, TestRefusalKind::Refused, "{}", e.words);
            refuses_a_key(&e.words, canary);
        }
    }
}

/// Story 12.49 (DR-635): a key picked as a seat's model, or as its fallback,
/// is refused by the plan and by the save, and no byte of it is kept.
#[tokio::test]
async fn a_key_picked_as_a_seats_model_is_not_written() {
    for canary in CANARIES {
        for slot in [ModelSlot::Model, ModelSlot::Fallback] {
            let wire = LocalWire::new();
            let r = local_rig(&wire, seat("Scout", "Analyst", ""), &[]);
            let before = r.text(SCOUT);
            let ask = r.ask(slot, Some((LMSTUDIO, canary)));
            let words = [
                r.desk.plan_set(&ask).expect_err("the plan").words,
                r.desk.set(owner(), ask, None).expect_err("the save").words,
            ];
            for words in words {
                assert!(!words.contains("Q7z"), "{words}");
                assert!(words.contains(SCOUT), "{words}");
            }
            assert_eq!(r.text(SCOUT), before);
            assert!(r.history().is_empty());
            let db = r.opened.layout.state_db();
            assert_eq!(
                places_of(&r.home.tree(), Some(&db), canary),
                Vec::<String>::new()
            );
        }
    }
}

/// The same on an approved cloud Account whose price list names the key as a
/// model: no reservation and no Keychain read either.
#[tokio::test]
async fn a_key_named_as_the_model_of_a_cloud_test_reserves_nothing() {
    for canary in CANARIES {
        let fake = replaying();
        let home = home();
        let keychain = FakeSecretStore::new();
        add_keyed(&home, &keychain, "cloud", "anthropic", None, KEY).await;
        let prices = format!(
            "schema_version: 2\nupdated: 2026-11-25\nmodels:\n  - provider: anthropic\n    model: {canary}\n    input_usd_per_mtok: 7.0\n    output_usd_per_mtok: 33.0\n"
        );
        let files = [
            ("company.yaml", company("USD", None)),
            (SCOUT, seat("Scout", "Analyst", "")),
            ("models/prices.yaml", prices),
        ];
        let r = rig(home, &keychain, &files, faked(&fake));
        r.approve(vec![anthropic_at_443()]);
        // The approval keeps a copy of the price list, so the key stands in
        // the WAL before the test: what the test itself writes is looked at.
        let before = files_under(r.opened.layout.dir());
        let first = r.desk.test(owner(), test_ask("cloud", canary, "")).await;
        let first = first.expect_err("no cost was confirmed").words;
        // Before this story the refusal told the cost to confirm.
        let cost = first
            .split_once("was shown: ")
            .and_then(|(_, rest)| rest.split_once(". Nothing was sent"))
            .map_or("Up to 0.01 USD", |(cost, _)| cost);
        let done = r.desk.test(owner(), test_ask("cloud", canary, cost)).await;
        let mut written = files_under(r.opened.layout.dir());
        written.retain(|path, bytes| before.get(path) != Some(bytes));
        let asked = r.secrets.calls();
        let reads = asked.iter().filter(|c| c.starts_with("get:")).count();
        let kept = (
            reads,
            sent(&fake).len(),
            r.reserved(),
            r.probes(),
            places_of(&written, Some(&r.opened.layout.state_db()), canary),
        );
        assert_eq!(kept, (0, 0, 0, 0, vec![]), "{canary}");
        refuses_a_key(&first, canary);
        refuses_a_key(&done.expect_err("refused").words, canary);
    }
}

/// Story 12.45 (DR-627): an imported seat's model name is one plain argument
/// of each command the app suggests for it, or there is no command.
#[tokio::test]
async fn an_imported_models_name_is_one_argument_of_a_suggested_command() {
    for name in ODD_NAMES
        .into_iter()
        .chain([ODD.trim_start_matches('-')])
        .chain(CONTROL_NAMES)
    {
        let (pull, test) = words_for(name).await;
        assert_suggests_value(&pull, &["ollama", "pull"], name);
        if !name.starts_with('-') {
            let before = ["agentic", "accounts", "test", "olla", "--model"];
            assert_suggests_value(&test, &before, name);
        }
    }
}

#[tokio::test]
async fn an_ordinary_models_name_reads_as_before() {
    for name in ["qwen3.5:9b", "org/model-1.2"] {
        let (pull, test) = words_for(name).await;
        assert_eq!(
            pull,
            format!(
                "Ollama does not list {name}. Pull it with `ollama pull {name}`, or choose another model for Scout."
            )
        );
        assert_eq!(
            test,
            format!(
                "agentic: the Account 'olla' is an Ollama Account added on this Mac, and such an Account is not probed in this version; `agentic accounts test olla --model {name}` calls it once. Nothing was sent and nothing was stored"
            )
        );
    }
}

// ------------------------------------------------------------ a cloud test

/// A priced cloud Account, its price high enough to show in cents.
async fn priced(fake: &Arc<FakeEgress>) -> Rig {
    priced_over(UnsavedStop::default(), faked(fake)).await
}

async fn priced_over(
    unsaved: UnsavedStop,
    egress: impl FnOnce(Arc<Recording>) -> EgressFactory,
) -> Rig {
    let home = home();
    let keychain = FakeSecretStore::new();
    add_keyed(&home, &keychain, "cloud", "anthropic", None, KEY).await;
    let prices = format!(
        "schema_version: 2\nupdated: 2026-11-25\nmodels:\n  - provider: anthropic\n    model: {HAIKU}\n    input_usd_per_mtok: 7.0\n    output_usd_per_mtok: 33.0\n"
    );
    let files = [
        ("company.yaml", company("USD", None)),
        (SCOUT, seat("Scout", "Analyst", &model("cloud", HAIKU))),
        ("models/prices.yaml", prices),
    ];
    rig_holding(home, &keychain, &files, egress, unsaved)
}

fn replaying() -> Arc<FakeEgress> {
    let fake = FakeEgress::new();
    fake.replay(MESSAGES, "anthropic/c4_notes_txt.sse");
    fake
}

/// The chat calls a cloud test sent.
fn sent(fake: &FakeEgress) -> Vec<String> {
    fake.requests()
        .into_iter()
        .filter(|r| r.url == MESSAGES)
        .map(|r| String::from_utf8_lossy(&r.body).to_string())
        .collect()
}

/// Cost of a test: "Up to N.NN USD" is the two calls' reservations rounded
/// up to a cent. The test runs through the ledger and sends no file (the
/// model claims images and PDF; DR-288).
#[tokio::test]
async fn a_cloud_test_costs_at_most_what_was_shown() {
    let fake = replaying();
    let r = priced(&fake).await;
    r.approve(vec![ApprovedDestination {
        account_id: "cloud".into(),
        provider: "anthropic".into(),
        scheme: "https".into(),
        host: "api.anthropic.com".into(),
        port: 443,
        path: String::new(),
    }]);
    let p = r.picker("scout").await;
    assert_eq!(p.review, None, "its destination is recorded");
    let shown = row(&p, "cloud", HAIKU).test_cost.clone().expect("a cost");
    assert!(sent(&fake).is_empty(), "reading the cost sends nothing");
    let cents: i64 = shown
        .strip_prefix("Up to ")
        .and_then(|s| s.strip_suffix(" USD"))
        .and_then(|s| s.split_once('.'))
        .filter(|(_, c)| c.len() == 2)
        .map(|(u, c)| u.parse::<i64>().unwrap() * 100 + c.parse::<i64>().unwrap())
        .unwrap_or_else(|| panic!("{shown}"));

    let done = r
        .desk
        .test(owner(), test_ask("cloud", HAIKU, &shown))
        .await
        .unwrap_or_else(|e| panic!("{}", e.words));
    assert!(!done.passed, "the recorded reply is prose");
    let bodies = sent(&fake);
    assert_eq!(bodies.len(), 2);
    for body in &bodies {
        assert!(!body.contains("\"image\"") && !body.contains("\"document\""));
    }

    let id = am_config::read_company(&r.root)
        .unwrap()
        .project_id
        .unwrap();
    let db = r.home.places.base.project(&id).state_db();
    let (calls, reserved): (i64, i64) =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row(
                "SELECT count(*), sum(reserved_micro_company) FROM probe_spend",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
    assert_eq!(calls, 2, "one reservation a call");
    let bound = cents * 10_000;
    assert!(
        reserved <= bound && bound - reserved < 10_000,
        "{shown} for {reserved} micro-units reserved"
    );
}

// ------------------------- story 12.40: a stop that could not be saved

fn anthropic_at_443() -> ApprovedDestination {
    ApprovedDestination {
        account_id: "cloud".into(),
        provider: "anthropic".into(),
        scheme: "https".into(),
        host: "api.anthropic.com".into(),
        port: 443,
        path: String::new(),
    }
}

impl Rig {
    async fn cloud_cost(&self) -> String {
        let p = self.picker("scout").await;
        row(&p, "cloud", HAIKU).test_cost.clone().expect("a cost")
    }

    /// How many calls a cloud test reserved.
    fn reserved(&self) -> i64 {
        rusqlite::Connection::open_with_flags(
            self.opened.layout.state_db(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap()
        .query_row("SELECT count(*) FROM probe_spend", [], |r| r.get(0))
        .unwrap()
    }

    /// The desk of the next `agentic serve` on this project: what the last
    /// one held only in memory is gone.
    fn after_a_restart(&self, fake: &Arc<FakeEgress>) -> Arc<dyn ModelDesk> {
        desk(ModelDeskParts {
            places: self.home.places.clone(),
            root: self.root.clone(),
            store: Arc::new(self.opened.store.handle()),
            secrets: self.secrets.clone(),
            egress: faked(fake)(self.secrets.clone()),
            editor: self.editor.clone(),
            unsaved: UnsavedStop::default(),
        })
    }
}

fn waits_for_the_restart(words: &str) {
    for part in [
        "in force now",
        "could not be saved",
        "will not hold after a restart",
        "restart `agentic serve`",
    ] {
        assert!(words.contains(part), "`{part}` in: {words}");
    }
    assert!(!words.contains("--release"), "{words}");
}

/// While a stop that could not be saved holds, a paid test is refused: no
/// key is read, nothing is reserved, sent or stored. After a restart it runs.
#[tokio::test]
async fn an_unsaved_stop_holds_a_cloud_test_until_a_restart() {
    let fake = replaying();
    let r = priced(&fake).await;
    r.approve(vec![anthropic_at_443()]);
    let cost = r.cloud_cost().await;
    r.unsaved.hold();

    let e = r
        .desk
        .test(owner(), test_ask("cloud", HAIKU, &cost))
        .await
        .unwrap_err();
    assert_eq!(e.kind, TestRefusalKind::Refused, "{}", e.words);
    waits_for_the_restart(&e.words);
    assert!(sent(&fake).is_empty());
    assert_eq!((r.reserved(), r.probes()), (0, 0));
    assert!(r.secrets.calls().is_empty(), "{:?}", r.secrets.calls());

    // With a saved stop too, both ends are named.
    r.opened
        .store
        .writer()
        .exec(
            owner(),
            am_store::WriteCommand::SetGlobalStop { nonce: None },
        )
        .unwrap();
    let e = r
        .desk
        .test(owner(), test_ask("cloud", HAIKU, &cost))
        .await
        .unwrap_err();
    assert!(
        e.words.contains("release it with `agentic stop --release`"),
        "{}",
        e.words
    );
    assert!(e.words.contains("could not be saved"), "{}", e.words);
    assert!(sent(&fake).is_empty());
    am_engine::scheduler::release_stop(&r.opened.store, owner(), jiff::Timestamp::now()).unwrap();

    let next = r.after_a_restart(&fake);
    next.test(owner(), test_ask("cloud", HAIKU, &cost))
        .await
        .unwrap_or_else(|e| panic!("{}", e.words));
    assert_eq!((sent(&fake).len(), r.reserved()), (2, 2));
}

/// A test of a model on this Mac costs nothing and a person starts it: it is
/// treated as after a saved stop, which does not refuse it.
#[tokio::test]
async fn an_unsaved_stop_does_not_hold_a_test_on_this_mac() {
    let wire = LocalWire::both_running();
    wire.on_each(LMS_CHAT, vec![tool_call(), says(GOOD_JSON)]);
    let r = local_rig(&wire, seat("Scout", "Analyst", ""), &[]);
    r.unsaved.hold();
    let done = r
        .desk
        .test(owner(), test_ask(LMSTUDIO, LOADED, FREE))
        .await
        .unwrap_or_else(|e| panic!("{}", e.words));
    assert!(done.passed, "{:?}", done.lines);
}

/// The fake wire, on whose first chat call a stop that cannot be saved lands.
struct StopLands {
    fake: Arc<FakeEgress>,
    unsaved: UnsavedStop,
}

impl EgressClient for StopLands {
    fn send(
        &self,
        request: am_domain::HttpRequest,
    ) -> BoxFuture<Result<HttpResponse, EgressError>> {
        if request.url == MESSAGES {
            self.unsaved.hold();
        }
        self.fake.send(request)
    }
}

/// The stop lands while the first of a test's two calls runs: the second is
/// neither reserved nor sent, and nothing is stored.
#[tokio::test]
async fn an_unsaved_stop_during_a_cloud_test_ends_it_before_the_next_call() {
    let fake = replaying();
    let unsaved = UnsavedStop::default();
    let lands: Arc<dyn EgressClient> = Arc::new(StopLands {
        fake: fake.clone(),
        unsaved: unsaved.clone(),
    });
    let r = priced_over(unsaved, move |_| {
        Arc::new(move |_: Arc<dyn EgressDirectory>, _: Arc<dyn AuditSink>| lands.clone())
    })
    .await;
    r.approve(vec![anthropic_at_443()]);
    let cost = r.cloud_cost().await;

    let e = r
        .desk
        .test(owner(), test_ask("cloud", HAIKU, &cost))
        .await
        .unwrap_err();
    waits_for_the_restart(&e.words);
    assert_eq!((sent(&fake).len(), r.reserved(), r.probes()), (1, 1, 0));
}

/// Review of PR 403, L2: a test's first call is reserved behind a stop whose
/// write fails. The hold was not on when the call asked to be reserved, but
/// it is before the call would be sent: it is not sent, and costs nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_reserved_behind_a_stop_that_fails_is_not_sent() {
    let fake = replaying();
    let r = priced(&fake).await;
    r.approve(vec![anthropic_at_443()]);
    let cost = r.cloud_cost().await;

    // Another program holds the database: the stop's write gives up after
    // the store's 5 s, and all that time the hold is not on.
    let lock = rusqlite::Connection::open(r.opened.layout.state_db()).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (writer, hold) = (r.opened.store.writer(), r.unsaved.clone());
    let (asked, asking) = std::sync::mpsc::channel();
    let stop = std::thread::spawn(move || {
        asked.send(()).unwrap();
        writer
            .exec(
                owner(),
                am_store::WriteCommand::SetGlobalStop { nonce: None },
            )
            .inspect_err(|_| hold.hold())
    });
    asking.recv().unwrap();
    let test = tokio::spawn(r.desk.test(owner(), test_ask("cloud", HAIKU, &cost)));
    let stopped = tokio::task::spawn_blocking(move || stop.join().unwrap())
        .await
        .unwrap();
    assert!(stopped.is_err(), "the stop could not be saved");
    lock.execute_batch("ROLLBACK").unwrap();

    let e = test.await.unwrap().unwrap_err();
    waits_for_the_restart(&e.words);
    assert!(sent(&fake).is_empty(), "nothing is sent");
    assert_eq!((r.reserved(), r.probes()), (1, 0), "{}", e.words);
    let (state, spent): (String, i64) = lock
        .query_row(
            "SELECT state, settled_micro_company FROM probe_spend",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((state.as_str(), spent), ("settled", 0));
}

/// Row "Unrecorded destination": the picker says so, and a test is refused
/// before a key is read or anything is sent.
#[tokio::test]
async fn an_unreviewed_cloud_account_is_not_tested() {
    let fake = replaying();
    let r = priced(&fake).await;
    let p = r.picker("scout").await;
    assert!(p.review.as_deref().is_some_and(|w| !w.is_empty()));
    let cost = row(&p, "cloud", HAIKU)
        .test_cost
        .clone()
        .unwrap_or_default();
    let e = r
        .desk
        .test(owner(), test_ask("cloud", HAIKU, &cost))
        .await
        .unwrap_err();
    assert_eq!(e.kind, TestRefusalKind::Refused, "{}", e.words);
    assert!(sent(&fake).is_empty());
    assert_eq!(r.probes(), 0);
    let read = r.secrets.calls();
    assert!(!read.iter().any(|c| c.starts_with("get:")), "{read:?}");
}
