//! Trust test, story 12.49 (DR-635, DR-653; RULE-12: keys only in the
//! Keychain): a key typed as a model's name in a config file is not approved
//! at a first load or a Reload, not imported, and not kept by a Proposal: no
//! byte of it is in the database or its WAL, and no answer shows it. What a
//! project kept before this story is counted at the start and by `agentic
//! status`, and is not changed.
//!
//! Canary values only. No network. Written before the code.
//!
//! ```text
//! am_app::stored_keys::announce(store: &am_store::Store, say: &mut dyn FnMut(&str))
//! ```
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

#[path = "support/import.rs"]
mod import;

#[path = "support/proposal.rs"]
mod proposal;

use std::path::Path;
use std::sync::Arc;

use am_app::cli::RunContext;
use am_domain::{EgressClient, HistoryKind, NewIntent, RunDriver, RunStartRequest};
use am_engine::run::run_plan;
use am_store::{GrantApproval, GrantReason, Store};
use grant::{SEAT, confirm_first_load, hand_edit, opened, refusing, served_on, set_rows};
use serde_json::json;
use support::{copy_files, journal, owner, part_text, plan, project, step};
use tokio_util::sync::CancellationToken;

const CANARIES: [&str; 7] = [
    "sk-ant-api03-Q7zcanary-0123456789-w9Kx",
    "sk-Q7zcanary9",
    "Q7z4canary8Kd02w9KxTm31PbV5canar",
    " sk-Q7zcanary9",
    "my sk-Q7zcanary9",
    "vendor/sk-Q7zcanary9",
    "vendor:sk-Q7zcanary9",
];
const PRICES: &str = "models/prices.yaml";
const ADVICE: &str = "replace the key at its provider";

/// No piece of a canary in the database and its WAL.
fn clean(db: &Path, what: &str) {
    for file in [db.to_path_buf(), db.with_extension("db-wal")] {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let holds = bytes.windows(3).any(|w| w == b"Q7z");
        assert!(!holds, "{what}: {} holds the key", file.display());
    }
}

/// Puts `name` as a model in `file` by hand, as a person would in an editor.
fn type_in(root: &Path, file: &str, name: &str) {
    match file {
        PRICES => {
            std::fs::create_dir_all(root.join("models")).unwrap();
            let text = format!(
                "schema_version: 2\nupdated: 2026-11-01\nmodels:\n  - provider: anthropic\n    model: \"{name}\"\n    input_usd_per_mtok: 3.0\n    output_usd_per_mtok: 15.0\n"
            );
            std::fs::write(root.join(PRICES), text).unwrap();
        }
        SEAT => hand_edit(
            root,
            SEAT,
            "model: example-local",
            &format!("model: \"{name}\""),
        ),
        _ => {
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            let more = format!("default_model:\n  account: local-lmstudio\n  model: \"{name}\"\n");
            std::fs::write(root.join(file), format!("{text}{more}")).unwrap();
        }
    }
}

const PLACES: [(&str, &str); 3] = [
    (PRICES, "models[1].model"),
    (SEAT, "model.model"),
    ("company.yaml", "default_model.model"),
];

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_approval_takes_in_a_key_as_a_models_name() {
    for approved_before in [false, true] {
        for canary in CANARIES {
            for (file, field) in PLACES {
                let what = format!("{file}, approved before: {approved_before}");
                let (cli, root, db) = opened("scheduled");
                if approved_before {
                    confirm_first_load(&cli, &root);
                }
                let sets = set_rows(&db);
                type_in(&root, file, canary);
                let s = served_on(cli, root).await;
                let session = s.rig.sign_in().await;
                let _ws = s.rig.events_with_session(&session, None).await;
                let r = s.reload(&session, "{}").await;
                assert!(r.status >= 400, "{what}: {}", r.text());
                assert!(!r.text().contains("Q7z"), "{what}: {}", r.text());
                assert!(r.body.contains(file), "{what}: {}", r.body);
                assert!(r.body.contains(field), "{what}: {}", r.body);
                let hold = serde_json::to_string(&s.hold().await).unwrap();
                assert!(!hold.contains("Q7z"), "{what}: {hold}");
                assert_eq!(set_rows(&db), sets, "{what}");
                assert!(grant::history_of(&db, SEAT).is_empty(), "{what}");
                clean(&db, &what);
            }
        }
    }
}

/// A project approved before this story with such a name: once a person took
/// it out, the Reload is taken in, and neither the preview nor the History
/// entry copies the name again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mended_project_reloads_and_copies_the_name_nowhere() {
    mended(SEAT).await;
}

/// The same when the person deletes the whole file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_whose_file_with_the_name_is_deleted_reloads() {
    mended(PRICES).await;
}

/// `file`, which held the name, is mended (the seat's) or deleted.
async fn mended(file: &str) {
    let (cli, root, db) = opened("scheduled");
    // What a Reload before this story kept: an outside edit that put it in.
    let before = std::fs::read(root.join(file)).unwrap_or_default();
    type_in(&root, file, "vendor/sk-Q7zcanary9");
    let after = std::fs::read(root.join(file)).unwrap();
    Store::open(&db)
        .unwrap()
        .writer()
        .approve_grant_set(
            grant::person(),
            GrantApproval {
                reason: GrantReason::FirstLoad,
                files: am_config::grant_files(&root),
                outside_edits: vec![NewIntent {
                    file: file.into(),
                    kind: HistoryKind::OutsideEdit,
                    ref_entry: None,
                    before_sha256: am_config::sha256_hex(&before),
                    after_sha256: am_config::sha256_hex(&after),
                    before,
                    after,
                    diff: String::new(),
                    audit: Vec::new(),
                    tracked_before_sha256: None,
                }],
                widened: Vec::new(),
            },
        )
        .unwrap();
    if file == SEAT {
        hand_edit(
            &root,
            SEAT,
            "model: \"vendor/sk-Q7zcanary9\"",
            "model: example-other",
        );
    } else {
        std::fs::remove_file(root.join(file)).unwrap();
    }
    let s = served_on(cli, root).await;
    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;
    let r = s.reload(&session, "{}").await;
    assert!(!r.text().contains("Q7z"), "{}", r.text());
    if r.status == 202 {
        let frame = grant::confirm_frame(&mut ws, std::time::Duration::from_secs(5))
            .await
            .expect("the token");
        let token = frame["data"]["token"].as_str().unwrap();
        let r = s.reload(&session, &grant::with_token(token)).await;
        assert!(r.status < 300, "{}", r.text());
    } else {
        assert!(r.status < 300, "{}", r.text());
    }
    assert_eq!(set_rows(&db), 2);
    let c = rusqlite::Connection::open(&db).unwrap();
    let copies: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM config_history
             WHERE instr(before_bytes, CAST('Q7z' AS BLOB)) OR instr(after_bytes, CAST('Q7z' AS BLOB)) OR instr(diff, 'Q7z')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(copies, 1, "the old entry alone");
    assert_eq!(grant::history_of(&db, file).len(), 2, "the change is kept");
}

/// A project approved before this story with such a name goes on: its run
/// ends well, and the run's rows, audit and words hold the marker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approved_projects_run_stores_the_marker() {
    let (cli, root, db) = opened("scheduled");
    type_in(&root, SEAT, "sk-Q7zcanary9");
    confirm_first_load(&cli, &root);
    let ran = cli.run(&root, grant::WORKFLOW, grant::answering()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(!ran.all().contains("Q7z"), "{}", ran.all());
    let c = rusqlite::Connection::open(&db).unwrap();
    let model: String = c
        .query_row("SELECT model FROM model_calls", [], |r| r.get(0))
        .unwrap();
    assert_eq!(model, am_domain::redaction::MARKER);
    let mut audit = Vec::new();
    let reader = am_store::Reader::open(&db).unwrap();
    reader.export_audit_jsonl(&mut audit).unwrap();
    assert!(!String::from_utf8(audit).unwrap().contains("Q7z"));
    // A failed call's words, too.
    let ran = cli.run(&root, grant::WORKFLOW, refusing()).await;
    assert!(!ran.all().contains("Q7z"), "{}", ran.all());
}

/// The app's own providers over local servers that are up and do not list the
/// seat's model.
fn wired() -> am_app::cli::ProvidersFactory {
    am_app::cli::wired_providers(Arc::new(|_, _, _| {
        am_testkit::Discovering::loaded(am_testkit::FakeEgress::new()) as Arc<dyn EgressClient>
    }))
}

fn wired_context(places: &am_app::runtime::Places) -> RunContext {
    RunContext {
        places: places.clone(),
        identity: Arc::new(am_testkit::FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(am_testkit::FakeTerminal::new()),
        providers: wired(),
        clock: am_testkit::FakeClock::at("2026-12-04T10:00:00Z"),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    }
}

/// Security review: with the app's own providers a seat's notes go to the
/// terminal (`agentic run`) and to the log file (a start in the server). A
/// project approved before this story, whose seat has a key as its model and
/// as a fallback that is left out, shows the marker in both.
#[tokio::test]
async fn a_runs_notes_show_the_marker_on_the_terminal_and_in_the_log_file() {
    // A project with the first, a whole key, does not load.
    for canary in &CANARIES[1..] {
        for account in ["local-lmstudio", "local-ollama"] {
            let (cli, root, db) = opened("scheduled");
            type_in(&root, SEAT, canary);
            hand_edit(
                &root,
                SEAT,
                "account: local-lmstudio",
                &format!("account: {account}"),
            );
            hand_edit(
                &root,
                SEAT,
                "\n---\nAnswer",
                &format!(
                    "\nfallback:\n  - account: elsewhere\n    model: \"{canary}\"\n---\nAnswer"
                ),
            );
            confirm_first_load(&cli, &root);
            let layout = cli.layout(&root).expect("opened once");
            let logger = am_app::logging::Logger::new(Box::new(std::io::sink()));
            logger.open_file(&layout).unwrap();
            let _default = tracing::subscriber::set_default(logger.clone());

            let argv = vec![
                grant::WORKFLOW.to_string(),
                "--project".to_string(),
                root.to_string_lossy().into_owned(),
            ];
            let (mut out, mut err) = (Vec::new(), Vec::new());
            am_app::cli::run(&argv, wired_context(&cli.places), &mut out, &mut err).await;
            let said = String::from_utf8([out, err].concat()).unwrap();
            assert!(
                said.contains("› [redacted] is left out of this run"),
                "{said}"
            );
            assert!(!said.contains("Q7z"), "{said}");

            let store = Arc::new(Store::open(&db).unwrap());
            let hold = store.unsaved_stop();
            let driver = am_app::serve_driver::ServeDriver::holding(
                wired_context(&cli.places),
                root.clone(),
                store,
                hold,
            );
            // A schedule's start plans on this thread, where the log is.
            let _ = driver
                .start(RunStartRequest::Scheduled {
                    workflow: grant::WORKFLOW.into(),
                    trigger_id: "log-test".into(),
                    fire: Default::default(),
                })
                .await;
            let log = std::fs::read_to_string(layout.logs().join(am_app::logging::LOG_FILE));
            let log = log.unwrap();
            assert!(
                log.contains("› [redacted] is left out of this run"),
                "{log}"
            );
            assert!(!log.contains("Q7z"), "{log}");
        }
    }
}

/// Security review: a key typed as a field's name under a model is refused as
/// a name is, and no answer shows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_approval_takes_in_a_key_as_a_fields_name_under_a_model() {
    let (cli, root, db) = opened("scheduled");
    hand_edit(&root, SEAT, "model: example-local", "sk-Q7zcanary9: x");
    let s = served_on(cli, root).await;
    let session = s.rig.sign_in().await;
    let _ws = s.rig.events_with_session(&session, None).await;
    let r = s.reload(&session, "{}").await;
    assert!(r.status >= 400, "{}", r.text());
    assert!(r.body.contains("looks like a key"), "{}", r.body);
    assert!(!r.text().contains("Q7z"), "{}", r.text());
    let hold = serde_json::to_string(&s.hold().await).unwrap();
    assert!(!hold.contains("Q7z"), "{hold}");
    clean(&db, "a field's name");
}

/// Story 12.66 (DR-659): the review in the terminal shows the marker, too.
#[tokio::test]
async fn no_import_records_a_key_as_a_models_name() {
    for canary in CANARIES {
        no_import_records(
            &format!("model:\n  account: local-lmstudio\n  model: \"{canary}\""),
            "its model [redacted])",
        )
        .await;
        no_import_records(
            &format!(
                "model:\n  account: local-lmstudio\n  model: example-local\nfallback:\n  - account: local-ollama\n    model: \"{canary}\""
            ),
            "a fallback model [redacted])",
        )
        .await;
    }
}

/// What the terminal said, with the lines it cut put together again: a cut
/// may stand inside a name.
fn whole(ran: &import::Ran) -> String {
    ran.all().replace("\n  | ", "")
}

/// An import whose seat has `models` is refused, leaves no trace and lists
/// the Account with `marked`.
async fn no_import_records(models: &str, marked: &str) {
    let cli = support::cli();
    let (template, facts) = import::sample();
    let team = facts["teams"][0]["id"].as_str().unwrap().to_string();
    let (department, seat, _) = import::edited_department(&cli, &template, &team);
    let text = std::fs::read_to_string(department.join(&seat)).unwrap();
    let kept: Vec<&str> = text.lines().collect();
    assert_eq!(kept[0], "---");
    // The seat's own models go, if it has some; the canary comes.
    let mut out = vec!["---".to_string(), models.to_string()];
    let mut inside = false;
    for line in &kept[1..] {
        inside = line.starts_with("model:")
            || line.starts_with("fallback:")
            || (inside && line.starts_with(' '));
        if !inside {
            out.push(line.to_string());
        }
    }
    std::fs::write(department.join(&seat), out.join("\n") + "\n").unwrap();

    let root = cli.dir.path().join("projects/target");
    copy_files(&template, &root);
    let root = root.canonicalize().unwrap();
    cli.open_once(&root);
    let before = import::project_tree(&root);
    let ran = import::import_cli(&cli, &department, &root).await;
    assert_ne!(ran.code, 0, "{}", ran.all());
    let said = whole(&ran);
    assert!(!said.contains("Q7z"), "{}", ran.all());
    let accounts = said.split_once("Accounts named").unwrap().1;
    let accounts = accounts.split_once("Privilege-widening").unwrap().0;
    assert!(accounts.contains(marked), "{}", ran.all());
    assert!(ran.all().contains(&seat), "{}", ran.all());
    assert_eq!(import::project_tree(&root), before);
    let db = cli.db(&root);
    let all = am_store::Reader::open(&db).unwrap().import_proposals();
    assert!(all.unwrap().is_empty());
    clean(&db, "import");
}

/// A project that holds `held` in `file`, and what `agentic import` of
/// `brought` in `as_file` said; the database has no piece of a canary.
async fn imported_over(
    (file, held): (&str, &str),
    (as_file, brought): (&str, &str),
) -> import::Ran {
    let cli = support::cli();
    let root = cli.copy_of("valid-ui-unheld");
    cli.open_once(&root);
    let source = cli.dir.path().join("department");
    for (at, text) in [(root.join(file), held), (source.join(as_file), brought)] {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let before = std::fs::read_to_string(&at).unwrap_or_default();
        std::fs::write(at, before + text).unwrap();
    }
    let ran = import::import_cli(&cli, &source, &root).await;
    clean(&cli.db(&root), file);
    ran
}

/// Story 12.66: the company's default, beside a team the import changes.
#[tokio::test]
async fn an_import_over_a_company_default_that_is_a_key_does_not_show_it() {
    // A project with the first, a whole key, does not load.
    for canary in &CANARIES[1..] {
        let held = format!("default_model:\n  account: local-lmstudio\n  model: \"{canary}\"\n");
        let team = "schema_version: 2\nteams:\n  - id: core\n    name: Core group\n";
        let ran = imported_over(("company.yaml", &held), ("department.yaml", team)).await;
        assert_ne!(ran.code, 0, "{}", ran.all());
        assert!(ran.all().contains("company.yaml"), "{}", ran.all());
        assert!(!whole(&ran).contains("Q7z"), "{}", ran.all());
    }
}

/// Security review of 12.66: a key in what an import drops of its
/// `company.yaml` is refused, and the file's bytes are not recorded.
#[tokio::test]
async fn a_key_in_a_dropped_setting_of_an_import_is_never_recorded() {
    let team = "schema_version: 2\nteams:\n  - id: core\n    name: Core group\n";
    for text in [
        format!("# was {}\n{team}", CANARIES[0]),
        format!(
            "{team}default_model:\n  account: local-lmstudio\n  model: \"{}\"\n",
            CANARIES[1]
        ),
    ] {
        let ran = imported_over(("company.yaml", ""), ("company.yaml", &text)).await;
        assert_ne!(ran.code, 0, "{}", ran.all());
        assert!(!whole(&ran).contains("Q7z"), "{}", ran.all());
    }
}

/// Story 12.66: an import that takes the name out can be applied, and its
/// diff shows the marker.
#[tokio::test]
async fn an_import_that_takes_the_name_out_shows_the_marker() {
    let seat = |model: &str, fallback: &str| {
        format!(
            "---\nschema_version: 2\nname: Helper\nrole: Analyst\nteam: core\nmodel:\n  account: local-lmstudio\n  model: \"{model}\"\nfallback:\n  - account: local-ollama\n    model: \"{fallback}\"\ncapabilities:\n  folder_access:\n    on: false\n---\nSay hello.\n"
        )
    };
    let (file, real) = ("seats/helper.md", "example-model");
    for canary in &CANARIES[1..] {
        for (held, gone, comes) in [
            (
                seat(canary, real),
                "-  model: \"[redacted]\"",
                "+  model: \"example-model\"",
            ),
            (
                seat(real, canary),
                "-    model: \"[redacted]\"",
                "+    model: \"example-model\"",
            ),
        ] {
            let ran = imported_over((file, &held), (file, &seat(real, real))).await;
            assert_eq!(ran.code, 0, "{}", ran.all());
            let said = whole(&ran);
            assert!(!said.contains("Q7z"), "{}", ran.all());
            for words in [gone, comes, "a model's name"] {
                assert!(said.contains(words), "{}", ran.all());
            }
        }
    }
}

#[tokio::test]
async fn a_seats_proposal_with_a_key_as_a_models_name_leaves_no_byte() {
    for canary in CANARIES {
        let args = json!({
            "patches": [
                {"file": "seats/a.md", "ops": [{"op": "set", "path": ["description"], "value": "Good."}]},
                {"file": "seats/a.md", "ops": [{"op": "set", "path": ["model", "model"], "value": canary}]},
            ],
            "summary": format!("Use {canary} from now on."),
        })
        .to_string();
        let p = project();
        let llm = proposal::proposer(&[args]);
        let outcome = run_plan(
            &p.store,
            owner(),
            "manual",
            &plan(vec![proposal::proposing(step("a", llm.clone()))]),
            CancellationToken::new(),
        )
        .await
        .expect("the run is journaled");
        assert_eq!(outcome.status, "succeeded", "{outcome:?}");
        assert!(proposal::proposals(&p.store, &outcome.run_id).is_empty());
        assert!(proposal::proposal_items(&p.store, &outcome.run_id).is_empty());
        let j = journal(&p.db);
        let calls = j.tool_calls_of(&j.attempt("a", 1).id);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].status, "failed");
        // The answer to the call does not repeat the name.
        let requests = llm.requests();
        let last = requests[1].messages.last().unwrap();
        let told: String = last.parts.iter().map(part_text).collect();
        assert!(told.contains("looks like a key"), "{told}");
        assert!(!told.contains("Q7z"), "{told}");
        clean(&p.db, "proposal");
    }
}

/// Three names stored before this story, put there by hand, and one in an
/// approved copy: the number, the advice, and nothing changed.
#[tokio::test]
async fn names_stored_before_are_counted_and_left_as_they_are() {
    let (cli, root, db) = opened("scheduled");
    confirm_first_load(&cli, &root);
    let ran = cli.run(&root, grant::WORKFLOW, grant::answering()).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let said_at_start = || {
        let mut said = Vec::new();
        let store = Store::open(&db).unwrap();
        am_app::stored_keys::announce(&store, &mut |line| said.push(line.to_string()));
        said
    };
    assert!(said_at_start().is_empty(), "{:?}", said_at_start());
    assert!(!cli.status(&root).all().contains(ADVICE));

    let c = rusqlite::Connection::open(&db).unwrap();
    for (n, name) in ["sk-Q7zcanary9", "vendor/sk-Q7zcanary9", CANARIES[2]]
        .iter()
        .enumerate()
    {
        c.execute(
            "INSERT INTO capability_probes (id, account_id, model, destination, tool_call, schema_output, passed, why, probed_at)
             VALUES (?1, 'local-lmstudio', ?2, 'http://127.0.0.1:1234', 'failed', 'failed', 0, 'none', '2026-11-25T00:00:00.000Z')",
            rusqlite::params![format!("old-{n}"), name],
        )
        .unwrap();
    }
    let rows = || -> Vec<(String, String)> {
        let mut st = c
            .prepare("SELECT id, model FROM capability_probes ORDER BY id")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let before = rows();
    let check = |count: &str| {
        let start = said_at_start();
        assert_eq!(start.len(), 1, "{start:?}");
        for said in [start[0].clone(), cli.status(&root).all()] {
            assert!(said.contains(count), "{said}");
            assert!(said.contains(ADVICE), "{said}");
            assert!(!said.contains("Q7z"), "{said}");
        }
        assert_eq!(rows(), before);
    };
    check("3 stored model names ");

    // The same name in an approved copy is counted once, another adds one.
    type_in(&root, SEAT, "sk-Q7zcanary9");
    confirm_first_load(&cli, &root);
    check("3 stored model names ");
    type_in(&root, PRICES, "my sk-Q7zcanary9");
    confirm_first_load(&cli, &root);
    check("4 stored model names ");
}
