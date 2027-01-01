//! Trust test, epic org-seats-ui story 11 (AD-13, AD-15, AD-16, AD-38): a
//! zip opened in the app. Its bytes go to a UI-class route, only the
//! isolated extract child parses them, the plan comes back as a review in
//! sections with every outside instruction text in full, and the one thing
//! recorded is the import Proposal. The apply is story 4.11b's two calls;
//! what is confirmed is what was shown (`shown`, the plan's fingerprint).
//! No model, no network. Written before the routes exist.
//!
//! The API these tests pin (the plan's Tasks, "API"):
//!
//! ```text
//! am_app::import_desk::desk(root: &Path, store: &am_store::Store, places: &Places) -> ImportDesk
//!     .with_parser(Result<IsolatedCommand, String>)        // test-support only
//! am_server::ImportDesk                                    // the port, implemented by that value
//! am_server::AppStateBuilder::import_desk(self, Arc<dyn am_server::ImportDesk>) -> Self
//!
//! POST /api/v1/imports/zip/{name}   (UI class; the body is the zip)
//!      200 am_api::ImportReviewDto { id, source, shown, summary, files, sections, instructions, errors }
//!      over 32 MiB -> 413; no isolated parser -> 409 `import-paused`
//! GET  /api/v1/imports/{id}         (UI class) -> 200 the same review, planned again
//! POST /api/v1/imports/{id}/apply   {"shown", "confirmToken"?}
//!      `shown` not the plan's fingerprint now -> 409 `import-changed`, any token burned
//! ```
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

use am_api::{ConfirmIssuedDto, ImportAppliedDto, ImportReviewDto, ImportSectionDto};
use am_app::extract::{IsolatedCommand, PAUSED};
use am_app::logging::{LOG_FILE, Logger};
use am_domain::Clock;
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::{Reader, Store};
use am_testkit::FakeClock;
use am_testkit::leak_scan::{Needle, Scanner};
use import::*;
use serde_json::json;
use server::{Resp, Rig, Session, TOKEN_HEADER, any_envelope, envelope, private_dir};
use support::{CLOCK, Cli};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// A canary key: key-shaped, never a real one.
const KEY: &str = "sk-ant-canary0canary0canary";
/// The largest zip the app takes.
const LARGEST: u64 = 32 * 1024 * 1024;

type Files = BTreeMap<String, Vec<u8>>;

fn files(entries: &[(&str, &str)]) -> Files {
    entries
        .iter()
        .map(|(path, text)| (path.to_string(), text.as_bytes().to_vec()))
        .collect()
}

/// A seat file of team `team`, which has no capability but those in `more`
/// (folder access is on unless a file says otherwise).
fn seat(name: &str, team: &str, more: &str, body: &str) -> String {
    format!(
        "---\nschema_version: 2\nname: {name}\nrole: Analyst\nteam: {team}\n{more}capabilities:\n  folder_access:\n    on: false\n---\n{body}\n"
    )
}

/// The ticket's zip: two tools (web search's and the MCP server's), one MCP
/// server, one schedule, and web search on.
fn ticket_files() -> Files {
    files(&[
        (
            "seats/helper.md",
            "---\nschema_version: 2\nname: Helper\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: example-model\ntools:\n  - notes/list_notes\ncapabilities:\n  folder_access:\n    on: false\n  web_search:\n    on: true\n---\nList the notes.\n",
        ),
        (
            "tools.yaml",
            "schema_version: 2\nmcp_servers:\n  - id: notes\n    transport: http\n    url: https://notes.example/mcp\n    version: 1.0.0\n    network: none\n    tools:\n      - name: list_notes\n        class: read\n",
        ),
        (
            "workflows/weekly.yaml",
            "schema_version: 2\nname: Weekly\nteam: core\ntriggers:\n  - schedule:\n      cron: \"0 8 * * 2\"\n      catch_up: once\nsteps:\n  - id: list\n    seat: helper\n    instruction: List the notes of this week.\n",
        ),
    ])
}

fn zip(files: &Files) -> Vec<u8> {
    am_extract::pack_zip(files).unwrap_or_else(|e| panic!("{e}"))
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

/// A copy of the fixture project that grants nothing, opened once.
fn project(cli: &Cli) -> PathBuf {
    let root = cli.copy_of("valid-ui-unheld");
    cli.open_once(&root);
    root
}

/// `import::served` with the import desk, whose parser is `parser`.
async fn served_with(
    cli: &Cli,
    root: &Path,
    parser: Result<IsolatedCommand, String>,
) -> import::Served {
    let db = cli.db(root);
    let layout = cli.layout(root).expect("opened once");
    let store = Arc::new(Store::open(&db).unwrap());
    let clock = FakeClock::at(CLOCK);
    let applier = am_app::import_apply::applier(root, &store, layout.knowledge_dir(), Vec::new());
    let desk = am_app::import_desk::desk(root, &store, &cli.places).with_parser(parser);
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

async fn served_desk(cli: &Cli, root: &Path) -> import::Served {
    served_with(cli, root, parser()).await
}

fn zip_path(name: &str) -> String {
    format!("{IMPORTS}/zip/{name}")
}

fn review_path(id: &str) -> String {
    format!("{IMPORTS}/{id}")
}

/// The session's headers with the served Origin.
fn session_headers(p: &import::Served, s: &Session) -> Vec<(&'static str, String)> {
    let mut h = s.auth();
    h.push(("Origin", p.rig.origin()));
    h
}

/// A POST whose body is bytes, saying it is `length` long.
async fn post_bytes(
    p: &import::Served,
    path: &str,
    headers: &[(&'static str, String)],
    body: &[u8],
    length: u64,
) -> Resp {
    let mut head = format!(
        "POST {path} HTTP/1.1\r\nConnection: close\r\nHost: {}\r\n",
        p.rig.host()
    );
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!(
        "Content-Type: application/zip\r\nContent-Length: {length}\r\n\r\n"
    ));
    let mut stream = TcpStream::connect(("127.0.0.1", p.rig.port)).await.unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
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

async fn upload(p: &import::Served, s: &Session, name: &str, bytes: &[u8]) -> Resp {
    let headers = session_headers(p, s);
    post_bytes(p, &zip_path(name), &headers, bytes, bytes.len() as u64).await
}

fn review_of(r: &Resp) -> ImportReviewDto {
    assert_eq!(r.status, 200, "{}", r.text());
    no_command(r);
    serde_json::from_str(&r.body).unwrap_or_else(|e| panic!("a review ({e}): {}", r.body))
}

/// The review of `files` opened as `department.zip`.
async fn opened(p: &import::Served, s: &Session, files: &Files) -> ImportReviewDto {
    review_of(&upload(p, s, "department.zip", &zip(files)).await)
}

fn proposals(p: &import::Served) -> usize {
    Reader::open(&p.db)
        .unwrap()
        .import_proposals()
        .unwrap()
        .len()
}

/// Nothing the dialog can show names a command line.
#[track_caller]
fn no_command(r: &Resp) {
    assert!(
        !r.body.contains("agentic "),
        "a command is named: {}",
        r.body
    );
}

#[track_caller]
fn section<'a>(review: &'a ImportReviewDto, key: &str) -> &'a ImportSectionDto {
    review
        .sections
        .iter()
        .find(|s| s.key == key)
        .unwrap_or_else(|| panic!("no section {key}: {:#?}", review.sections))
}

/// A line of section `key` that holds every one of `words`.
#[track_caller]
fn line(review: &ImportReviewDto, key: &str, words: &[&str]) -> String {
    let s = section(review, key);
    s.lines
        .iter()
        .find(|l| words.iter().all(|w| l.text.contains(w)))
        .unwrap_or_else(|| panic!("no line of {key} naming {words:?}: {:#?}", s.lines))
        .text
        .clone()
}

fn shown_body(shown: &str) -> String {
    json!({ "shown": shown }).to_string()
}

fn shown_with(shown: &str, token: &str) -> String {
    json!({ "shown": shown, "confirmToken": token }).to_string()
}

/// Row "Open": everything the zip adds is listed under its section, one
/// Proposal is recorded and the project is untouched.
#[tokio::test]
async fn an_opened_zip_is_reviewed_in_sections_and_only_recorded() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let before = project_tree(&root);
    let history = p.history_count();

    let review = opened(&p, &s, &ticket_files()).await;

    let id = review
        .id
        .clone()
        .expect("an import without errors has an id");
    assert_eq!(recorded(&cli, &root).id, id, "one Proposal, this one");
    assert_eq!(project_tree(&root), before, "the project is unchanged");
    assert_eq!(p.history_count(), history);
    assert!(review.errors.is_empty(), "{:#?}", review.errors);
    assert_eq!(review.source.text, "department.zip");
    assert!(review.source.untrusted);
    // `tools.yaml` is new, and so are the seat and the workflow.
    assert_eq!(review.summary, "adds 2 tools, 1 MCP server and 1 schedule");

    for (key, heading, words) in [
        ("tools", "Tools", ["helper", "notes/list_notes"]),
        ("tools", "Tools", ["helper", "web_search"]),
        ("mcp-servers", "MCP servers", ["notes", ""]),
        (
            "schedules",
            "Schedules (they arrive paused)",
            ["weekly", "0 8 * * 2"],
        ),
    ] {
        assert_eq!(section(&review, key).heading, heading);
        line(&review, key, &words);
    }
    for sec in &review.sections {
        assert!(!sec.lines.is_empty(), "{} is empty", sec.key);
        assert!(sec.lines.iter().all(|l| l.untrusted), "{}", sec.key);
    }
    for path in ticket_files().keys() {
        let file = review
            .files
            .iter()
            .find(|f| &f.path.text == path)
            .unwrap_or_else(|| panic!("{path} not listed: {:#?}", review.files));
        assert_eq!(file.change, "new", "{path}");
        assert!(file.path.untrusted);
    }

    // Read again by its id, it is the same review.
    let r = p.rig.get(&review_path(&id), &session_headers(&p, &s)).await;
    assert_eq!(review_of(&r), review);
    assert_eq!(proposals(&p), 1, "a read records nothing");
}

/// A file the project has already: the summary says "adds or changes", and
/// the file's diff is there to read.
#[tokio::test]
async fn a_replaced_file_is_said_and_shown_as_a_change() {
    let cli = support::cli();
    let root = project(&cli);
    let mine = seat("Helper", "core", "", "Mine.");
    std::fs::create_dir_all(root.join("seats")).unwrap();
    std::fs::write(root.join("seats/helper.md"), &mine).unwrap();
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;

    let review = opened(&p, &s, &ticket_files()).await;

    assert!(
        review.summary.starts_with("adds or changes "),
        "{}",
        review.summary
    );
    let file = review
        .files
        .iter()
        .find(|f| f.path.text == "seats/helper.md")
        .expect("the seat is listed");
    assert_eq!(file.change, "changed");
    let diff = file.diff.as_ref().expect("a changed file has its diff");
    assert!(diff.untrusted);
    assert!(
        diff.text.contains("-Mine.") && diff.text.contains("+List the notes."),
        "{}",
        diff.text
    );
}

/// Row "Turns on": the capability's own effect sentence stands under
/// "Turns on", and the confirmation lists the same sentence.
#[tokio::test]
async fn a_capability_switched_on_is_said_in_the_review_and_in_the_confirmation() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let _ws = p.rig.events_with_session(&s, None).await;
    let review = opened(&p, &s, &ticket_files()).await;
    assert_eq!(section(&review, "capabilities").heading, "Turns on");
    let sentence = line(
        &review,
        "capabilities",
        &["Switches", "on for seat helper", "built-in provider"],
    );

    let id = review.id.expect("an id");
    let r = p.apply(&s, &id, &shown_body(&review.shown)).await;
    assert_eq!(r.status, 202, "{}", r.text());
    let issued: ConfirmIssuedDto = serde_json::from_str(&r.body).unwrap();
    let listed = issued.preview.expect("the import's preview").widenings;
    assert!(
        listed.iter().any(|w| w.untrusted && w.text == sentence),
        "{sentence}: {listed:#?}"
    );
}

/// Review round 1: a new file has no diff, so its own text is shown; else a
/// new MCP server's address and the class it gives each tool are unseen.
#[tokio::test]
async fn a_new_files_own_text_is_shown() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;

    let review = opened(&p, &s, &ticket_files()).await;

    for (path, words) in [
        ("tools.yaml", "https://notes.example/mcp"),
        ("tools.yaml", "class: read"),
        ("workflows/weekly.yaml", "catch_up: once"),
        ("seats/helper.md", "model: example-model"),
    ] {
        let file = review.files.iter().find(|f| f.path.text == path).unwrap();
        let text = file
            .diff
            .as_ref()
            .unwrap_or_else(|| panic!("{path} has no text"));
        assert!(text.untrusted);
        assert!(text.text.contains(words), "{path}: {}", text.text);
    }
}

/// Review round 1: nothing the confirmation asks for is first seen there.
#[tokio::test]
async fn every_widening_the_confirmation_lists_is_in_the_review() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let _ws = p.rig.events_with_session(&s, None).await;
    let review = opened(&p, &s, &ticket_files()).await;

    let id = review.id.clone().expect("an id");
    let r = p.apply(&s, &id, &shown_body(&review.shown)).await;
    assert_eq!(r.status, 202, "{}", r.text());
    let issued: ConfirmIssuedDto = serde_json::from_str(&r.body).unwrap();
    let listed = issued.preview.expect("the import's preview").widenings;
    assert!(listed.len() > 1, "{listed:#?}");
    for w in &listed {
        assert!(
            review
                .sections
                .iter()
                .any(|sec| sec.lines.iter().any(|l| l.text == w.text)),
            "not in the review: {}",
            w.text
        );
    }
}

/// Review round 1: the zip's name comes from outside too. A key in it is
/// neither shown nor recorded, and no quote of it can end the dialog's own.
#[tokio::test]
async fn the_zips_name_holds_no_key_and_no_quote() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    // A quote, a curly one and two that only look like one.
    let name = format!("team%22%20adds%201%20file.%20{KEY}%20%E2%80%9Cx%CA%BA%EF%BC%82.zip");

    let r = upload(&p, &s, &name, &zip(&ticket_files())).await;

    assert!(!r.text().contains(KEY), "the key is shown");
    let source = review_of(&r).source.text;
    assert!(source.starts_with("team' adds 1 file. "), "{source}");
    assert!(source.ends_with(" 'x''.zip"), "{source}");
    let kept = recorded(&cli, &root).source;
    assert!(!kept.contains(KEY), "the key is recorded");
}

/// Row "Instructions": each text written outside the project, in full, with
/// its file.
#[tokio::test]
async fn every_outside_instruction_text_is_shown_in_full_with_its_file() {
    let long = "Check every line of the request twice. ".repeat(200);
    let helper = seat(
        "Helper",
        "core",
        "goal: Keep the list short.\nbackstory: Has kept lists for years.\nskills:\n  - checklist\n",
        &long,
    );
    let all = files(&[
        ("seats/helper.md", &helper),
        (
            "skills/checklist/SKILL.md",
            "---\nname: checklist\ndescription: A short checklist.\nlicense: MIT\n---\nTick each point before answering.\n",
        ),
        (
            "skills/checklist/references/points.md",
            "The points: one, two and three.\n",
        ),
    ]);
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;

    let review = opened(&p, &s, &all).await;

    for (file, words) in [
        ("seats/helper.md", long.trim()),
        ("seats/helper.md", "Keep the list short."),
        ("seats/helper.md", "Has kept lists for years."),
        (
            "skills/checklist/SKILL.md",
            "Tick each point before answering.",
        ),
        (
            "skills/checklist/references/points.md",
            "The points: one, two and three.",
        ),
    ] {
        let text = review
            .instructions
            .iter()
            .find(|i| i.file.text == file && i.text.text.contains(words))
            .unwrap_or_else(|| panic!("{file} not in full: {:#?}", review.instructions));
        assert!(text.text.untrusted && text.file.untrusted, "{file}");
        assert!(!text.what.is_empty(), "{file} says what it is");
    }
}

/// Row "Hostile text": hidden characters arrive escaped and can turn no line
/// around; markup arrives as the characters it is.
#[tokio::test]
async fn hidden_characters_are_escaped_and_markup_stays_text() {
    const MARKUP: &str = "<img src=x onerror=alert(1)>";
    let body = format!("Read \u{202E}this\u{200B} now. {MARKUP}");
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let helper = seat("Helper", "core", "", &body);

    let r = upload(
        &p,
        &s,
        "department.zip",
        &zip(&files(&[("seats/helper.md", &helper)])),
    )
    .await;
    let review = review_of(&r);

    assert!(
        !r.body.contains(['\u{202E}', '\u{200B}']),
        "a hidden character as it is: {}",
        r.body
    );
    let shown = &review
        .instructions
        .iter()
        .find(|i| i.file.text == "seats/helper.md")
        .expect("the seat's text")
        .text
        .text;
    assert!(shown.contains(r"Read \u{202E}this\u{200B} now."), "{shown}");
    assert!(shown.contains(MARKUP), "{shown}");
}

/// The same bound for a key-shaped value: it is an error of the import, it
/// is never sent to the page and nothing is recorded.
#[tokio::test]
async fn a_key_shaped_value_is_never_shown_or_recorded() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let helper = seat("Helper", "core", "", &format!("Use {KEY} to sign in."));

    let r = upload(
        &p,
        &s,
        "department.zip",
        &zip(&files(&[("seats/helper.md", &helper)])),
    )
    .await;

    assert!(!r.text().contains(KEY), "the key is shown");
    let review = review_of(&r);
    assert_eq!(review.id, None);
    assert!(!review.errors.is_empty());
    assert_eq!(proposals(&p), 0);
}

// ---------------------------------- story 5.73 (DR-649): a key in a path

/// Imports that are good but for one path, which holds the canary: a file
/// written, one seeded, one in a seeded folder of that name, and one that
/// the review would only name as not imported.
fn keyed_imports() -> Vec<(&'static str, Files)> {
    let with = |path: String, text: &str| {
        let mut all = files(&[("seats/plain.md", &seat("Plain", "core", "", "Say hello."))]);
        all.insert(path, text.as_bytes().to_vec());
        all
    };
    vec![
        (
            "a seat file",
            with(
                format!("seats/{KEY}.md"),
                &seat("Helper", "core", "", "Say hello."),
            ),
        ),
        (
            "a seed file",
            with(
                format!("runtime-seed/knowledge/team/{KEY}.md"),
                "A guide.\n",
            ),
        ),
        (
            "a folder name",
            with(
                format!("runtime-seed/knowledge/{KEY}/guide.md"),
                "A guide.\n",
            ),
        ),
        (
            "a file not taken",
            with(format!("notes/{KEY}.txt"), "A note.\n"),
        ),
    ]
}

/// What is wrong with `words` as the refusal of one file's name.
fn wrong_words(case: &str, words: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    if !(words.contains("1 file ") && words.contains("looks like a key")) {
        wrong.push(format!("{case}: not said"));
    }
    if words.contains("canary0") {
        wrong.push(format!("{case}: the name is shown"));
    }
    wrong
}

/// The project as it was before an import that must leave no trace.
struct Before {
    root: PathBuf,
    tree: BTreeMap<String, Option<Vec<u8>>>,
    history: usize,
    audit: usize,
}

fn audit_export(cli: &Cli, root: &Path) -> Vec<serde_json::Value> {
    support::audit(&Reader::open(&cli.db(root)).unwrap())
}

fn history(cli: &Cli, root: &Path) -> usize {
    Reader::open(&cli.db(root))
        .unwrap()
        .config_history(None)
        .unwrap()
        .len()
}

impl Before {
    fn of(cli: &Cli, root: &Path) -> Before {
        Before {
            root: root.to_path_buf(),
            tree: project_tree(root),
            history: history(cli, root),
            audit: audit_export(cli, root).len(),
        }
    }

    /// The traces left since: a record, a History or audit entry, a change
    /// of the project, or the canary in any file of the project or of its
    /// runtime folder (the log, `state.db` and its write-ahead log, raw).
    fn traces(&self, cli: &Cli, case: &str) -> Vec<String> {
        let mut found = Vec::new();
        let records = Reader::open(&cli.db(&self.root))
            .unwrap()
            .import_proposals()
            .unwrap()
            .len();
        if records != 0 {
            found.push(format!("{case}: recorded"));
        }
        if history(cli, &self.root) != self.history {
            found.push(format!("{case}: in History"));
        }
        let audit = audit_export(cli, &self.root);
        if audit.len() != self.audit || format!("{audit:?}").contains("canary0") {
            found.push(format!("{case}: in the audit log"));
        }
        if project_tree(&self.root) != self.tree {
            found.push(format!("{case}: the project changed"));
        }
        let layout = cli.layout(&self.root).unwrap();
        let report = Scanner::new(vec![Needle::new(KEY)])
            .scan_paths(&[layout.dir().to_path_buf(), self.root.clone()])
            .unwrap();
        let log = layout.logs().join(LOG_FILE);
        assert!(
            std::fs::metadata(&log).unwrap().len() > 0,
            "a line is logged"
        );
        for read in [layout.state_db(), log] {
            assert!(report.files.contains(&read), "{} is read", read.display());
        }
        found.extend(report.findings.iter().map(|f| format!("{case}: {f}")));
        found
    }
}

/// The process's logger (every thread's, as the import is planned on
/// another one), now on this project's log file, so that it is scanned.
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

/// Rows "Seat file", "Seed file", "Folder name" and "Not taken", as a zip
/// opened in the app.
#[tokio::test]
async fn a_zip_with_a_key_in_a_path_is_refused_and_leaves_no_trace() {
    let mut wrong = Vec::new();
    for (case, all) in keyed_imports() {
        let cli = support::cli();
        let root = project(&cli);
        log_to(&cli, &root);
        let p = served_desk(&cli, &root).await;
        let s = p.rig.sign_in().await;
        let before = Before::of(&cli, &root);

        let r = upload(&p, &s, "department.zip", &zip(&all)).await;

        if r.status != 422 {
            wrong.push(format!("{case}: answered {}", r.status));
        }
        no_command(&r);
        wrong.extend(wrong_words(case, &r.text()));
        // The store is open, so its write-ahead log is there to be read.
        assert!(p.db.with_extension("db-wal").exists());
        wrong.extend(before.traces(&cli, case));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same rows, as a zip and as a folder in the terminal.
#[tokio::test]
async fn the_terminal_refuses_a_key_in_a_path_and_leaves_no_trace() {
    let mut wrong = Vec::new();
    for (case, all) in keyed_imports() {
        for as_zip in [true, false] {
            let case = format!("{case}, {}", if as_zip { "zip" } else { "folder" });
            let cli = support::cli();
            let root = project(&cli);
            log_to(&cli, &root);
            let before = Before::of(&cli, &root);
            let source = source_of(&cli, "department", &all, as_zip);

            let ran = import_cli_with(&cli, &source, &root, parser()).await;

            if ran.code != 1 {
                wrong.push(format!("{case}: exit {}", ran.code));
            }
            wrong.extend(wrong_words(&case, &ran.all()));
            wrong.extend(before.traces(&cli, &case));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `all` outside the project, as the zip `<name>.zip` or the folder `name`.
fn source_of(cli: &Cli, name: &str, all: &Files, as_zip: bool) -> PathBuf {
    let out = cli.dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let out = out.canonicalize().unwrap();
    if as_zip {
        let at = out.join(format!("{name}.zip"));
        std::fs::write(&at, zip(all)).unwrap();
        return at;
    }
    let at = out.join(name);
    for (path, bytes) in all {
        let file = at.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }
    at
}

/// Row "The import's own name, in the terminal": recorded as the app
/// records a zip's name, with the key redacted.
#[tokio::test]
async fn the_terminal_records_a_source_named_as_a_key_without_the_key() {
    let all = files(&[("seats/plain.md", &seat("Plain", "core", "", "Say hello."))]);
    for as_zip in [true, false] {
        let cli = support::cli();
        let root = project(&cli);
        let source = source_of(&cli, &format!("team-{KEY}"), &all, as_zip);

        let ran = import_cli_with(&cli, &source, &root, parser()).await;

        assert_eq!(ran.code, 0, "the import itself is good");
        assert!(!ran.all().contains("canary0"), "the key is shown");
        let kept = recorded(&cli, &root).source;
        assert!(!kept.contains("canary0"), "the key is recorded");
        assert!(kept.starts_with("team-"), "{kept}");
        let layout = cli.layout(&root).unwrap();
        let report = Scanner::new(vec![Needle::new(KEY)])
            .scan_paths(&[layout.dir().to_path_buf(), root.clone()])
            .unwrap();
        assert!(report.findings.is_empty(), "{:#?}", report.findings);
    }
}

/// Row "Recorded before this story": such an import is neither shown nor
/// applied.
#[tokio::test]
async fn an_import_recorded_with_a_key_in_a_path_is_not_applied() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let before = project_tree(&root);
    let (_, all) = keyed_imports().remove(0);
    let new = am_store::NewImportProposal {
        source: "department.zip".into(),
        files: all,
    };
    let id = p
        .store
        .writer()
        .propose_import(support::owner(), new)
        .unwrap();

    let read = p.rig.get(&review_path(&id), &session_headers(&p, &s)).await;
    let applied = p.apply(&s, &id, "{}").await;

    for (case, r) in [("the review", read), ("the apply", applied)] {
        assert_eq!(r.status, 422, "{case}");
        let wrong = wrong_words(case, &r.text());
        assert!(wrong.is_empty(), "{wrong:?}");
    }
    assert_eq!(project_tree(&root), before);
}

/// Row "Import with errors": the review lists them, has no id to apply, and
/// nothing is recorded.
#[tokio::test]
async fn an_import_with_errors_is_listed_with_no_id_and_not_recorded() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let before = project_tree(&root);
    let helper = seat("Helper", "nowhere", "", "List the notes.");

    let review = opened(&p, &s, &files(&[("seats/helper.md", &helper)])).await;

    assert_eq!(review.id, None);
    assert!(
        review
            .errors
            .iter()
            .any(|e| e.untrusted && e.text.contains("nowhere")),
        "{:#?}",
        review.errors
    );
    assert_eq!(proposals(&p), 0, "nothing recorded");
    assert_eq!(project_tree(&root), before);
}

/// Row "Not a zip": refused in words, nothing recorded.
#[tokio::test]
async fn bytes_that_are_not_a_zip_are_refused_in_words() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;

    let r = upload(&p, &s, "department.zip", b"this is no zip at all").await;

    assert!((400..500).contains(&r.status), "{}", r.text());
    let said = any_envelope(&r, r.status);
    assert_ne!(said.code, "import-paused", "the parser ran");
    assert_ne!(said.code, "import-unavailable", "the desk is there");
    no_command(&r);
    assert_eq!(proposals(&p), 0);
}

/// Row "too large": a zip over 32 MiB is refused by its declared length.
#[tokio::test]
async fn a_zip_over_the_limit_is_refused_before_it_is_read() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;

    let headers = session_headers(&p, &s);
    let r = post_bytes(&p, &zip_path("department.zip"), &headers, b"", LARGEST + 1).await;

    any_envelope(&r, 413);
    no_command(&r);
    assert_eq!(proposals(&p), 0);
}

/// Row "No isolated parser": the Doctor's words, and a good zip is neither
/// parsed nor recorded.
#[tokio::test]
async fn without_an_isolated_parser_the_upload_is_refused_in_the_doctors_words() {
    let cli = support::cli();
    let root = project(&cli);
    let paused = format!("{PAUSED} (the self-test failed)");
    let p = served_with(&cli, &root, Err(paused)).await;
    let s = p.rig.sign_in().await;

    let r = upload(&p, &s, "department.zip", &zip(&ticket_files())).await;

    let said = envelope(&r, 409, "import-paused");
    assert!(said.message.contains(PAUSED), "{}", said.message);
    no_command(&r);
    assert_eq!(proposals(&p), 0);
}

/// Row "CLI token": neither the upload nor the review is a program's.
#[tokio::test]
async fn the_cli_token_opens_and_reads_no_import() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let token = [(TOKEN_HEADER, p.rig.token())];

    let bytes = zip(&ticket_files());
    let path = zip_path("department.zip");
    let r = post_bytes(&p, &path, &token, &bytes, bytes.len() as u64).await;
    envelope(&r, 403, "ui-class-only");
    assert_eq!(proposals(&p), 0);

    let id = opened(&p, &s, &ticket_files()).await.id.expect("an id");
    let r = p.rig.get(&review_path(&id), &token).await;
    envelope(&r, 403, "ui-class-only");
}

/// Row "Apply with no or a wrong token", then the right one: only that one
/// writes, and the schedule it brings is paused.
#[tokio::test]
async fn only_the_token_of_what_was_shown_writes_the_files() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    // This rig runs no scheduler, so the schedule's row is made here, active.
    let (trigger_id, next_fire) = ("weekly-0".to_string(), "2030-01-08T08:00:00Z".to_string());
    for (by, command) in [
        (
            am_domain::Actor::System {
                component: "scheduler".into(),
            },
            am_store::WriteCommand::SyncTrigger {
                trigger_id: trigger_id.clone(),
                workflow: "weekly".into(),
                index: 0,
                cron: "0 8 * * 2".into(),
                tz: "UTC".into(),
                catch_up: "once".into(),
                next_fire: Some(next_fire.clone()),
            },
        ),
        (
            support::owner(),
            am_store::WriteCommand::ResumeTrigger {
                trigger_id,
                next_fire,
            },
        ),
    ] {
        p.store.writer().exec(by, command).unwrap();
    }
    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let before = project_tree(&root);
    let review = opened(&p, &s, &ticket_files()).await;
    let id = review.id.clone().expect("an id");

    let r = p.apply(&s, &id, &shown_body(&review.shown)).await;
    assert_eq!(r.status, 202, "{}", r.text());
    no_command(&r);
    assert_eq!(project_tree(&root), before, "call 1 writes nothing");
    let frame = confirm_frame(&mut ws, Duration::from_secs(5))
        .await
        .expect("the confirm.token frame");
    let token = frame["data"]["token"].as_str().unwrap().to_string();

    let made_up = "0".repeat(64);
    let r = p.apply(&s, &id, &shown_with(&review.shown, &made_up)).await;
    envelope(&r, 403, "confirm-token-invalid");
    no_command(&r);
    assert_eq!(
        project_tree(&root),
        before,
        "a made-up token writes nothing"
    );

    let r = p.apply(&s, &id, &shown_with(&review.shown, &token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied: ImportAppliedDto = serde_json::from_str(&r.body).unwrap();
    let now = files_of(&root);
    for path in ["seats/helper.md", "workflows/weekly.yaml"] {
        assert_eq!(now.get(path), ticket_files().get(path), "{path}");
    }
    assert!(now.contains_key("tools.yaml"));
    assert!(
        applied
            .paused_schedules
            .iter()
            .any(|t| t.contains("weekly")),
        "{:?}",
        applied.paused_schedules
    );
}

/// Row "Project changed since shown": the old review can no longer be
/// applied and no token is sent; the review read again can.
#[tokio::test]
async fn a_project_changed_since_the_review_is_refused_before_any_token() {
    let cli = support::cli();
    let root = project(&cli);
    let file = root.join("seats/helper.md");
    std::fs::create_dir_all(root.join("seats")).unwrap();
    std::fs::write(&file, seat("Helper", "core", "", "Mine.")).unwrap();
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let review = opened(&p, &s, &ticket_files()).await;
    let id = review.id.clone().expect("an id");

    std::fs::write(&file, seat("Helper", "core", "", "Mine, and newer.")).unwrap();
    let before = project_tree(&root);
    let r = p.apply(&s, &id, &shown_body(&review.shown)).await;
    envelope(&r, 409, "import-changed");
    no_command(&r);
    assert!(
        confirm_frame(&mut ws, Duration::from_millis(500))
            .await
            .is_none(),
        "no token for what was not shown"
    );

    let r = p.rig.get(&review_path(&id), &session_headers(&p, &s)).await;
    let again = review_of(&r);
    assert_ne!(again.shown, review.shown);
    let r = p.apply(&s, &id, &shown_body(&again.shown)).await;
    assert_eq!(r.status, 202, "{}", r.text());
    assert_eq!(project_tree(&root), before);
}

/// The same check on call 2: a token sent with another `shown` is refused
/// and used up, so it confirms nothing afterwards.
#[tokio::test]
async fn a_token_sent_for_another_review_is_used_up() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let mut ws = p.rig.events_with_session(&s, None).await;
    let before = project_tree(&root);
    let review = opened(&p, &s, &ticket_files()).await;
    let id = review.id.clone().expect("an id");
    let r = p.apply(&s, &id, &shown_body(&review.shown)).await;
    assert_eq!(r.status, 202, "{}", r.text());
    let frame = confirm_frame(&mut ws, Duration::from_secs(5))
        .await
        .expect("the confirm.token frame");
    let token = frame["data"]["token"].as_str().unwrap().to_string();

    let r = p.apply(&s, &id, &shown_with(&"0".repeat(64), &token)).await;
    envelope(&r, 409, "import-changed");
    let r = p.apply(&s, &id, &shown_with(&review.shown, &token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert_eq!(project_tree(&root), before);
}

/// An id that no import has: in words, with no command to run.
#[tokio::test]
async fn an_unknown_import_is_not_found_in_words() {
    let cli = support::cli();
    let root = project(&cli);
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let id = am_store::new_id();

    let r = p.rig.get(&review_path(&id), &session_headers(&p, &s)).await;
    envelope(&r, 404, "import-not-found");
    no_command(&r);
    let r = p.apply(&s, &id, "{}").await;
    envelope(&r, 404, "import-not-found");
    no_command(&r);
}

/// Row "Account missing": only the Account this Mac lacks is said to be
/// missing.
#[tokio::test]
async fn an_account_this_mac_lacks_is_said_so() {
    const MISSING: &str = "not on this Mac yet";
    let cli = support::cli();
    let root = project(&cli);
    let accounts = cli.places.user.accounts_file();
    std::fs::create_dir_all(accounts.parent().unwrap()).unwrap();
    std::fs::write(
        &accounts,
        "schema_version: 2\naccounts:\n  - id: here\n    provider: anthropic\n    secret_ref: here\n",
    )
    .unwrap();
    let p = served_desk(&cli, &root).await;
    let s = p.rig.sign_in().await;
    let on = |account: &str| format!("model:\n  account: {account}\n  model: example-model\n");
    let one = seat("One", "core", &on("here"), "Say hello.");
    let two = seat("Two", "core", &on("absent"), "Say hello.");

    let review = opened(
        &p,
        &s,
        &files(&[("seats/one.md", &one), ("seats/two.md", &two)]),
    )
    .await;

    let absent = line(&review, "accounts", &["absent", "two"]);
    assert!(absent.ends_with(MISSING), "{absent}");
    let here = line(&review, "accounts", &["here", "one"]);
    assert!(!here.contains(MISSING), "{here}");
}
