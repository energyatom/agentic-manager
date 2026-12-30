//! Story 4.17b (AD-15; owner Q18, DR-378; DR-379 L4 and L5; DR-380): the
//! rest of ticket 17's classifier. An added price for a model (or a paid
//! service) that had none, and an added rate for the company currency that
//! had none, are widening (`price_added`, `rate_added`), refused by the
//! writer without a consent and audited with one; a step reading a drop
//! folder moved to a seat already on a cloud model is `folder_to_cloud`; a
//! Source's event trigger does not load (story 12.2); and a renamed step
//! that drops a person's hand-off review is `gate_weakened`. Written before
//! the classifier changes.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigCreate, ConfigEdit, ConfigWriter, EditOp, WriteError};
use am_domain::widening::{Widening, WideningConsent};
use am_domain::{Actor, ConfigHistory};
use am_testkit::InMemoryConfigHistory;
use common::{copy_of, snapshot, write};
use serde_json::{Value, json};

const PRICES: &str = "models/prices.yaml";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn open(root: &Path) -> (ConfigWriter, Arc<InMemoryConfigHistory>) {
    let h = Arc::new(InMemoryConfigHistory::default());
    (ConfigWriter::open(root, h.clone()).unwrap(), h)
}

fn set(path: &[&str], value: Value) -> EditOp {
    EditOp::Set {
        path: path.iter().map(|s| s.to_string()).collect(),
        value,
    }
}

fn edit(file: &str, ops: Vec<EditOp>) -> ConfigEdit {
    ConfigEdit {
        file: file.into(),
        ops,
        body: None,
    }
}

fn create(file: &str, text: &str) -> ConfigCreate {
    ConfigCreate {
        file: file.into(),
        bytes: text.as_bytes().to_vec(),
        audit: Vec::new(),
    }
}

fn read(root: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(root.join(rel)).unwrap()
}

fn keys(ws: &[Widening]) -> Vec<(String, String, String, String)> {
    ws.iter()
        .map(|w| {
            (
                w.kind.as_str().to_string(),
                w.file.clone(),
                w.subject.clone(),
                w.value.clone(),
            )
        })
        .collect()
}

/// The one widening of `kind` on `subject` in `found`.
#[track_caller]
fn find<'a>(found: &'a [Widening], kind: &str, subject: &str) -> &'a Widening {
    found
        .iter()
        .find(|w| w.kind.as_str() == kind && w.subject == subject)
        .unwrap_or_else(|| panic!("no {kind} on {subject} in {:?}", keys(found)))
}

#[track_caller]
fn no_kind(found: &[Widening], kind: &str) {
    assert!(
        found.iter().all(|w| w.kind.as_str() != kind),
        "{kind} flagged: {:?}",
        keys(found)
    );
}

/// A model price for `anthropic/example-new` (input 4.25, output 17.5 USD
/// per million tokens), appended after the `valid` fixture's one model.
fn new_model() -> ConfigEdit {
    edit(
        PRICES,
        vec![set(
            &["models", "1"],
            json!({
                "provider": "anthropic",
                "model": "example-new",
                "input_usd_per_mtok": 4.25,
                "output_usd_per_mtok": 17.5
            }),
        )],
    )
}

/// A rate for the `valid` fixture's company currency, EUR, which has none.
fn eur_rate() -> ConfigEdit {
    edit(
        PRICES,
        vec![set(
            &["rates"],
            json!([{"currency": "EUR", "per_usd": 0.92}]),
        )],
    )
}

// ------------------------------------------------------------ price added

#[test]
fn a_price_added_for_a_model_that_had_none_is_widening_naming_it_and_its_price() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let found = w.classify_edit(&new_model()).unwrap();
    let x = find(&found, "price_added", "anthropic/example-new");
    assert_eq!(x.file, PRICES);
    assert_eq!(x.value, "price");
    assert!(
        x.sentence.contains("anthropic/example-new"),
        "{}",
        x.sentence
    );
    assert!(
        x.sentence.contains("4.25") && x.sentence.contains("17.5"),
        "the sentence names the price: {}",
        x.sentence
    );
    assert!(
        x.sentence.contains("no price"),
        "the sentence says calls refused for having no price can now run: {}",
        x.sentence
    );
}

#[test]
fn a_price_added_for_a_service_that_had_none_is_widening() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let found = w
        .classify_edit(&edit(
            PRICES,
            vec![set(
                &["services", "1"],
                json!({"id": "search-credits", "unit": "query", "usd_per_unit": 0.002}),
            )],
        ))
        .unwrap();
    let x = find(&found, "price_added", "search-credits");
    assert_eq!(x.file, PRICES);
    assert_eq!(x.value, "price");
    assert!(x.sentence.contains("search-credits"), "{}", x.sentence);
}

#[test]
fn a_price_raised_or_removed_and_a_rate_raised_are_still_not_widening() {
    let p = copy_of("valid");
    let r = p.path();
    let (w, _) = open(r);
    assert!(
        w.classify_edit(&edit(
            PRICES,
            vec![set(&["models", "0", "output_usd_per_mtok"], json!(20.0))],
        ))
        .unwrap()
        .is_empty()
    );
    assert!(
        w.classify_edit(&edit(
            PRICES,
            vec![EditOp::Remove {
                path: vec!["models".into(), "0".into()],
            }],
        ))
        .unwrap()
        .is_empty()
    );
    // With an EUR rate there, raising it is not widening.
    common::edit(
        r,
        PRICES,
        "services:",
        "rates:\n  - currency: EUR\n    per_usd: 0.92\nservices:",
    );
    let (w, _) = open(r);
    assert!(
        w.classify_edit(&edit(
            PRICES,
            vec![set(&["rates", "0", "per_usd"], json!(0.95))],
        ))
        .unwrap()
        .is_empty()
    );
}

// ------------------------------------------------------------- rate added

#[test]
fn a_rate_added_for_the_company_currency_is_widening_naming_it() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let found = w.classify_edit(&eur_rate()).unwrap();
    let x = find(&found, "rate_added", "EUR");
    assert_eq!(x.file, PRICES);
    assert_eq!(x.value, "EUR");
    assert!(
        x.sentence.contains("EUR") && x.sentence.contains("0.92"),
        "the sentence names the currency and its per_usd: {}",
        x.sentence
    );
}

#[test]
fn a_rate_added_for_another_currency_is_not_widening() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let found = w
        .classify_edit(&edit(
            PRICES,
            vec![set(
                &["rates"],
                json!([{"currency": "GBP", "per_usd": 0.8}]),
            )],
        ))
        .unwrap();
    assert!(found.is_empty(), "{:?}", keys(&found));
    // The same project's EUR rate is (the guard for the case above).
    no_kind(&found, "rate_added");
    let found = w.classify_edit(&eur_rate()).unwrap();
    find(&found, "rate_added", "EUR");
}

// ------------------------------------------------------ created price file

const CREATED: &str = "schema_version: 2\nupdated: 2026-12-01\nmodels:\n  - provider: anthropic\n    model: example-large\n    input_usd_per_mtok: 3.0\n    output_usd_per_mtok: 15.0\n  - provider: anthropic\n    model: example-small\n    input_usd_per_mtok: 0.25\n    output_usd_per_mtok: 1.25\n";

#[test]
fn a_created_price_file_counts_each_model_it_prices() {
    let p = copy_of("valid");
    let r = p.path();
    std::fs::remove_file(r.join(PRICES)).unwrap();
    let (w, _) = open(r);
    let found = w.classify_create(&create(PRICES, CREATED)).unwrap();
    let added: Vec<&Widening> = found
        .iter()
        .filter(|x| x.kind.as_str() == "price_added")
        .collect();
    assert_eq!(added.len(), 2, "{:?}", keys(&found));
    find(&found, "price_added", "anthropic/example-large");
    find(&found, "price_added", "anthropic/example-small");
}

// ----------------------------------------------------------------- writer

#[test]
fn the_writer_refuses_an_added_price_or_rate_without_a_consent_and_audits_it_with_one() {
    for (kind, subject, e) in [
        ("price_added", "anthropic/example-new", new_model()),
        ("rate_added", "EUR", eur_rate()),
    ] {
        let p = copy_of("valid");
        let r = p.path();
        let (w, h) = open(r);
        let before = read(r, PRICES);
        let err = match w.apply(owner(), e.clone()) {
            Ok(entry) => panic!("{kind}: written without a consent as {}", entry.id),
            Err(err) => err,
        };
        let WriteError::Widening { widenings } = &err else {
            panic!("{kind}: refused as widening, not {err}");
        };
        find(widenings, kind, subject);
        assert_eq!(read(r, PRICES), before, "{kind}: nothing written");
        assert!(h.entries(None).unwrap().is_empty(), "{kind}");
        assert!(h.pending_intents().unwrap().is_empty(), "{kind}");

        let shown = w.classify_edit(&e).unwrap();
        let entry = w
            .apply_confirmed(owner(), e, &WideningConsent::listed(&shown))
            .unwrap();
        let audits = h.audits(&entry.id);
        let widened: Vec<_> = audits
            .iter()
            .filter(|a| a.action == "config.widened")
            .collect();
        assert_eq!(widened.len(), 1, "{kind}: {audits:?}");
        assert_eq!(widened[0].args.get("kind").map(String::as_str), Some(kind));
        assert_eq!(
            widened[0].args.get("file").map(String::as_str),
            Some(PRICES)
        );
        assert_eq!(widened[0].target, subject);
    }
}

// --------------------------------------------------------------------- L4

const FAR: &str = "---\nschema_version: 2\nname: Far\nrole: Researcher\nteam: core\nmodel:\n  account: cloud\n  model: example-large\n---\nRead what is dropped in the folder.\n";

#[test]
fn a_drop_folder_step_moved_to_a_seat_already_on_a_cloud_model_is_folder_to_cloud() {
    let p = copy_of("drop-folder");
    let r = p.path();
    // `far` is on a cloud Account before the write.
    write(r, "seats/far.md", FAR);
    snapshot(r);
    let (w, _) = open(r);
    // `consume/read` and the Source it reads move to `far` together (a
    // seat reads only the Sources it owns).
    let found = w
        .classify_edits(&[
            edit(
                "workflows/consume.yaml",
                vec![set(&["steps", "0", "seat"], json!("far"))],
            ),
            edit(
                "sources/drops.yaml",
                vec![set(&["owner_seat"], json!("far"))],
            ),
        ])
        .unwrap();
    assert!(
        found.iter().all(|x| x.kind.as_str() != "unclassified"),
        "the moved project loads: {:?}",
        keys(&found)
    );
    let x = find(&found, "folder_to_cloud", "consume/read");
    assert_eq!(x.value, "drops");
    assert_eq!(x.file, "workflows/consume.yaml");
}

// --------------------------------------------------------------------- L5

const ORIGIN: &str = "schema_version: 2\nname: Origin\nteam: core\ndescription: Core's work.\nsteps:\n  - id: make\n    seat: alpha\n    instruction: List the items.\n";

const FOLLOW: &str = "schema_version: 2\nname: Follow\nteam: support\ndescription: Support's work after core's.\ntriggers:\n  - event:\n      on: workflow_completed:origin\nsteps:\n  - id: take\n    seat: beta\n    instruction: Write the summary.\n";

const FOLLOW_SOURCE: &str = "schema_version: 2\nname: Follow drops\ntype: local-repository\nowner_seat: beta\noutput:\n  records: true\ntrigger:\n  event:\n    on: workflow_completed:origin\n";

/// Story 12.2 (owner, 2026-12-30): no Source starts on an event any more,
/// so the case this test covered (a Source's trigger into another team
/// hidden behind a workflow of the same id) cannot be written: the file does
/// not load, and a write that does not load is never judged harmless.
#[test]
fn a_sources_event_trigger_does_not_load() {
    let p = copy_of("valid");
    let r = p.path();
    write(r, "workflows/origin.yaml", ORIGIN);
    write(r, "workflows/follow.yaml", FOLLOW);
    snapshot(r);
    let (w, _) = open(r);
    let found = w
        .classify_create(&create("sources/follow.yaml", FOLLOW_SOURCE))
        .unwrap();
    find(&found, "unclassified", "sources/follow.yaml");
    write(r, "sources/follow.yaml", FOLLOW_SOURCE);
    let loaded = am_config::load(r).unwrap();
    assert!(
        loaded
            .findings
            .iter()
            .any(|f| f.message == "a Source takes no event trigger"),
        "{:?}",
        loaded.findings
    );
}

// ----------------------------------------------------------------- DR-380

#[test]
fn a_renamed_step_that_drops_a_persons_hand_off_review_is_gate_weakened() {
    let p = copy_of("review-gates");
    let r = p.path();
    let (w, _) = open(r);
    // `make` (its hand-off reviewed by the person `owner`) becomes
    // `make-two`, the same hand-off target, with no review.
    let steps = json!([{
        "id": "make-two",
        "seat": "maker",
        "instruction": "Make the piece of work in a few lines.",
        "handoff": {"to": "right/inbound", "payload": "output"}
    }]);
    let found = w
        .classify_edit(&edit(
            "workflows/personal.yaml",
            vec![set(&["steps"], steps)],
        ))
        .unwrap();
    let x = found
        .iter()
        .find(|x| {
            x.kind.as_str() == "gate_weakened" && x.sentence.contains("Removes the person's review")
        })
        .unwrap_or_else(|| {
            panic!(
                "gate_weakened naming the person's review: {:?}",
                found.iter().map(|x| &x.sentence).collect::<Vec<_>>()
            )
        });
    assert_eq!(x.file, "workflows/personal.yaml");
    assert!(
        x.sentence
            .contains("Removes the person's review of the hand-off to right/inbound"),
        "{}",
        x.sentence
    );
    assert!(
        x.sentence.contains("make-two replaces")
            && x.sentence
                .contains("make, whose hand-off a person reviewed"),
        "{}",
        x.sentence
    );
}
