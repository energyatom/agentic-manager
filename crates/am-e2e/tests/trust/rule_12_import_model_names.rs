//! Trust test, story 12.66 (DR-659; RULE-12: keys only in the Keychain): an
//! import opened in the app never shows a key that was typed as a model's
//! name, neither one that it brings nor one that the project holds. No
//! answer of the routes and no byte of the log file has a piece of it; the
//! marker stands in its place. The terminal's side is in
//! `rule_12_model_name_keys`.
//!
//! Canary values only. No network. Written before the code.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/import.rs"]
mod import;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use am_api::ImportReviewDto;
use am_app::extract::IsolatedCommand;
use am_app::logging::{LOG_FILE, Logger};
use am_domain::Clock;
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::Store;
use am_testkit::FakeClock;
use import::IMPORTS;
use serde_json::json;
use server::{Resp, Rig, Session, private_dir};
use support::{CLOCK, Cli};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The first is a whole key: a project that holds it does not load.
const CANARIES: [&str; 7] = [
    "sk-ant-api03-Q7zcanary-0123456789-w9Kx",
    "sk-Q7zcanary9",
    "Q7z4canary8Kd02w9KxTm31PbV5canar",
    " sk-Q7zcanary9",
    "my sk-Q7zcanary9",
    "vendor/sk-Q7zcanary9",
    "vendor:sk-Q7zcanary9",
];
const SEAT: &str = "seats/helper.md";
const REAL: &str = "example-model";

fn seat(model: &str, fallback: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: Helper\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: \"{model}\"\nfallback:\n  - account: local-ollama\n    model: \"{fallback}\"\ncapabilities:\n  folder_access:\n    on: false\n---\nSay hello.\n"
    )
}

/// The tests' own extract child, as the parser the self-test passed.
fn parser() -> Result<IsolatedCommand, String> {
    let child = PathBuf::from(env!("CARGO_BIN_EXE_extract_child"));
    IsolatedCommand::for_tests(
        child.clone(),
        vec![am_extract::child::MODE.into()],
        child.clone(),
    )
}

/// The process's logger (every thread's, as the import is planned on
/// another one), now on this project's log file, so that it is read.
fn log_to(cli: &Cli, root: &Path) {
    static LOGGER: OnceLock<Logger> = OnceLock::new();
    let logger = LOGGER.get_or_init(|| {
        let logger = Logger::new(Box::new(std::io::sink()));
        tracing::subscriber::set_global_default(logger.clone()).unwrap();
        logger
    });
    logger.open_file(&cli.layout(root).unwrap()).unwrap();
    std::thread::spawn(|| tracing::info!("an import starts"))
        .join()
        .unwrap();
}

/// `import::served` with the import desk.
async fn served_desk(cli: &Cli, root: &Path) -> import::Served {
    let db = cli.db(root);
    let layout = cli.layout(root).expect("opened once");
    let store = Arc::new(Store::open(&db).unwrap());
    let clock = FakeClock::at(CLOCK);
    let applier = am_app::import_apply::applier(root, &store, layout.knowledge_dir(), Vec::new());
    let desk = am_app::import_desk::desk(root, &store, &cli.places).with_parser(parser());
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .project_db(db.clone())
        .project_writer(store.writer())
        .import_applier(applier)
        .import_desk(Arc::new(desk) as Arc<dyn am_server::ImportDesk>)
        .build();
    let fixture = FixtureRoute::new();
    let router = router_with_fixture(state.clone(), fixture.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    let dir = tempfile::tempdir().unwrap();
    private_dir(&dir.path().join("rt"));
    import::Served {
        root: root.to_path_buf(),
        db: db.clone(),
        knowledge: layout.knowledge_dir(),
        store,
        rig: Rig {
            state,
            port,
            clock,
            fixture,
            store: Some(Store::open(&db).unwrap()),
            runtime: Some(layout),
            dir,
        },
    }
}

/// The session's headers with the served Origin.
fn session_headers(p: &import::Served, s: &Session) -> Vec<(&'static str, String)> {
    let mut h = s.auth();
    h.push(("Origin", p.rig.origin()));
    h
}

/// The answer to `file` of an import, sent as a zip.
async fn upload(p: &import::Served, s: &Session, file: &str, text: &str) -> Resp {
    upload_all(p, s, &[(file, text.to_string())]).await
}

async fn upload_all(p: &import::Served, s: &Session, files: &[(&str, String)]) -> Resp {
    let files: BTreeMap<_, _> = files
        .iter()
        .map(|(file, text)| (file.to_string(), text.as_bytes().to_vec()))
        .collect();
    let zip = am_extract::pack_zip(&files).unwrap_or_else(|e| panic!("{e}"));
    let mut head = format!(
        "POST {IMPORTS}/zip/department.zip HTTP/1.1\r\nConnection: close\r\nHost: {}\r\n",
        p.rig.host()
    );
    for (k, v) in session_headers(p, s) {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!(
        "Content-Type: application/zip\r\nContent-Length: {}\r\n\r\n",
        zip.len()
    ));
    let mut stream = TcpStream::connect(("127.0.0.1", p.rig.port)).await.unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(&zip).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(30), stream.read_to_end(&mut buf)).await;
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    Resp {
        status: head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        head: head.to_string(),
        body: body.to_string(),
    }
}

/// A project of its own that holds `held` at the end of `file`, served, with
/// its log file open.
async fn holding(file: &str, held: &str) -> (Cli, import::Served) {
    let cli = support::cli();
    let root = cli.copy_of("valid-ui-unheld");
    cli.open_once(&root);
    let at = root.join(file);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let before = std::fs::read_to_string(&at).unwrap_or_default();
    std::fs::write(&at, before + held).unwrap();
    log_to(&cli, &root);
    let p = served_desk(&cli, &root).await;
    (cli, p)
}

/// The review that `r` is, which has no piece of a canary.
#[track_caller]
fn review_of(r: &Resp) -> ImportReviewDto {
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!r.text().contains("Q7z"), "{}", r.text());
    serde_json::from_str(&r.body).unwrap_or_else(|e| panic!("a review ({e}): {}", r.body))
}

/// The log file was written to, and has no piece of a canary.
#[track_caller]
fn clean_log(cli: &Cli, root: &Path) {
    let log = std::fs::read(cli.layout(root).unwrap().logs().join(LOG_FILE)).unwrap();
    assert!(!log.is_empty(), "a line is logged");
    assert!(!log.windows(3).any(|w| w == b"Q7z"), "the log has the key");
}

/// A name that the import brings, as the seat's model and as its fallback:
/// refused, and its Account is listed with the marker.
#[tokio::test]
async fn a_name_the_import_brings_is_the_marker() {
    for canary in CANARIES {
        for (text, line) in [
            (
                seat(canary, REAL),
                "local-lmstudio (seat helper, its model [redacted])",
            ),
            (
                seat(REAL, canary),
                "local-ollama (seat helper, a fallback model [redacted])",
            ),
        ] {
            let (cli, p) = holding("company.yaml", "").await;
            let s = p.rig.sign_in().await;
            let review = review_of(&upload(&p, &s, SEAT, &text).await);
            assert_eq!(review.id, None);
            assert!(!review.errors.is_empty());
            let accounts = review.sections.iter().find(|x| x.key == "accounts");
            let accounts = &accounts.expect("the Accounts").lines;
            assert!(accounts.iter().any(|l| l.text == line), "{accounts:#?}");
            clean_log(&cli, &p.root);
        }
    }
}

/// Review: the text of a new file, shown in full, says the name that the
/// project held until this import.
#[tokio::test]
async fn a_new_file_that_says_the_name_shows_the_marker() {
    let flow = |words: &str| {
        format!(
            "schema_version: 2\nname: Weekly\nteam: core\nsteps:\n  - id: list\n    seat: helper\n    instruction: \"Call {words} now.\"\n"
        )
    };
    for (said, shown) in [
        (
            "sk-Q7zcanary9",
            Some("instruction: \"Call [redacted] now.\""),
        ),
        // What cannot be shown cannot be approved (AD-38).
        ("sk\\x2dQ7zcanary9", None),
    ] {
        let (cli, p) = holding(SEAT, &seat("sk-Q7zcanary9", REAL)).await;
        let s = p.rig.sign_in().await;
        let files = [
            (SEAT, seat(REAL, REAL)),
            ("workflows/weekly.yaml", flow(said)),
        ];
        let review = review_of(&upload_all(&p, &s, &files).await);
        assert_eq!(review.id.is_some(), shown.is_some(), "it can be applied");
        assert_eq!(review.errors.is_empty(), shown.is_some());
        if let Some(shown) = shown {
            let new = review.files.iter().find(|f| f.change == "new").unwrap();
            let text = &new.diff.as_ref().expect("its text").text;
            assert!(text.contains(shown), "{text}");
        }
        clean_log(&cli, &p.root);
    }
}

/// Security review: a key in what an import drops of its `company.yaml` is
/// refused before the import is recorded with that file's bytes.
#[tokio::test]
async fn a_key_in_a_dropped_setting_is_never_recorded() {
    let team = "schema_version: 2\nteams:\n  - id: core\n    name: Core group\n";
    for file in ["company.yaml", "department.yaml"] {
        for text in [
            format!("# was {}\n{team}", CANARIES[0]),
            format!(
                "{team}default_model:\n  account: local-lmstudio\n  model: \"{}\"\n",
                CANARIES[1]
            ),
        ] {
            let (cli, p) = holding("company.yaml", "").await;
            let s = p.rig.sign_in().await;
            let review = review_of(&upload(&p, &s, file, &text).await);
            assert_eq!(review.id, None);
            assert!(!review.errors.is_empty());
            let all = am_store::Reader::open(&p.db).unwrap().import_proposals();
            assert!(all.unwrap().is_empty());
            clean_log(&cli, &p.root);
        }
    }
}

/// The company's default, beside a team that the import changes.
#[tokio::test]
async fn the_companys_default_is_not_shown() {
    for canary in &CANARIES[1..] {
        let held = format!("default_model:\n  account: local-lmstudio\n  model: \"{canary}\"\n");
        let (cli, p) = holding("company.yaml", &held).await;
        let s = p.rig.sign_in().await;
        let team = "schema_version: 2\nteams:\n  - id: core\n    name: Core group\n";
        let review = review_of(&upload(&p, &s, "department.yaml", team).await);
        assert_eq!(review.id, None);
        assert!(!review.errors.is_empty());
        clean_log(&cli, &p.root);
    }
}

/// A name that the import takes out of the project, as the seat's model and
/// as its fallback: the upload, the review read again and the first call of
/// the apply show the marker.
#[tokio::test]
async fn a_name_the_import_takes_out_is_the_marker() {
    for canary in &CANARIES[1..] {
        for (held, gone) in [
            (seat(canary, REAL), "-  model: \"[redacted]\""),
            (seat(REAL, canary), "-    model: \"[redacted]\""),
        ] {
            let (cli, p) = holding(SEAT, &held).await;
            let s = p.rig.sign_in().await;
            let _ws = p.rig.events_with_session(&s, None).await;
            let review = review_of(&upload(&p, &s, SEAT, &seat(REAL, REAL)).await);
            let id = review.id.clone().expect("it can be applied");
            let diff = &review.files[0].diff.as_ref().expect("the diff").text;
            assert!(diff.contains(gone), "{diff}");
            assert!(diff.contains("a model's name"), "{diff}");

            let path = format!("{IMPORTS}/{id}");
            let again = p.rig.get(&path, &session_headers(&p, &s)).await;
            assert_eq!(review_of(&again), review);

            let body = json!({ "shown": review.shown }).to_string();
            let r = p.apply(&s, &id, &body).await;
            assert_eq!(r.status, 202, "{}", r.text());
            assert!(!r.text().contains("Q7z"), "{}", r.text());
            assert!(r.body.contains("[redacted]"), "{}", r.body);
            clean_log(&cli, &p.root);
        }
    }
}
