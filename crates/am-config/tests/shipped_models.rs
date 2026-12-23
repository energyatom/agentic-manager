//! Story 4.50 (R13; register DR-423): the models the shipped files name are
//! ones their provider still serves. OpenAI's deprecations page
//! (<https://developers.openai.com/api/docs/deprecations>, read 2026-12-23)
//! lists every id of `SHUT_DOWN` with a shutdown date in the past. No
//! network here: the list is a record of that page. Written first.
#![forbid(unsafe_code)]

mod common;

use std::path::{Path, PathBuf};

use am_config::{LoadOptions, parse_prices, shipped_capabilities};

/// Shut down on 2026-10-23 (`o1`, `o4-mini`) and 2026-12-11 (the others).
const SHUT_DOWN: [&str; 6] = ["o1", "o3", "o4-mini", "gpt-5", "gpt-5-mini", "gpt-5-nano"];

fn templates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates")
}

/// Every file under `dir`, at any depth.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// (where, model) of every `openai` model a shipped price file or a shipped
/// project's seat (its model and its fallbacks) names.
fn openai_models_in_use() -> Vec<(String, String)> {
    let mut used = Vec::new();
    for path in files(&templates()) {
        if path.file_name().is_some_and(|n| n == "prices.yaml") {
            let (prices, _) = parse_prices(&std::fs::read_to_string(&path).unwrap());
            for m in prices.models.iter().filter(|m| m.provider == "openai") {
                used.push((path.display().to_string(), m.model.clone()));
            }
        }
    }
    let accounts = common::user_accounts("sample");
    for company in files(&templates())
        .iter()
        .filter(|p| p.file_name().is_some_and(|n| n == "company.yaml"))
    {
        let root = company.parent().unwrap();
        let loaded = am_config::load_in(root, LoadOptions::template(root)).unwrap();
        let snap = loaded
            .snapshot
            .unwrap_or_else(|| panic!("{}: {:#?}", root.display(), loaded.findings));
        for seat in snap.seats().values() {
            for m in seat.model.iter().chain(seat.fallback.iter()) {
                if accounts
                    .get(&m.account)
                    .is_some_and(|a| a.provider == "openai")
                {
                    let at = format!("{} seat {}", root.display(), seat.id);
                    used.push((at, m.model.clone()));
                }
            }
        }
    }
    used
}

/// No shipped file spells either name the owner replaced, in any field or
/// comment.
#[test]
fn no_shipped_file_names_a_replaced_model() {
    let mut naming = Vec::new();
    for path in files(&templates()) {
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        for old in ["gpt-5-mini", "gpt-5-nano"] {
            if text.contains(old) {
                naming.push(format!("{} names {old}", path.display()));
            }
        }
    }
    assert!(naming.is_empty(), "{naming:#?}");
}

/// No capabilities entry, price or seat names a model OpenAI has shut down.
#[test]
fn no_shipped_openai_model_is_shut_down() {
    let mut named = openai_models_in_use();
    for m in shipped_capabilities().models {
        if m.provider == "openai" {
            named.push(("capabilities.yaml".into(), m.model));
        }
    }
    named.retain(|(_, model)| SHUT_DOWN.contains(&model.as_str()));
    assert!(named.is_empty(), "{named:#?}");
}

/// Owner, 2026-12-23 (DR-427, DR-183): both shipped price files hold these
/// values. `gpt-6.1-terra`'s input is OpenAI's cache-write price, 1.25 USD
/// per million, not its 1.00 base, so spend is never under-stated;
/// `claude-haiku-5-5` stays at its base price.
#[test]
fn the_shipped_prices_are_the_owners_values() {
    let shipped: Vec<PathBuf> = files(&templates())
        .into_iter()
        .filter(|p| p.file_name().is_some_and(|n| n == "prices.yaml"))
        .collect();
    assert_eq!(
        shipped.len(),
        2,
        "the defaults and the sample's: {shipped:?}"
    );
    for path in shipped {
        let file = path.display();
        let (prices, _) = parse_prices(&std::fs::read_to_string(&path).unwrap());
        for (provider, model, input, output) in [
            ("openai", "gpt-6.1-terra", 1_250_000, 5_000_000),
            ("anthropic", "claude-haiku-5-5", 100_000, 500_000),
        ] {
            let found: Vec<(i64, i64)> = prices
                .models
                .iter()
                .filter(|m| m.provider == provider && m.model == model)
                .map(|m| (m.input_micros_per_mtok, m.output_micros_per_mtok))
                .collect();
            assert_eq!(found, vec![(input, output)], "{file}: {model}");
        }
    }
}

/// Owner, 2026-12-23 (DR-426): until an `openai` Account's tool requests go
/// through the Responses API, no shipped seat with tools names an OpenAI
/// model, as its own or as a fallback.
#[test]
fn no_shipped_seat_with_tools_names_an_openai_model() {
    let on_seats: Vec<(String, String)> = openai_models_in_use()
        .into_iter()
        .filter(|(at, _)| at.contains(" seat "))
        .collect();
    assert!(on_seats.is_empty(), "{on_seats:#?}");
}

/// Every OpenAI model in use has a price in the shipped defaults and a
/// capabilities entry.
#[test]
fn every_openai_model_in_use_has_a_price_and_an_entry() {
    let used = openai_models_in_use();
    assert!(!used.is_empty(), "a shipped price file prices OpenAI");
    let text = std::fs::read_to_string(templates().join("prices.yaml")).unwrap();
    let (defaults, _) = parse_prices(&text);
    let entries = shipped_capabilities();
    for (at, model) in used {
        assert!(
            defaults
                .models
                .iter()
                .any(|p| p.provider == "openai" && p.model == model),
            "{at}: {model} has no price in templates/prices.yaml"
        );
        assert!(
            entries
                .models
                .iter()
                .any(|m| m.provider == "openai" && m.model == model),
            "{at}: {model} has no entry in templates/capabilities.yaml"
        );
    }
}
