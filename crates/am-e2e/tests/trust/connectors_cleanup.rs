//! Story 4.7 (4.7a) trust test (AD-39, AD-30, AD-32, AD-15, AD-10): a
//! Local Repository load claims each dropped file once, stores it as an
//! untrusted record, and only after the transaction that stored it
//! committed applies the Source's `cleanup`: `archive` (the default) moves
//! it to `drop-archive/<source-id>/`, `keep` leaves it, `delete` (set
//! through the engine's policy directly; `agentic validate` refuses it
//! until story 4.17's typed confirmation) removes it. A writer failure
//! before commit, an interrupted claim, a cleanup failure after commit and
//! a corrupt PDF each leave the owner's file where it was.
//!
//! Pinned here (tests first, 2026-12-14):
//!
//! ```text
//! am_app::sources::{SourcesContext { places, identity, terminal, extract }, sources(args, ctx, out, err)}
//!     args: load <source-id> [--project <folder>]; prints `load <run-id> <status>: ...`
//! am_app::extract::IsolatedCommand::for_tests(program, args, helper)   (test-support)
//! am_app::extract::file_extract(&IsolatedCommand, root) -> Arc<dyn am_domain::FileExtract>
//! am_domain::{CleanupPolicy, SourceSpec, LoadLimits, Connector, FileExtract}
//! am_domain::RuntimeLayout::{drop(source), drop_archive(source), records_of(source)}
//! am_connectors::LocalRepository::new(&RuntimeLayout, source_id)
//! am_engine::sources::{run_load(&Store, Actor, &SourceSpec, &LoadDeps, StopMark) -> Result<LoadOutcome, String>, LoadDeps}
//! am_store::{SourceRecordRow, ProcessedFileRow, LoadCommand}; WriteCommand::Load(LoadCommand)
//! am_store::Reader::{source_records(source), processed_files(source), load_runs(source)}
//! am_store::testing::fail_load_commit_of(sha256)                       (test-support)
//! ```
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use std::path::Path;
use std::sync::Arc;

use am_domain::{Actor, CleanupPolicy, LoadLimits, SourceSpec};
use am_store::{LoadCommand, WriteCommand};
use drop_rig::{Env, five, sha256};

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn engine() -> Actor {
    Actor::System {
        component: "engine".into(),
    }
}

/// Five kinds dropped, each claimed once by `agentic sources load`: the
/// text file a text record, the others file records with their name and
/// hash and an owner-only copy; every record untrusted, marked at rest.
/// With no `cleanup` set each file is moved to `drop-archive/<source-id>/`
/// after the load committed.
#[tokio::test]
async fn five_kinds_are_claimed_once_stored_untrusted_and_archived_by_default() {
    let env = Env::confirmed();
    let files = five("alpha");
    for (name, bytes) in &files {
        env.put("drops", name, bytes);
    }
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.out.contains("succeeded"), "{}", ran.all());

    let records = env.records("drops");
    assert_eq!(records.len(), 5, "{records:?}");
    for (name, bytes) in &files {
        let r = records
            .iter()
            .find(|r| &r.file_name == name)
            .unwrap_or_else(|| panic!("no record of {name}: {records:?}"));
        assert_eq!(r.sha256, sha256(bytes), "{name}");
        assert_eq!(r.size, bytes.len() as u64, "{name}");
        assert!(r.tainted, "{name}: a record is untrusted");
        assert_eq!(r.load_run_id, ran.run_id(), "{name}");
        if name.ends_with(".txt") {
            assert_eq!(r.kind, "text", "{name}");
            assert!(r.record_path.is_none(), "{name}");
            let text = r.text.as_ref().expect("a text record holds its text");
            assert!(
                am_store::person_words(text).contains("plain notes alpha"),
                "{text:?}"
            );
        } else {
            assert_eq!(r.kind, "file", "{name}");
            let path = env.layout.records_of("drops").join(&r.sha256);
            assert_eq!(std::fs::read(&path).unwrap(), *bytes, "{name}: the copy");
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{name}: owner-only copy");
        }
        if name.ends_with(".pdf") {
            let text = r.text.as_ref().expect("a PDF keeps its text layer");
            assert!(am_store::person_words(text).contains("pdf text alpha"));
        }
    }
    // Taint is marked at rest, on every row.
    let db = rusqlite::Connection::open(env.layout.state_db()).unwrap();
    let clean: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM source_records WHERE taint IS NOT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(clean, 0);
    // Claimed once each.
    let claims = env.reader().processed_files("drops").unwrap();
    assert_eq!(claims.len(), 5);
    assert!(claims.iter().all(|c| c.state == "loaded" && c.claims == 1));
    // Archived, never deleted.
    assert!(env.names(&env.drop_dir("drops")).is_empty());
    let mut want: Vec<String> = files.iter().map(|(n, _)| n.clone()).collect();
    want.sort();
    assert_eq!(env.names(&env.archive_dir("drops")), want);
    assert!(
        !env.archive_dir("drops").starts_with(env.drop_dir("drops")),
        "the archive is beside the drop folder, never inside it"
    );
    // A load run is a run of kind `load`, one step, no model call.
    let run = env.reader().run(&ran.run_id()).unwrap().unwrap();
    assert_eq!(run.status, "succeeded");
    let steps = env.reader().steps(&ran.run_id()).unwrap();
    assert_eq!(steps.len(), 1);
    assert!(
        env.reader()
            .calls_for_run(&ran.run_id())
            .unwrap()
            .is_empty()
    );
}

/// `keep` leaves each file in place after its load.
#[tokio::test]
async fn keep_leaves_the_files_in_the_drop_folder() {
    let env = Env::confirmed();
    env.put("kept", "notes.txt", b"kept notes\n");
    env.put("kept", "picture.png", &drop_rig::png("kept"));
    let ran = env.load("kept").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.records("kept").len(), 2);
    assert_eq!(
        env.names(&env.drop_dir("kept")),
        vec!["notes.txt".to_string(), "picture.png".to_string()]
    );
    assert!(env.names(&env.archive_dir("kept")).is_empty());
}

/// `delete`, set through the engine's cleanup policy directly, removes
/// each file after its load committed; its records and copies stay.
#[tokio::test]
async fn delete_set_through_the_engine_removes_the_files_after_commit() {
    let env = Env::confirmed();
    let files = five("delta");
    for (name, bytes) in &files {
        env.put("drops", name, bytes);
    }
    let opened = env.open();
    let spec = SourceSpec {
        id: "drops".into(),
        connector: "local-repository".into(),
        owner_seat: "keeper".into(),
        cleanup: CleanupPolicy::Delete,
        table_output: false,
        limits: LoadLimits::default(),
    };
    let deps = am_engine::sources::LoadDeps {
        connector: Arc::new(am_connectors::LocalRepository::new(&opened.layout, "drops")),
        extract: am_app::extract::file_extract(
            &drop_rig::isolated(&env.helper),
            &env.drop_dir("drops"),
        ),
        key: am_store::audit_key::AuditKey::open(&env.layout).unwrap(),
    };
    let mark = am_engine::sources::StopMark::now(&opened.store).unwrap();
    let outcome = am_engine::sources::run_load(&opened.store, owner(), &spec, &deps, mark)
        .await
        .unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    drop(opened);
    assert!(env.names(&env.drop_dir("drops")).is_empty());
    assert!(env.names(&env.archive_dir("drops")).is_empty());
    let records = env.records("drops");
    assert_eq!(records.len(), 5);
    for r in records.iter().filter(|r| r.kind == "file") {
        assert!(env.layout.records_of("drops").join(&r.sha256).is_file());
    }
}

/// Story 4.18c (owner, 2026-12-17: PR 211 Q1, PR 217 Q1): `agentic
/// validate` accepts `cleanup: delete`; a person's Reload confirms it only
/// with the Source id typed (`widening_reload_cleanup_delete.rs`).
#[test]
fn validate_accepts_cleanup_delete() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    am_testkit::copy_tree(&am_testkit::fixture("projects/drop-folder"), &root);
    let validate = |root: &std::path::Path| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = am_app::cli::validate(
            &["--template".into(), root.to_string_lossy().into_owned()],
            &mut out,
            &mut err,
        );
        (
            code,
            format!(
                "{}\n{}",
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap()
            ),
        )
    };
    let (code, words) = validate(&root);
    assert_eq!(code, 0, "{words}");
    let source = root.join("sources/drops.yaml");
    let text = std::fs::read_to_string(&source).unwrap();
    std::fs::write(&source, text.replace("output:", "cleanup: delete\noutput:")).unwrap();
    let (code, words) = validate(&root);
    assert_eq!(code, 0, "{words}");
    assert!(!words.contains("not accepted yet"), "{words}");
}

/// A writer failure injected before commit leaves the file in place, with
/// a Failure item naming it, and no record.
#[tokio::test]
async fn a_writer_failure_before_commit_leaves_the_file_with_a_failure_item() {
    let env = Env::confirmed();
    let bytes = b"commit fails for this one\n".to_vec();
    env.put("drops", "fails.txt", &bytes);
    am_store::testing::fail_load_commit_of(&sha256(&bytes));
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(env.records("drops").is_empty());
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["fails.txt"]);
    assert!(env.names(&env.archive_dir("drops")).is_empty());
    let items = env.items(&ran.run_id());
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].kind, am_domain::InboxKind::Failure);
    assert!(items[0].body.words().contains("fails.txt"), "{items:?}");
    let run = env.reader().run(&ran.run_id()).unwrap().unwrap();
    assert_eq!(run.status, "failed");
}

/// A kill -9 between claim and commit (the claim committed, the process
/// gone, its load run left running) leaves the file, and the next load
/// after the restart loads it once.
#[tokio::test]
async fn an_interrupted_claim_is_loaded_once_after_restart() {
    let env = Env::confirmed();
    let bytes = b"claimed before the crash\n".to_vec();
    env.put("drops", "crash.txt", &bytes);
    {
        let opened = env.open();
        let w = opened.store.writer();
        let run_id = am_store::new_id();
        w.exec(
            owner(),
            WriteCommand::Load(LoadCommand::Begin {
                run_id: run_id.clone(),
                step_run_id: am_store::new_id(),
                source_id: "drops".into(),
                origin: "manual".into(),
            }),
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::Load(LoadCommand::Claim {
                run_id,
                source_id: "drops".into(),
                sha256: sha256(&bytes),
                content: content_of(&env, &bytes),
                file_name: "crash.txt".into(),
                size: bytes.len() as u64,
            }),
        )
        .unwrap();
        // The process dies here: nothing more is written.
    }
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["crash.txt"]);
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(env.records("drops").len(), 1);
    let claims = env.reader().processed_files("drops").unwrap();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].state, "loaded");
    assert_eq!(claims[0].claims, 2, "retried once");
    assert_eq!(env.names(&env.archive_dir("drops")), vec!["crash.txt"]);
    // The interrupted load run is ended, not left running.
    let loads = env.reader().load_runs("drops").unwrap();
    assert_eq!(loads.len(), 2);
    assert!(loads.iter().all(|r| r.status != "running"), "{loads:?}");
    // Loaded once: a later load stores nothing more.
    let again = env.load("drops").await;
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(env.records("drops").len(), 1);
}

/// A cleanup failure after commit raises a Notice; the file stays and is
/// never loaded again.
#[tokio::test]
async fn a_cleanup_failure_after_commit_raises_a_notice_and_never_reloads() {
    let env = Env::confirmed();
    env.put("drops", "stuck.txt", b"cleanup cannot move me\n");
    // The archive folder's place holds a file, so the move fails.
    drop_rig::private_dir(env.archive_dir("drops").parent().unwrap());
    std::fs::write(env.archive_dir("drops"), b"in the way").unwrap();
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "the load committed: {}", ran.all());
    assert_eq!(env.records("drops").len(), 1);
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["stuck.txt"]);
    let notices = env.reader().open_notices().unwrap();
    let notice = notices
        .iter()
        .find(|n| n.kind == "load_cleanup_failed")
        .unwrap_or_else(|| panic!("no cleanup notice: {notices:?}"));
    assert!(notice.title.contains("drops"), "{notice:?}");
    let again = env.load("drops").await;
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(env.records("drops").len(), 1, "never loaded again");
    assert!(again.out.contains("stuck.txt"), "{}", again.all());
    // Review round 2: a cleanup that ran (and failed, with its notice) is
    // not run again, so no second notice.
    let raised = env
        .reader()
        .open_notices()
        .unwrap()
        .iter()
        .filter(|n| n.kind == "load_cleanup_failed")
        .count();
    assert_eq!(raised, 1, "{}", again.all());
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["stuck.txt"]);
}

/// Review round 2: under `keep`, a later load never runs a cleanup on the
/// kept file, so a later switch to `archive` touches only new files.
#[tokio::test]
async fn a_kept_file_is_never_cleaned_up_by_a_later_load() {
    let env = Env::confirmed();
    env.put("kept", "stays.txt", b"kept by the owner\n");
    let first = env.load("kept").await;
    assert_eq!(first.code, 0, "{}", first.all());
    let again = env.load("kept").await;
    assert_eq!(again.code, 0, "{}", again.all());
    assert!(!again.out.contains("cleanup runs now"), "{}", again.all());
    assert_eq!(env.names(&env.drop_dir("kept")), vec!["stays.txt"]);
}

/// A corrupt PDF stays in the drop folder with a Failure item naming it.
#[tokio::test]
async fn a_corrupt_pdf_stays_with_a_failure_item() {
    let env = Env::confirmed();
    env.put("drops", "broken.pdf", b"%PDF-1.4\nthis is not a PDF body\n");
    env.put("drops", "fine.txt", b"fine\n");
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    let records = env.records("drops");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].file_name, "fine.txt");
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["broken.pdf"]);
    let items = env.items(&ran.run_id());
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(items[0].body.words().contains("broken.pdf"), "{items:?}");
    let claims = env.reader().processed_files("drops").unwrap();
    let broken = claims.iter().find(|c| c.file_name == "broken.pdf").unwrap();
    assert_eq!(broken.state, "failed");
}

/// A Source with a table output is refused by this runner, nothing read.
#[tokio::test]
async fn a_table_output_source_is_refused_with_table_loads_come_later() {
    let env = Env::confirmed();
    env.put("tabled", "rows.csv", b"ref\na\n");
    let ran = env.load("tabled").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("table loads come later"), "{}", ran.all());
    assert!(env.reader().processed_files("tabled").unwrap().is_empty());
    assert_eq!(env.names(&env.drop_dir("tabled")), vec!["rows.csv"]);
}

/// The load is the owner's command: it runs only in an interactive
/// terminal, and opens nothing otherwise.
#[tokio::test]
async fn a_load_runs_only_in_an_interactive_terminal() {
    let env = Env::confirmed();
    env.put("drops", "notes.txt", b"n\n");
    let ran = env
        .load_with(
            "drops",
            Ok(drop_rig::isolated(&env.helper)),
            am_testkit::FakeTerminal::piped(),
        )
        .await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.err.contains("interactive terminal"), "{}", ran.all());
    assert!(env.records("drops").is_empty());
}

/// Review round 1: a load that committed but whose cleanup never ran (the
/// process stopped between them: its commit written here directly) is
/// cleaned up by the next load, which stores nothing twice.
#[tokio::test]
async fn a_committed_file_whose_cleanup_never_ran_is_archived_by_the_next_load() {
    let env = Env::confirmed();
    let bytes = b"committed, never archived\n".to_vec();
    env.put("drops", "late.txt", &bytes);
    let hash = sha256(&bytes);
    {
        let opened = env.open();
        let w = opened.store.writer();
        let run_id = am_store::new_id();
        w.exec(
            owner(),
            WriteCommand::Load(LoadCommand::Begin {
                run_id: run_id.clone(),
                step_run_id: am_store::new_id(),
                source_id: "drops".into(),
                origin: "manual".into(),
            }),
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::Load(LoadCommand::Claim {
                run_id: run_id.clone(),
                source_id: "drops".into(),
                sha256: hash.clone(),
                content: content_of(&env, &bytes),
                file_name: "late.txt".into(),
                size: bytes.len() as u64,
            }),
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::Load(LoadCommand::Commit {
                run_id,
                cleanup: CleanupPolicy::Archive,
                stamp: stamp_of(&env.drop_dir("drops").join("late.txt")),
                content: content_of(&env, &bytes),
                record: Box::new(am_store::NewSourceRecord {
                    id: am_store::new_id(),
                    source_id: "drops".into(),
                    connector: "local-repository".into(),
                    kind: "text".into(),
                    file_name: "late.txt".into(),
                    sha256: hash.clone(),
                    size: bytes.len() as u64,
                    media_type: "text/plain".into(),
                    text: Some(am_domain::UntrustedData::text(
                        "test",
                        "committed, never archived\n",
                    )),
                    notice: None,
                    record_path: None,
                }),
            }),
        )
        .unwrap();
    }
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["late.txt"]);
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        env.names(&env.drop_dir("drops")).is_empty(),
        "{}",
        ran.all()
    );
    assert_eq!(env.names(&env.archive_dir("drops")), vec!["late.txt"]);
    assert_eq!(env.records("drops").len(), 1);
}

/// Review round 1: an archive move never replaces a file already in the
/// archive under the same name; the loaded file takes the next name.
#[tokio::test]
async fn an_archive_name_already_taken_is_never_overwritten() {
    let env = Env::confirmed();
    std::fs::create_dir_all(env.archive_dir("drops")).unwrap();
    std::fs::write(env.archive_dir("drops").join("same.txt"), b"older\n").unwrap();
    let bytes = b"newer content\n".to_vec();
    env.put("drops", "same.txt", &bytes);
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        std::fs::read(env.archive_dir("drops").join("same.txt")).unwrap(),
        b"older\n"
    );
    let moved = format!("{}-same.txt", &sha256(&bytes)[..12]);
    assert_eq!(
        std::fs::read(env.archive_dir("drops").join(&moved)).unwrap(),
        bytes
    );
    assert!(env.names(&env.drop_dir("drops")).is_empty());
}

/// Review round 1: only a person starts a `manual` load and only the app a
/// `trigger` one; a seat, the Assistant, or the app claiming `manual` (to
/// pass Stop everything) is refused and starts nothing.
#[test]
fn a_load_starts_only_with_the_origin_of_its_actor() {
    let env = Env::confirmed();
    let opened = env.open();
    let w = opened.store.writer();
    let refused = [
        (engine(), "manual"),
        (owner(), "trigger"),
        (
            Actor::Seat {
                seat: "keeper".into(),
                run: uuid::Uuid::now_v7(),
                step: "work".into(),
            },
            "manual",
        ),
        (
            Actor::Assistant {
                proposal: uuid::Uuid::now_v7(),
            },
            "manual",
        ),
    ];
    for (actor, origin) in refused {
        let r = w.exec(
            actor.clone(),
            WriteCommand::Load(LoadCommand::Begin {
                run_id: am_store::new_id(),
                step_run_id: am_store::new_id(),
                source_id: "drops".into(),
                origin: origin.into(),
            }),
        );
        assert!(r.is_err(), "{actor:?} started a {origin} load");
    }
    assert!(
        opened
            .store
            .reader()
            .unwrap()
            .load_runs("drops")
            .unwrap()
            .is_empty()
    );
}

fn spec_with(cleanup: CleanupPolicy) -> SourceSpec {
    SourceSpec {
        id: "drops".into(),
        connector: "local-repository".into(),
        owner_seat: "keeper".into(),
        cleanup,
        table_output: false,
        limits: LoadLimits::default(),
    }
}

/// The audit log's hash of `bytes` in `env`'s project (story 5.55).
fn content_of(env: &Env, bytes: &[u8]) -> am_store::audit_key::ContentTag {
    use std::io::Write;
    let key = am_store::audit_key::AuditKey::open(&env.layout).unwrap();
    let mut tagger = key.content_tagger();
    tagger.write_all(bytes).unwrap();
    tagger.finish()
}

async fn engine_load(env: &Env, cleanup: CleanupPolicy) -> am_engine::sources::LoadOutcome {
    let opened = env.open();
    // As `agentic sources load` does after the open.
    am_engine::sources::end_interrupted_loads(&opened.store).unwrap();
    let deps = am_engine::sources::LoadDeps {
        connector: Arc::new(am_connectors::LocalRepository::new(&opened.layout, "drops")),
        extract: am_app::extract::file_extract(
            &drop_rig::isolated(&env.helper),
            &env.drop_dir("drops"),
        ),
        key: am_store::audit_key::AuditKey::open(&env.layout).unwrap(),
    };
    let mark = am_engine::sources::StopMark::now(&opened.store).unwrap();
    am_engine::sources::run_load(&opened.store, owner(), &spec_with(cleanup), &deps, mark)
        .await
        .unwrap()
}

/// Owner, 2026-12-14 (PR 184, question 1): under `delete`, a copy whose
/// content was loaded already is left in the drop folder (never deleted:
/// it was not itself loaded).
#[tokio::test]
async fn under_delete_a_copy_of_loaded_content_is_left() {
    let env = Env::confirmed();
    env.put("drops", "first.txt", b"same words\n");
    let first = engine_load(&env, CleanupPolicy::Delete).await;
    assert_eq!(first.loaded, 1, "{first:?}");
    assert!(env.names(&env.drop_dir("drops")).is_empty());
    env.put("drops", "second.txt", b"same words\n");
    let again = engine_load(&env, CleanupPolicy::Delete).await;
    assert_eq!(again.loaded, 0, "{again:?}");
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["second.txt"]);
    assert!(env.names(&env.archive_dir("drops")).is_empty());
}

/// Owner, 2026-12-14 (PR 184, question 6): switching cleanup to `delete`
/// never applies to a file loaded before the switch, a leftover from a
/// crash included: its owed cleanup keeps the policy it was loaded under.
/// Only files loaded after the switch are deleted.
#[tokio::test]
async fn a_switch_to_delete_applies_only_to_files_loaded_after_it() {
    let env = Env::confirmed();
    let bytes = b"loaded under archive, cleanup lost in a crash\n".to_vec();
    env.put("drops", "before.txt", &bytes);
    let hash = sha256(&bytes);
    {
        let opened = env.open();
        let w = opened.store.writer();
        let run_id = am_store::new_id();
        w.exec(
            owner(),
            WriteCommand::Load(LoadCommand::Begin {
                run_id: run_id.clone(),
                step_run_id: am_store::new_id(),
                source_id: "drops".into(),
                origin: "manual".into(),
            }),
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::Load(LoadCommand::Claim {
                run_id: run_id.clone(),
                source_id: "drops".into(),
                sha256: hash.clone(),
                content: content_of(&env, &bytes),
                file_name: "before.txt".into(),
                size: bytes.len() as u64,
            }),
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::Load(LoadCommand::Commit {
                run_id,
                cleanup: CleanupPolicy::Archive,
                stamp: stamp_of(&env.drop_dir("drops").join("before.txt")),
                content: content_of(&env, &bytes),
                record: Box::new(am_store::NewSourceRecord {
                    id: am_store::new_id(),
                    source_id: "drops".into(),
                    connector: "local-repository".into(),
                    kind: "text".into(),
                    file_name: "before.txt".into(),
                    sha256: hash.clone(),
                    size: bytes.len() as u64,
                    media_type: "text/plain".into(),
                    text: Some(am_domain::UntrustedData::text("test", "x")),
                    notice: None,
                    record_path: None,
                }),
            }),
        )
        .unwrap();
    }
    env.put("drops", "after.txt", b"loaded after the switch\n");
    let ran = engine_load(&env, CleanupPolicy::Delete).await;
    assert_eq!(ran.status, "succeeded", "{ran:?}");
    assert!(env.names(&env.drop_dir("drops")).is_empty(), "{ran:?}");
    assert_eq!(
        env.names(&env.archive_dir("drops")),
        vec!["before.txt"],
        "the earlier file is archived, never deleted"
    );
    assert_eq!(env.records("drops").len(), 2);
}

/// PR 184 review: under `archive`, a file dropped again with the same name
/// and content after the first was archived is archived too (it is a copy,
/// not the loaded file); a file kept under `keep` stays when the Source
/// later switches to `archive`.
#[tokio::test]
async fn a_same_name_redrop_is_archived_and_a_kept_file_stays() {
    let env = Env::confirmed();
    env.put("drops", "again.txt", b"dropped twice\n");
    assert_eq!(env.load("drops").await.code, 0);
    assert_eq!(env.names(&env.archive_dir("drops")), vec!["again.txt"]);
    env.put("drops", "again.txt", b"dropped twice\n");
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        env.names(&env.drop_dir("drops")).is_empty(),
        "{}",
        ran.all()
    );
    assert_eq!(env.names(&env.archive_dir("drops")).len(), 2);
    assert_eq!(env.records("drops").len(), 1);

    env.put("drops", "kept.txt", b"kept by the owner\n");
    let kept = engine_load(&env, CleanupPolicy::Keep).await;
    assert_eq!(kept.loaded, 1, "{kept:?}");
    let switched = engine_load(&env, CleanupPolicy::Archive).await;
    assert_eq!(switched.status, "succeeded", "{switched:?}");
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["kept.txt"]);
}

/// PR 184 final review: an identical file dropped again and again under
/// the same name is archived every time (never left, never overwritten).
#[tokio::test]
async fn every_identical_redrop_is_archived() {
    let env = Env::confirmed();
    for _ in 0..5 {
        env.put("drops", "same.txt", b"dropped again and again\n");
        let ran = env.load("drops").await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert!(
            env.names(&env.drop_dir("drops")).is_empty(),
            "{}",
            ran.all()
        );
    }
    assert_eq!(env.names(&env.archive_dir("drops")).len(), 5);
    assert_eq!(env.records("drops").len(), 1);
}

/// PR 184 final review: the loaded file is told by its identity, not its
/// name: a kept file replaced by a re-drop with the same name and content
/// is a copy, archived under `archive`; the kept file itself stays.
#[tokio::test]
async fn a_kept_file_replaced_by_a_redrop_is_a_copy() {
    let env = Env::confirmed();
    env.put("drops", "kept.txt", b"kept by the owner\n");
    let kept = engine_load(&env, CleanupPolicy::Keep).await;
    assert_eq!(kept.loaded, 1, "{kept:?}");
    std::fs::remove_file(env.drop_dir("drops").join("kept.txt")).unwrap();
    env.put("drops", "kept.txt", b"kept by the owner\n");
    let again = engine_load(&env, CleanupPolicy::Archive).await;
    assert_eq!(again.status, "succeeded", "{again:?}");
    assert!(env.names(&env.drop_dir("drops")).is_empty(), "{again:?}");
    assert_eq!(env.names(&env.archive_dir("drops")), vec!["kept.txt"]);
}

/// The identity a load stores for a dropped file (as the connector reads it).
fn stamp_of(path: &std::path::Path) -> am_domain::FileStamp {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).unwrap();
    am_domain::FileStamp {
        dev: m.dev(),
        ino: m.ino(),
        len: m.len(),
        modified_ns: i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
        changed_ns: i128::from(m.ctime()) * 1_000_000_000 + i128::from(m.ctime_nsec()),
    }
}

fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn chmod(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The connector of `drops` and its one waiting file.
fn acquired(env: &Env) -> (am_connectors::LocalRepository, am_domain::Acquired) {
    use am_domain::Connector;
    let connector = am_connectors::LocalRepository::new(&env.layout, "drops");
    let mut items = connector.acquire().unwrap().items;
    assert_eq!(items.len(), 1, "{items:?}");
    (connector, items.remove(0))
}

/// Story 12.34 (DR-590, AD-13): a load takes the other users' rights from a
/// file before it archives it, and gives none. The bytes, the name and the
/// modification time stay.
#[tokio::test]
async fn an_archived_file_is_readable_by_its_owner_only() {
    let env = Env::confirmed();
    let rows = [
        ("copied.txt", 0o644, 0o600),
        ("shared.txt", 0o666, 0o600),
        ("read-only.txt", 0o444, 0o400),
        ("program.txt", 0o755, 0o700),
        ("private.txt", 0o600, 0o600),
    ];
    let mut before = Vec::new();
    for (name, loose, _) in rows {
        let path = env.put("drops", name, name.as_bytes());
        chmod(&path, loose);
        before.push(std::fs::metadata(&path).unwrap().modified().unwrap());
    }
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(env.names(&env.drop_dir("drops")).is_empty());
    for ((name, loose, want), before) in rows.into_iter().zip(before) {
        let path = env.archive_dir("drops").join(name);
        assert_eq!(mode(&path), want, "{name} was {loose:o}");
        assert_eq!(std::fs::read(&path).unwrap(), name.as_bytes());
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(modified, before, "{name}");
    }
}

/// Story 12.34: under `keep` the person's file keeps its mode.
#[tokio::test]
async fn a_kept_file_keeps_its_mode() {
    let env = Env::confirmed();
    let path = env.put("kept", "notes.txt", b"kept notes\n");
    chmod(&path, 0o644);
    assert_eq!(env.load("kept").await.code, 0);
    assert_eq!(mode(&path), 0o644);
}

/// Story 12.34: a file put in the loaded one's place after the load, or a
/// link to another file, is not archived and keeps its mode.
#[test]
fn a_file_swapped_in_after_the_load_keeps_its_mode_and_place() {
    use am_domain::Connector;
    let env = Env::confirmed();
    let path = env.put("drops", "notes.txt", b"the loaded one\n");
    let (connector, item) = acquired(&env);
    std::fs::remove_file(&path).unwrap();
    env.put("drops", "notes.txt", b"the loaded one\n");
    chmod(&path, 0o644);
    connector
        .cleanup(&item, CleanupPolicy::Archive)
        .unwrap_err();
    assert_eq!(mode(&path), 0o644);

    let elsewhere = env.dir.path().join("elsewhere.txt");
    std::fs::rename(&path, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    connector
        .cleanup(&item, CleanupPolicy::Archive)
        .unwrap_err();
    assert_eq!(mode(&elsewhere), 0o644);
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["notes.txt"]);
    assert!(env.names(&env.archive_dir("drops")).is_empty());
}

/// Story 12.34: a file whose move to the archive fails is put back in the
/// drop folder, whole and owner-only, so it does not block the next start.
#[test]
fn a_file_put_back_is_owner_only() {
    use am_domain::Connector;
    let env = Env::confirmed();
    let path = env.put("drops", "notes.txt", b"put back\n");
    chmod(&path, 0o644);
    let (connector, item) = acquired(&env);
    let archive = env.archive_dir("drops");
    drop_rig::private_dir(archive.parent().unwrap());
    drop_rig::private_dir(&archive);
    chmod(&archive, 0o500);
    let done = connector.cleanup(&item, CleanupPolicy::Archive);
    chmod(&archive, 0o700);
    let why = done.unwrap_err();
    assert!(why.contains("put back"), "{why}");
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["notes.txt"]);
    assert_eq!(std::fs::read(&path).unwrap(), b"put back\n");
    assert_eq!(mode(&path), 0o600);
}

/// Story 12.34: a move cut in half is finished only for a file of the
/// runtime folder's owner. (A test cannot make a file of another owner, so
/// the owner asked for is another one here.)
#[test]
fn a_move_of_another_owners_file_is_never_finished() {
    use std::os::unix::fs::MetadataExt;
    let env = Env::confirmed();
    let hidden = env.put("drops", &format!(".loaded-{}", sha256(b"x")), b"x");
    drop_rig::private_dir(&env.layout.drops());
    let archive = env.archive_dir("drops");
    drop_rig::private_dir(archive.parent().unwrap());
    drop_rig::private_dir(&archive);
    let kept = archive.join("notes.txt");
    std::fs::hard_link(&hidden, &kept).unwrap();
    let owner = std::fs::metadata(&hidden).unwrap().uid();
    let connector = am_connectors::LocalRepository::new(&env.layout, "drops");
    connector.finish_moves(owner + 1);
    assert!(hidden.exists() && kept.exists());
    connector.finish_moves(owner);
    assert!(!hidden.exists() && kept.exists());
}

/// Story 12.35 (DR-597): the start never removes the last copy. The file's
/// other name is deleted, or another file is put in its place, after the
/// start found it and before the hidden name would be removed: the hidden
/// name stays, with its bytes. With both names in place it is removed.
#[test]
fn the_last_copy_is_kept_when_the_other_name_goes_during_the_start() {
    use std::os::unix::fs::MetadataExt;
    let gone = |kept: &Path| std::fs::remove_file(kept).unwrap();
    let replaced = |kept: &Path| {
        std::fs::remove_file(kept).unwrap();
        std::fs::write(kept, b"another file\n").unwrap();
    };
    let untouched = |_: &Path| {};
    type Meanwhile = dyn Fn(&Path);
    let rows: [(&str, &Meanwhile, bool); 3] = [
        ("deleted", &gone, true),
        ("replaced", &replaced, true),
        ("untouched", &untouched, false),
    ];
    for (row, meanwhile, stays) in rows {
        for archived in [true, false] {
            let row = format!("{row}, archived {archived}");
            let env = Env::confirmed();
            let bytes = b"the only copy\n";
            let hidden = env.put("drops", &format!(".loaded-{}", sha256(bytes)), bytes);
            drop_rig::private_dir(&env.layout.drops());
            let archive = env.archive_dir("drops");
            drop_rig::private_dir(archive.parent().unwrap());
            drop_rig::private_dir(&archive);
            let folder = if archived {
                archive
            } else {
                env.drop_dir("drops")
            };
            let kept = folder.join("notes.txt");
            std::fs::hard_link(&hidden, &kept).unwrap();
            let owner = std::fs::metadata(&hidden).unwrap().uid();

            let found = std::cell::RefCell::new(Vec::new());
            am_connectors::LocalRepository::new(&env.layout, "drops").finish_moves_after(
                owner,
                &|other| {
                    found.borrow_mut().push(other.to_path_buf());
                    meanwhile(other);
                },
            );

            assert_eq!(found.into_inner(), vec![kept.clone()], "{row}");
            assert_eq!(hidden.exists(), stays, "{row}");
            let whole = if stays { &hidden } else { &kept };
            assert_eq!(std::fs::read(whole).unwrap(), bytes, "{row}");
        }
    }
}

/// Story 12.34: a file whose mode cannot be changed (locked in the Finder)
/// stays in the drop folder, whole, and the load's Notice says why.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_file_whose_mode_cannot_be_changed_stays_with_a_notice() {
    let env = Env::confirmed();
    let path = env.put("drops", "locked.txt", b"locked\n");
    chmod(&path, 0o644);
    let chflags = |flag: &str| {
        let ran = std::process::Command::new("/usr/bin/chflags")
            .arg(flag)
            .arg(&path)
            .status()
            .unwrap();
        assert!(ran.success(), "chflags {flag}");
    };
    chflags("uchg");
    let ran = env.load("drops").await;
    chflags("nouchg");
    assert_eq!(ran.code, 0, "the load committed: {}", ran.all());
    assert_eq!(env.records("drops").len(), 1);
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["locked.txt"]);
    assert_eq!(std::fs::read(&path).unwrap(), b"locked\n");
    assert_eq!(mode(&path), 0o644);
    let notices = env.reader().open_notices().unwrap();
    let notice = notices
        .iter()
        .find(|n| n.kind == "load_cleanup_failed")
        .unwrap_or_else(|| panic!("no cleanup notice: {notices:?}"));
    let am_domain::UntrustedContent::Text(detail) = notice.detail.content() else {
        panic!("{notice:?}");
    };
    assert!(detail.contains("read by other users"), "{detail}");
}

/// Owner, 2026-12-14 (PR 184): a copy of loaded content whose move to the
/// archive fails raises a Notice naming the file (once while it is open),
/// not only a line in the load's log.
#[tokio::test]
async fn a_copy_whose_archive_move_fails_raises_a_notice() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::confirmed();
    env.put("drops", "first.txt", b"one content, two names\n");
    let first = engine_load(&env, CleanupPolicy::Archive).await;
    assert_eq!(first.loaded, 1, "{first:?}");
    let archive = env.archive_dir("drops");
    std::fs::set_permissions(&archive, std::fs::Permissions::from_mode(0o500)).unwrap();
    env.put("drops", "copy.txt", b"one content, two names\n");
    let open = |env: &Env| {
        env.reader()
            .open_notices()
            .unwrap()
            .into_iter()
            .filter(|n| n.kind == "load_duplicate_left")
            .collect::<Vec<_>>()
    };
    let again = engine_load(&env, CleanupPolicy::Archive).await;
    let third = engine_load(&env, CleanupPolicy::Archive).await;
    std::fs::set_permissions(&archive, std::fs::Permissions::from_mode(0o700)).unwrap();
    let raised = open(&env);
    assert_eq!(raised.len(), 1, "{again:?} {third:?} {raised:?}");
    let am_domain::UntrustedContent::Text(detail) = raised[0].detail.content() else {
        panic!("{raised:?}");
    };
    assert!(detail.contains("copy.txt"), "{detail}");
    assert!(raised[0].title.contains("drops"), "{raised:?}");
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["copy.txt"]);
}
