//! Owner, 2026-12-08 (DR-131 narrowed for this one case): when Ollama
//! answers HTTP 200 and then reports an error line in its NDJSON stream, the
//! step's words a person reads (the step's reason, the Failure item, the
//! left try's run-log line) also say what Ollama said, redacted, on one
//! line, with no control, ANSI or hidden characters, and cut to 200
//! characters (so the run-log line, which the store keeps to 300, still
//! closes its quote). Only a stream error from the `local-ollama` Account; the
//! audit log keeps its fixed words; every other Account and every other
//! error keeps DR-131's words (`fallback_chain.rs`, `loop_caps.rs`).
//!
//! The rig is `tests/common`. Paused tokio time, no network, no real model.
//! Written before the change (2026-12-08).
#![forbid(unsafe_code)]

mod common;

use am_domain::ProviderError;
use am_engine::run::run_plan;
use common::*;
use tokio_util::sync::CancellationToken;

async fn run(p: &Project, plan: &am_engine::run::RunPlan) -> am_engine::run::RunOutcome {
    run_plan(&p.store, owner(), "manual", plan, CancellationToken::new())
        .await
        .unwrap()
}

/// A stream error as the Ollama adapter reports it for an `error` line.
fn ollama_said(text: &str) -> Act {
    match ProviderError::ollama_said(text) {
        ProviderError::Protocol(m) => Act::Protocol(m),
        other => panic!("a protocol error, not {other:?}"),
    }
}

/// Shaped like Ollama's tool-call parser failure, with neutral content.
const PARSER: &str = "error parsing tool call: raw='{\"name\":\"tool-x\",\"arguments\":{\"text\":\"abc', err=unexpected end of JSON input";

/// The same words as a person reads them: a double quote is shown as a
/// single one, so the text cannot close the quote it is shown in.
fn shown(text: &str) -> String {
    text.replace('"', "'")
}

const LEAD: &str = "failed (its stream reported an error; Ollama said: \"";

/// The words after `Ollama said: "` up to the closing `")`.
fn said_part(words: &str) -> String {
    let start = words
        .find(LEAD)
        .unwrap_or_else(|| panic!("Ollama's words are shown: {words}"))
        + LEAD.len();
    let rest = &words[start..];
    let end = rest
        .find("\")")
        .unwrap_or_else(|| panic!("the quote is closed: {words}"));
    rest[..end].to_string()
}

/// The parser failure reaches the step's reason, the Failure item and the
/// run-log line, as Ollama's words; the audit log holds none of it.
#[tokio::test(start_paused = true)]
async fn an_ollama_stream_error_shows_its_words_to_a_person() {
    let p = project();
    let zero = Scripted::new("local-ollama", vec![ollama_said(PARSER)]);
    let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(zero.calls(), 1, "a stream error is not retried");
    let j = journal(&p.db, &outcome.run_id);
    let item = j.failure();
    let reason = outcome.reason.clone().unwrap();
    let line = j.calls[0]
        .left_words
        .as_ref()
        .map(|w| am_store::person_words(w).to_string())
        .unwrap();
    for words in [&item.body.words().to_string(), &reason, &line] {
        assert!(words.contains(LEAD), "{words}");
        assert_eq!(said_part(words), shown(PARSER), "{words}");
    }
    assert!(!j.audit.contains("error parsing tool call"), "{}", j.audit);
    assert!(!j.audit.contains("tool-x"), "{}", j.audit);
}

/// The engine shows the words only as one line, without ANSI escapes,
/// control or hidden characters, and cut to 200 characters, also when the
/// error's maker did not clean them. (They are redacted, cleaned and cut
/// where they enter, in the Ollama adapter: am-providers'
/// `ollama_words_are_redacted_cleaned_and_cut_where_they_enter`; the
/// engine may not name the redaction layer, xtask check-deps.)
#[tokio::test(start_paused = true)]
async fn ollama_words_are_shown_on_one_cut_line() {
    let head = "\u{1b}[31mbad\u{1b}[0m line\nsecond\r\nthird\u{202E}rev\u{200B}zw\u{7}bell ";
    let text = format!("{head}{} END-MARK-77", "t".repeat(1000));
    let p = project();
    let zero = Scripted::new("local-ollama", vec![ollama_said(&text)]);
    let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    let reason = outcome.reason.clone().unwrap();
    let line = j.calls[0]
        .left_words
        .as_ref()
        .map(|w| am_store::person_words(w).to_string())
        .unwrap();
    for words in [&j.failure().body.words().to_string(), &reason, &line] {
        let said = said_part(words);
        assert!(
            said.starts_with("bad line second thirdrevzwbell t"),
            "{said}"
        );
        assert!(!said.contains("[31m") && !said.contains("[0m"), "{said}");
        for c in said.chars() {
            assert!(!c.is_control(), "{:04X} in {said}", u32::from(c));
            assert!(!am_domain::text::is_hidden(c), "{:04X}", u32::from(c));
        }
        assert!(!said.contains("END-MARK-77"), "cut: {said}");
        assert_eq!(said.chars().count(), 201, "{said}");
        assert!(said.ends_with('…'), "{said}");
    }
    assert!(!j.audit.contains("bad line"), "{}", j.audit);
}

/// With a fallback, the run-log line of the switch shows Ollama's words and
/// the `model.fallback_used` entry keeps the fixed words.
#[tokio::test(start_paused = true)]
async fn the_switch_entry_keeps_its_fixed_words() {
    let p = project();
    let zero = Scripted::new("local-ollama", vec![ollama_said(PARSER)]);
    let one = Scripted::new("local-b", vec![ok("ok")]);
    let plan = plan(
        vec![step(
            &zero,
            vec![link(&one, "model-1", "Link One", local())],
        )],
        limits_with(Zero),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    let line = j.calls_on("local-ollama")[0]
        .left_words
        .as_ref()
        .map(|w| am_store::person_words(w).to_string())
        .unwrap();
    assert_eq!(said_part(&line), shown(PARSER), "{line}");
    assert!(line.ends_with("used fallback Link One."), "{line}");
    let all = switches(&p.db);
    assert_eq!(
        all[0].get("words").map(String::as_str),
        Some("the provider's stream reported an error")
    );
    assert!(!j.audit.contains("tool-x"), "{}", j.audit);
    // They are a person's words only: the fallback's request holds none.
    let seen = one.seen();
    assert_eq!(seen.len(), 1);
    let request = format!("{:?}", seen[0].request);
    for leaked in ["tool-x", "parsing tool call", "Ollama said"] {
        assert!(!request.contains(leaked), "{leaked} reached a model");
    }
}

/// LM Studio and a cloud Account keep DR-131's words for the same error,
/// and an Ollama stream error the adapter did not word as Ollama's (here,
/// one the engine's rig made up) keeps them too.
#[tokio::test(start_paused = true)]
async fn no_other_account_or_error_shows_server_words() {
    for (account, act) in [
        ("local-lmstudio", ollama_said(PARSER)),
        ("cloud-a", ollama_said(PARSER)),
        ("local-ollama", Act::Protocol("a stream error event".into())),
    ] {
        let p = project();
        let zero = Scripted::new(account, vec![act]);
        let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));

        let outcome = run(&p, &plan).await;

        assert_eq!(outcome.status, "failed", "{account}");
        let j = journal(&p.db, &outcome.run_id);
        let reason = outcome.reason.clone().unwrap();
        let line = j.calls[0]
            .left_words
            .as_ref()
            .map(|w| am_store::person_words(w).to_string())
            .unwrap();
        for words in [&j.failure().body.words().to_string(), &reason, &line] {
            assert!(
                words.contains("failed (its stream reported an error)"),
                "{account}: {words}"
            );
            for leaked in ["said", "tool-x", "parsing", "stream error event"] {
                assert!(!words.contains(leaked), "{account}: {words}");
            }
        }
    }
}

// ------------------------------------------------------------ story 4.28 (DR-299)

/// Story 4.28 matrix M9 (DR-299, owner 2026-12-11; AD-10): a `local-ollama`
/// stream error fails the step with no fallback. The provider's words are
/// stored marked untrusted at rest — the raw columns
/// `model_calls.left_words_untrusted` and the Failure item's
/// `inbox_items.body_untrusted` are 1 — and handed out typed:
/// `CallRow.left_words` is `Some(UntrustedData)` labelled
/// `model_call:<call id>`, the Failure item's body is
/// `ItemBody::Untrusted(UntrustedData)` labelled `inbox:<item id>`. What a
/// person reads (`person_words`, `ItemBody::words`) is the same words as
/// before: Ollama's, cut and quoted as `said_part` shows them.
#[tokio::test(start_paused = true)]
async fn ollama_words_are_stored_and_handed_out_as_untrusted_data() {
    let p = project();
    let zero = Scripted::new("local-ollama", vec![ollama_said(PARSER)]);
    let plan = plan(vec![step(&zero, vec![])], limits_with(Zero));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let j = journal(&p.db, &outcome.run_id);
    let call = &j.calls[0];
    let left = call.left_words.as_ref().expect("the left try's words");
    assert_eq!(left.label(), format!("model_call:{}", call.id));
    assert!(left.row_shown().is_none());
    let line = am_store::person_words(left);
    assert!(line.contains(LEAD), "{line}");
    assert_eq!(said_part(line), shown(PARSER), "{line}");

    let item = j.failure();
    let body = match &item.body {
        am_store::ItemBody::Untrusted(d) => d,
        other => panic!("a Failure item's words are untrusted data: {other:?}"),
    };
    assert_eq!(body.label(), format!("inbox:{}", item.id));
    assert_eq!(item.body.untrusted(), Some(body));
    assert_eq!(item.body.words(), am_store::person_words(body));
    assert_eq!(said_part(item.body.words()), shown(PARSER));

    let conn = rusqlite::Connection::open(&p.db).unwrap();
    let call_mark: i64 = conn
        .query_row(
            "SELECT left_words_untrusted FROM model_calls WHERE id = ?1",
            rusqlite::params![call.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(call_mark, 1, "the call's words are marked at rest");
    let item_mark: i64 = conn
        .query_row(
            "SELECT body_untrusted FROM inbox_items WHERE id = ?1",
            rusqlite::params![item.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(item_mark, 1, "the Failure item's words are marked at rest");
}
