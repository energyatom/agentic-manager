//! Story 2.6, matrix row 1 (ticket verify): every seat of the shipped
//! sample company resolves through `am_app::routing::resolve` to its
//! Account › Model, its ordered fallback, its role's Recommended model and
//! its warnings, never an error; the Human seat resolves to no model and no
//! warning.
//!
//! The sample's ids and seat names are department vocabulary (AD-23), so
//! this file names none: the sample is the one folder under
//! `templates/samples/`, and every expected word is built from what the
//! loaded snapshot holds (each seat's name, role, model and fallback). The
//! role templates' preferences are read from `templates/roles/` with the
//! loader, as `agentic validate --template` reads them.
//!
//! Discovery facts are built by hand from story 2.4's recorded answers:
//! LM Studio `fixtures/http/lmstudio/models_loaded.json` and Ollama
//! `fixtures/http/ollama/tags.json` with `ps_loaded.json`. Neither lists the
//! sample's models, so each seat is told its model is not listed.
//!
//! Written before `am_app::routing` exists: red at compile time.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use am_config::{ConfigSnapshot, ModelRef};
use am_domain::local::{LocalHealth, LocalModel, LocalModelKind};
use am_domain::routing::{ModelChoice, RouteFacts, SeatRoute};

const HUMAN_ROLE: &str = "Human seat";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The one sample company under `templates/samples/`.
fn sample_root() -> PathBuf {
    let dirs: Vec<PathBuf> = std::fs::read_dir(repo().join("templates/samples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    assert_eq!(dirs.len(), 1, "one sample company: {dirs:?}");
    dirs[0].clone()
}

fn sample() -> ConfigSnapshot {
    let loaded = am_config::load(&sample_root()).expect("the sample folder exists");
    loaded
        .snapshot
        .unwrap_or_else(|| panic!("{:#?}", loaded.findings))
}

fn choice(m: &ModelRef) -> ModelChoice {
    ModelChoice::new(&m.account, &m.model)
}

/// Role → its first preference, read from `templates/roles/` by the loader.
fn first_preferences() -> BTreeMap<String, ModelRef> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(repo().join("templates/roles")).unwrap() {
        let dir = entry.unwrap().path();
        if !dir.is_dir() {
            continue;
        }
        let snap = am_config::load(&dir)
            .unwrap()
            .snapshot
            .expect("a clean role template");
        for seat in snap.seats().values() {
            if let Some(m) = &seat.model {
                out.insert(seat.role.clone(), m.clone());
            }
        }
    }
    out
}

fn chat(
    id: &str,
    loaded: Option<u32>,
    max: Option<u32>,
    tools: bool,
    thinks: Option<bool>,
    vision: bool,
) -> LocalModel {
    LocalModel {
        id: id.to_string(),
        kind: LocalModelKind::Chat,
        loaded_contexts: loaded.map(|c| vec![Some(c)]).unwrap_or_default(),
        max_context: max,
        instance_id: loaded.map(|_| id.to_string()).filter(|_| max.is_some()),
        tools: Some(tools),
        thinks,
        vision: Some(vision),
    }
}

/// What discovery reads from 2.4's recorded answers (by hand).
fn discovery() -> BTreeMap<String, LocalHealth> {
    let lm_studio = LocalHealth::Healthy {
        models: vec![
            chat(
                "google/gemma-4-e4b",
                Some(32768),
                Some(131072),
                true,
                None,
                true,
            ),
            chat(
                "qwen/qwen3.5-9b",
                None,
                Some(262144),
                true,
                Some(true),
                false,
            ),
            LocalModel {
                id: "text-embedding-bge-small-en-v1.5".into(),
                kind: LocalModelKind::Embedding,
                loaded_contexts: Vec::new(),
                max_context: Some(512),
                instance_id: None,
                tools: None,
                thinks: None,
                vision: None,
            },
        ],
        more: 0,
        dropped: 0,
    };
    let ollama = LocalHealth::Healthy {
        models: vec![
            chat("qwen3.5:4b", Some(32768), None, true, Some(true), true),
            chat("qwen3.8:27b", None, None, true, Some(true), true),
        ],
        more: 0,
        dropped: 0,
    };
    BTreeMap::from([
        ("local-lmstudio".to_string(), lm_studio),
        ("local-ollama".to_string(), ollama),
    ])
}

fn accounts_from(text: &str) -> am_config::user_accounts::LoadedAccounts {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("accounts.yaml");
    std::fs::write(&path, text).unwrap();
    let loaded = am_config::user_accounts::load(&path);
    assert!(loaded.findings.is_empty(), "{:#?}", loaded.findings);
    loaded
}

fn sample_accounts() -> am_config::user_accounts::LoadedAccounts {
    let loaded = am_config::user_accounts::load(&repo().join("fixtures/accounts/sample.yaml"));
    assert!(loaded.findings.is_empty(), "{:#?}", loaded.findings);
    loaded
}

fn display(m: &ModelRef, names: &BTreeMap<&str, &str>) -> String {
    let account = match m.account.as_str() {
        "local-lmstudio" => "LM Studio",
        "local-ollama" => "Ollama",
        other => names.get(other).copied().unwrap_or(other),
    };
    format!("{account} › {}", m.model)
}

fn all_words(route: &SeatRoute) -> Vec<String> {
    route
        .warnings
        .iter()
        .chain(route.notes.iter())
        .cloned()
        .collect()
}

#[test]
fn each_company_a_seat_resolves_with_its_warnings() {
    let snapshot = sample();
    let prefs = first_preferences();
    let names = BTreeMap::from([("anthropic", "Anthropic"), ("openai", "OpenAI")]);
    let ai: Vec<&am_config::Seat> = snapshot
        .seats()
        .values()
        .filter(|s| s.role != HUMAN_ROLE)
        .collect();
    let humans: Vec<&am_config::Seat> = snapshot
        .seats()
        .values()
        .filter(|s| s.role == HUMAN_ROLE)
        .collect();
    assert_eq!(ai.len(), 9, "nine AI seats");
    assert_eq!(humans.len(), 1, "one Human seat");

    // With discovery facts and this Mac's sample Accounts (anthropic and
    // openai): the seat's model and fallback as written, the role's first
    // preference marked not on this Mac yet (no server lists it), and a
    // not-listed warning for each seat's own model; no Account warning.
    let facts = discovery();
    let routes = am_app::routing::resolve(&snapshot, &sample_accounts(), Some(&facts));
    assert_eq!(routes.len(), snapshot.seats().len(), "every seat resolves");
    for seat in &ai {
        let route = routes
            .get(&seat.id)
            .unwrap_or_else(|| panic!("{} not resolved", seat.id));
        let model = seat
            .model
            .as_ref()
            .expect("every AI seat of the sample has a model");
        assert_eq!(route.model, Some(choice(model)), "{}", seat.id);
        assert_eq!(
            route.fallback,
            seat.fallback.iter().map(choice).collect::<Vec<_>>(),
            "{}: the fallback in order",
            seat.id
        );
        assert!(
            !route.fallback.is_empty(),
            "{}: the sample gives each a fallback",
            seat.id
        );
        let first = prefs
            .get(&seat.role)
            .unwrap_or_else(|| panic!("no template for {}", seat.role));
        let rec = route
            .recommended
            .clone()
            .unwrap_or_else(|| panic!("{}: no Recommended", seat.id));
        assert_eq!(rec.role, seat.role);
        assert_eq!(rec.choice, choice(first), "{}", seat.id);
        assert!(!rec.on_this_mac, "{}: no server lists {first:?}", seat.id);
        // The templates' preferences are on the reserved Accounts, whose
        // shown names need no facts.
        assert_eq!(
            rec.words(&RouteFacts::default()),
            format!(
                "Recommended for {}: {} (not on this Mac yet)",
                seat.role,
                display(first, &names)
            ),
            "{}",
            seat.id
        );
        let shown = all_words(route);
        let not_listed = match model.account.as_str() {
            "local-lmstudio" => format!(
                "LM Studio does not list {}. Load it in LM Studio, or choose another model for {}.",
                model.model, seat.name
            ),
            "local-ollama" => format!("Ollama does not list {}.", model.model),
            other => panic!("{}: the sample's models are local, not {other}", seat.id),
        };
        assert!(
            shown.iter().any(|w| w.starts_with(&not_listed)),
            "{}: `{not_listed}` in {shown:#?}",
            seat.id
        );
        assert!(
            !shown.iter().any(|w| w.contains("which is not on this Mac")),
            "{}: every Account is on this Mac: {shown:#?}",
            seat.id
        );
        assert!(
            !shown.iter().any(|w| w.contains("is not running")),
            "{shown:#?}"
        );
    }
    for seat in &humans {
        let route = routes.get(&seat.id).expect("the Human seat resolves");
        assert_eq!(route.model, None);
        assert_eq!(route.source, None);
        assert!(route.fallback.is_empty());
        assert_eq!(route.recommended, None);
        assert!(route.warnings.is_empty(), "{:?}", route.warnings);
        assert!(route.notes.is_empty(), "{:?}", route.notes);
    }

    // Row 4: with only OpenAI on this Mac, each seat whose fallback names
    // anthropic is told so, in AD-17's validate words; none is refused.
    // (Story 4.50, DR-426: no seat of the sample names openai any more.)
    let only_openai = accounts_from(
        "schema_version: 2\naccounts:\n  - id: openai\n    provider: openai\n    name: OpenAI\n    secret_ref: openai\n",
    );
    let routes = am_app::routing::resolve(&snapshot, &only_openai, None);
    let mut told = 0;
    for seat in &ai {
        let route = &routes[&seat.id];
        assert_eq!(
            route.model,
            seat.model.as_ref().map(choice),
            "{}: never refused",
            seat.id
        );
        let shown = all_words(route);
        let names_anthropic = seat.fallback.iter().any(|m| m.account == "anthropic");
        let words = format!(
            "{}'s fallback names the Account anthropic, which is not on this Mac. Add that Account on this Mac: the Account card in Models & Costs.",
            seat.name
        );
        assert_eq!(
            shown.contains(&words),
            names_anthropic,
            "{}: {shown:#?}",
            seat.id
        );
        told += usize::from(names_anthropic);
        // No discovery (as in `agentic run`): nothing about servers, and
        // the first preference counts as on this Mac.
        assert!(
            !shown.iter().any(|w| w.contains("does not list")),
            "{shown:#?}"
        );
        let first = &prefs[&seat.role];
        let rec = route.recommended.clone().expect("Recommended");
        assert_eq!(rec.choice, choice(first));
        assert!(rec.on_this_mac, "{}", seat.id);
        assert_eq!(
            rec.words(&RouteFacts::default()),
            format!("Recommended for {}: {}", seat.role, display(first, &names)),
            "{}",
            seat.id
        );
    }
    assert!(
        told > 0,
        "the sample has seats whose fallback names anthropic"
    );
}
