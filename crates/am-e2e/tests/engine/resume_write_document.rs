//! Engine test (AD-8 as amended, AD-10, AD-29 as amended 2026-12-01; epic
//! 3 story 20, the ticket's verify "kill -9 after a write_document call and
//! before the finish resumes to exactly one version holding that call's
//! Markdown"; plan matrix rows 21, 22 and 23): 3.9's resume extended to
//! `write_document`.
//!
//! - Killed between the call's `issued` and its record: the resume leaves
//!   the call issued and writes it once at its place from the journaled
//!   reply's arguments; one record; one version holding the Markdown.
//! - Killed after the record's commit, before the finish: the resume
//!   rebuilds the `EngineResult` from the store's data-free receipt (equal
//!   to the original) and re-sends the in-flight turn once; one version.
//! - Killed twice mid write: one record, one version.
//!
//! In-process kills with 3.9's commit probe (`support/resume.rs`'s
//! `kill_when`: the probe panics right after the first commit whose journal
//! satisfies a predicate, so nothing after it runs). A model that answers
//! from the request, so a fresh and a resumed attempt answer alike. No
//! network, no real model. Written before `write_document` exists.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

use std::path::Path;
use std::sync::{Arc, Mutex};

use am_domain::documents::DocumentWritten;
use am_domain::{
    BoxFuture, CancelSignal, ChatOutcome, ChatRequest, EngineResult, EventSink, LlmProvider,
    ModelCapabilities, Part, ProviderError, StopReason, ToolCall,
};
use am_engine::run::{CommitProbe, RunPlan, StepPlan};
use am_store::{Reader, Store};
use am_tools::write_document::WriteDocument;
use resume_rig::*;
use support::*;
use tokio_util::sync::CancellationToken;

const TOOL: &str = "write_document";
const MD: &str = "# Summary\n\nThe resumed draft canary-resume-md-0c2.\n";
const FINAL: &str = "Saved the summary.";

/// A model that saves [`MD`] once (while the request holds no tool
/// result), then answers [`FINAL`].
struct Saver {
    requests: Mutex<Vec<ChatRequest>>,
}

impl Saver {
    fn arc() -> Arc<Saver> {
        Arc::new(Saver {
            requests: Mutex::new(vec![]),
        })
    }
    fn requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl LlmProvider for Saver {
    fn reports_off_this_mac(&self, _model: &str) -> bool {
        false
    }
    fn account_id(&self) -> String {
        "saver".into()
    }
    fn capabilities(&self, _model: &str) -> ModelCapabilities {
        ModelCapabilities::default()
    }
    fn check_file_parts(&self, _request: &ChatRequest) -> Result<(), ProviderError> {
        Ok(())
    }
    fn stream(
        &self,
        request: ChatRequest,
        _cancel: Arc<dyn CancelSignal>,
        _sink: Arc<dyn EventSink>,
    ) -> BoxFuture<Result<ChatOutcome, ProviderError>> {
        self.requests.lock().unwrap().push(request.clone());
        let answered = request
            .messages
            .iter()
            .flat_map(|m| m.parts.iter())
            .any(|p| matches!(p, Part::EngineResult { .. } | Part::ToolResult { .. }));
        let out = if answered {
            ChatOutcome {
                text: FINAL.into(),
                tool_calls: vec![],
                usage: None,
                stop: StopReason::EndTurn,
                reasoning_chars: 0,
            }
        } else {
            ChatOutcome {
                text: "saving".into(),
                tool_calls: vec![ToolCall {
                    id: "call-1".into(),
                    name: TOOL.into(),
                    arguments_json: serde_json::json!({ "document": DOCUMENT, "markdown": MD })
                        .to_string(),
                }],
                usage: None,
                stop: StopReason::ToolUse,
                reasoning_chars: 0,
            }
        };
        Box::pin(async move { Ok(out) })
    }
}

fn doc_plan(model: Arc<Saver>) -> RunPlan {
    RunPlan {
        document_tool: Some(Arc::new(WriteDocument::new())),
        ..plan(vec![StepPlan {
            grants: [TOOL.to_string()].into_iter().collect(),
            ..documenting(step("summarise", model), DOCUMENT)
        }])
    }
}

/// True once a `write_document` call of `summarise` is `issued`.
fn issued(reader: &Reader) -> bool {
    tools_of_step(reader, "summarise")
        .iter()
        .any(|t| t.tool == TOOL && t.status == "issued")
}

/// True once `summarise`'s write is recorded and no version exists yet.
fn recorded_not_finished(reader: &Reader) -> bool {
    let step = tools_of_step(reader, "summarise");
    let Some(call) = step.first() else {
        return false;
    };
    reader
        .has_document_write(&call.step_run_id)
        .unwrap_or(false)
        && reader.document_versions(DOCUMENT).unwrap().is_empty()
}

/// Resumes `run` and kills that resume right after the first commit whose
/// journal satisfies `when` (a second kill).
async fn kill_resume_when(
    db: &Path,
    run: &str,
    plan: &RunPlan,
    when: impl Fn(&Reader) -> bool + Send + Sync + 'static,
) {
    let (db_path, probe_db) = (db.to_path_buf(), db.to_path_buf());
    let (plan, run) = (plan.clone(), run.to_string());
    let probe: CommitProbe = Arc::new(move |_n: u64| {
        if when(&Reader::open(&probe_db).unwrap()) {
            panic!("{KILLED}");
        }
    });
    let local = tokio::task::LocalSet::new();
    let ended = local
        .run_until(async move {
            tokio::task::spawn_local(async move {
                let store = Store::open(&db_path).unwrap();
                am_engine::resume::resume_run_probed(
                    &store,
                    &run,
                    &plan,
                    CancellationToken::new(),
                    owner(),
                    None,
                    probe,
                )
                .await
                .map(|r| r.outcome.status)
            })
            .await
        })
        .await;
    match ended {
        Err(e) if e.is_panic() => {}
        other => panic!("the resume never reached the hold: {other:?}"),
    }
}

/// After the final resume: the run succeeded; `summarise` has one
/// `write_document` call, `succeeded`, one record; exactly one version of
/// the document, from call 1, whose text is [`MD`]; one Draft.
fn assert_one_version(db: &Path, run: &str, what: &str) {
    let reader = Reader::open(db).unwrap();
    assert_eq!(
        reader.run(run).unwrap().unwrap().status,
        "succeeded",
        "{what}"
    );
    let calls = tools_of_step(&reader, "summarise");
    assert_eq!(
        calls
            .iter()
            .map(|c| (c.tool.as_str(), c.status.as_str()))
            .collect::<Vec<_>>(),
        vec![(TOOL, "succeeded")],
        "{what}: one call, done once"
    );
    let versions = reader.document_versions(DOCUMENT).unwrap();
    assert_eq!(versions.len(), 1, "{what}: {versions:#?}");
    assert_eq!(versions[0].source_call_seq, Some(1), "{what}");
    assert_eq!(
        reader
            .document_version_text(&versions[0].id)
            .unwrap()
            .as_deref(),
        Some(MD),
        "{what}: the version holds the call's Markdown"
    );
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let records: i64 = c
        .query_row("SELECT COUNT(*) FROM document_writes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(records, 1, "{what}: one record");
    let drafts = journal(db)
        .items
        .iter()
        .filter(|i| i.kind == am_domain::InboxKind::Draft)
        .count();
    assert_eq!(drafts, 1, "{what}");
}

/// Row 21: killed between `issued` and the record; resumed once.
#[tokio::test(flavor = "multi_thread")]
async fn killed_between_issued_and_the_record_writes_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let plan = doc_plan(Saver::arc());
    let run = kill_when(&db, &plan, None, issued).await;
    let c = rusqlite::Connection::open(&db).unwrap();
    let before: i64 = c
        .query_row("SELECT COUNT(*) FROM document_writes", [], |r| r.get(0))
        .unwrap_or(0);
    assert_eq!(before, 0, "the kill came before the record");

    let done = resumed(&db, &run, &doc_plan(Saver::arc())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_one_version(&db, &run, "between issued and the record");
}

/// Row 22: killed after the record's commit, before the finish: the resume
/// re-sends the in-flight turn once, with the engine's result rebuilt from
/// the receipt (equal to the original for document D and call 1), and
/// makes exactly one version.
#[tokio::test(flavor = "multi_thread")]
async fn killed_after_the_record_rebuilds_the_result_and_versions_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let run = kill_when(&db, &doc_plan(Saver::arc()), None, recorded_not_finished).await;

    let model = Saver::arc();
    let done = resumed(&db, &run, &doc_plan(model.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let requests = model.requests();
    assert_eq!(requests.len(), 1, "the in-flight turn is re-sent once");
    let rebuilt: Vec<EngineResult> = engine_results(&requests[0])
        .into_iter()
        .map(|(_, r)| r)
        .collect();
    assert_eq!(
        rebuilt,
        vec![EngineResult::document_written(&DocumentWritten {
            document_id: DOCUMENT.into(),
            call_seq: 1,
        })],
        "rebuilt from the receipt"
    );
    assert!(tool_results(&requests[0]).is_empty());
    assert_one_version(&db, &run, "after the record");
}

/// Row 23: killed between `issued` and the record, then killed again the
/// same way during the first resume: one record and one version after the
/// final resume.
#[tokio::test(flavor = "multi_thread")]
async fn killed_twice_mid_write_records_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let run = kill_when(&db, &doc_plan(Saver::arc()), None, issued).await;
    kill_resume_when(&db, &run, &doc_plan(Saver::arc()), issued).await;

    let done = resumed(&db, &run, &doc_plan(Saver::arc())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_one_version(&db, &run, "two kills mid write");
}
