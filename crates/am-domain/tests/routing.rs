//! Story 2.6 (R3; AD-19, AD-31; D3): `am_domain::routing`, the pure
//! resolution of a seat's model. Each test is pinned to rows of the plan's
//! I/O matrix (`story-seat-model-fallback-and-recommended-model-plan.md`):
//! a seat resolves to its Account › Model, its ordered fallback, the role's
//! Recommended model from the Accounts that exist, and worded warnings and
//! notes that never refuse; the model list groups by Account, local first.
//!
//! Written before `am_domain::routing` exists (and before `LocalModel`'s
//! `tools`, `thinks` and `vision` facts): every test is red at compile time.
//! The seats are generic (Alpha, Beta, …); the role and model names are the
//! role templates' own.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use am_domain::local::{LocalHealth, LocalModel, LocalModelKind};
use am_domain::routing::{
    AccountFact, Cost, ModelChoice, ModelFact, PriceFact, RouteFacts, SeatInput, SeatRoute, Source,
    display, model_list, resolve_seat,
};

#[path = "../../am-app/tests/support/pasted.rs"]
mod pasted;

use pasted::{CONTROL_NAMES, ODD, ODD_NAMES, assert_suggests_value};

const LMSTUDIO: &str = "local-lmstudio";
const OLLAMA: &str = "local-ollama";

fn choice(account: &str, model: &str) -> ModelChoice {
    ModelChoice::new(account, model)
}

/// A chat model a local server lists; `loaded` is its one loaded window.
fn local_model(
    id: &str,
    loaded: Option<u32>,
    tools: Option<bool>,
    thinks: Option<bool>,
) -> LocalModel {
    LocalModel {
        id: id.to_string(),
        kind: LocalModelKind::Chat,
        loaded_contexts: loaded.map(|c| vec![Some(c)]).unwrap_or_default(),
        max_context: None,
        instance_id: None,
        tools,
        thinks,
        vision: None,
    }
}

fn healthy(models: Vec<LocalModel>) -> LocalHealth {
    LocalHealth::Healthy {
        models,
        more: 0,
        dropped: 0,
    }
}

fn stopped() -> LocalHealth {
    LocalHealth::Unhealthy {
        why: "not answering: connection refused".into(),
    }
}

/// This Mac's Accounts beside the reserved two: Anthropic (named), OpenAI
/// is absent, and a keyless loopback Account `bench` with no name.
fn accounts() -> Vec<AccountFact> {
    vec![
        AccountFact {
            id: "anthropic".into(),
            provider: "anthropic".into(),
            name: Some("Anthropic".into()),
            local: false,
        },
        AccountFact {
            id: "bench".into(),
            provider: "openai-compatible".into(),
            name: None,
            local: true,
        },
    ]
}

/// The role templates' preferences (Researcher's and Writer's as shipped),
/// plus a role whose first preference is on an Account this Mac lacks.
fn roles() -> BTreeMap<String, Vec<ModelChoice>> {
    BTreeMap::from([
        (
            "Researcher".to_string(),
            vec![
                choice(LMSTUDIO, "gpt-oss-20b"),
                choice(OLLAMA, "qwen2.5:7b-instruct"),
            ],
        ),
        (
            "Writer".to_string(),
            vec![
                choice(LMSTUDIO, "gpt-oss-20b"),
                choice(OLLAMA, "qwen2.5:7b-instruct"),
            ],
        ),
        (
            "Auditor".to_string(),
            vec![
                choice("openai", "gpt-5-mini"),
                choice("anthropic", "claude-haiku-5-5"),
            ],
        ),
    ])
}

/// Facts with no discovery (as in `agentic run`, Q6) and no default.
fn facts() -> RouteFacts {
    RouteFacts {
        accounts: accounts(),
        roles: roles(),
        ..RouteFacts::default()
    }
}

fn seat(
    name: &str,
    role: &str,
    model: Option<ModelChoice>,
    fallback: Vec<ModelChoice>,
) -> SeatInput {
    SeatInput {
        id: name.to_ascii_lowercase(),
        name: name.to_string(),
        role: role.to_string(),
        human: false,
        model,
        fallback,
        uses: Vec::new(),
    }
}

fn has(route: &SeatRoute, words: &str) -> bool {
    route
        .warnings
        .iter()
        .chain(route.notes.iter())
        .any(|w| w == words)
}

fn none_mentions(route: &SeatRoute, fragment: &str) -> bool {
    !route
        .warnings
        .iter()
        .chain(route.notes.iter())
        .any(|w| w.contains(fragment))
}

// ------------------------------------------------------------ rows 1, 5

#[test]
fn a_seat_resolves_to_its_model_fallback_and_recommended_model() {
    let alpha = seat(
        "Alpha",
        "Researcher",
        Some(choice(LMSTUDIO, "gpt-oss-20b")),
        vec![
            choice(OLLAMA, "qwen2.5:7b-instruct"),
            choice("anthropic", "claude-haiku-5-5"),
        ],
    );

    // Row 1 without facts: the seat's own model, its fallback in order, the
    // first preference whose Account exists, and no warning.
    let f = facts();
    let route = resolve_seat(&alpha, &f);
    assert_eq!(route.model, Some(choice(LMSTUDIO, "gpt-oss-20b")));
    assert_eq!(route.source, Some(Source::Seat));
    assert_eq!(
        route.fallback,
        vec![
            choice(OLLAMA, "qwen2.5:7b-instruct"),
            choice("anthropic", "claude-haiku-5-5"),
        ]
    );
    let rec = route
        .recommended
        .clone()
        .expect("a Researcher has a Recommended model");
    assert_eq!(rec.role, "Researcher");
    assert_eq!(rec.choice, choice(LMSTUDIO, "gpt-oss-20b"));
    assert!(rec.on_this_mac, "{rec:?}");
    assert_eq!(
        rec.words(&f),
        "Recommended for Researcher: LM Studio › gpt-oss-20b"
    );
    assert!(route.warnings.is_empty(), "{:?}", route.warnings);

    // Display names: the reserved two by their server, others by `name`,
    // else by id.
    assert_eq!(
        display(&choice(OLLAMA, "qwen3.5:4b"), &f),
        "Ollama › qwen3.5:4b"
    );
    assert_eq!(
        display(&choice("anthropic", "claude-haiku-5-5"), &f),
        "Anthropic › claude-haiku-5-5"
    );
    assert_eq!(display(&choice("bench", "m"), &f), "bench › m");
    assert_eq!(
        display(&choice("openai", "gpt-5-mini"), &f),
        "openai › gpt-5-mini"
    );

    // Row 5 with facts: the first preference whose server lists the model.
    // LM Studio lists another model only (and says gpt-oss-20b is not
    // there, a warning for the seat's own model); Ollama lists the second.
    let mut f = facts();
    f.local.insert(
        LMSTUDIO.into(),
        healthy(vec![local_model(
            "google/gemma-4-e4b",
            Some(32768),
            Some(true),
            None,
        )]),
    );
    f.local.insert(
        OLLAMA.into(),
        healthy(vec![local_model(
            "qwen2.5:7b-instruct",
            None,
            Some(true),
            Some(false),
        )]),
    );
    let route = resolve_seat(&alpha, &f);
    let rec = route.recommended.clone().expect("Recommended");
    assert_eq!(rec.choice, choice(OLLAMA, "qwen2.5:7b-instruct"));
    assert!(rec.on_this_mac);
    assert_eq!(
        rec.words(&f),
        "Recommended for Researcher: Ollama › qwen2.5:7b-instruct"
    );
    assert!(
        has(
            &route,
            "LM Studio does not list gpt-oss-20b. Load it in LM Studio, or choose another model for Alpha."
        ),
        "{route:?}"
    );
    // Never a refusal: the seat keeps its own model.
    assert_eq!(route.model, Some(choice(LMSTUDIO, "gpt-oss-20b")));

    // Row 5, no preference listed: the first whose Account exists, marked
    // not on this Mac yet.
    let mut f = facts();
    f.local.insert(LMSTUDIO.into(), healthy(Vec::new()));
    f.local.insert(
        OLLAMA.into(),
        healthy(vec![local_model("qwen3.5:4b", None, None, None)]),
    );
    let rec = resolve_seat(&alpha, &f).recommended.expect("Recommended");
    assert_eq!(rec.choice, choice(LMSTUDIO, "gpt-oss-20b"));
    assert!(!rec.on_this_mac, "{rec:?}");
    assert_eq!(
        rec.words(&f),
        "Recommended for Researcher: LM Studio › gpt-oss-20b (not on this Mac yet)"
    );

    // A preference on an Account this Mac lacks is skipped.
    let delta = seat(
        "Delta",
        "Auditor",
        Some(choice("anthropic", "claude-haiku-5-5")),
        Vec::new(),
    );
    let rec = resolve_seat(&delta, &facts())
        .recommended
        .expect("Recommended");
    assert_eq!(rec.choice, choice("anthropic", "claude-haiku-5-5"));

    // A role with no template (a custom `role:`): none, and nothing said.
    let custom = seat(
        "Epsilon",
        "Archivist",
        Some(choice(OLLAMA, "qwen3.5:4b")),
        Vec::new(),
    );
    let route = resolve_seat(&custom, &facts());
    assert_eq!(route.recommended, None);
    assert!(route.warnings.is_empty(), "{:?}", route.warnings);
    assert!(none_mentions(&route, "Recommended"), "{route:?}");

    // The Human seat: no model and nothing said, whatever the facts.
    let mut owner = seat("Owner", "Human seat", None, Vec::new());
    owner.human = true;
    let mut f = facts();
    f.default_model = Some(choice(OLLAMA, "qwen3.5:4b"));
    f.local.insert(LMSTUDIO.into(), stopped());
    let route = resolve_seat(&owner, &f);
    assert_eq!(route.model, None);
    assert_eq!(route.source, None);
    assert!(route.fallback.is_empty());
    assert_eq!(route.recommended, None);
    assert!(route.warnings.is_empty(), "{:?}", route.warnings);
    assert!(route.notes.is_empty(), "{:?}", route.notes);
}

// ------------------------------------------------------------ rows 2, 3

#[test]
fn a_seat_with_no_model_gets_the_company_default() {
    let gamma = seat("Gamma", "Writer", None, Vec::new());

    // Row 2: the default, its source, and the note.
    let mut f = facts();
    f.default_model = Some(choice(OLLAMA, "qwen3.5:4b"));
    let route = resolve_seat(&gamma, &f);
    assert_eq!(route.model, Some(choice(OLLAMA, "qwen3.5:4b")));
    assert_eq!(route.source, Some(Source::CompanyDefault));
    assert!(
        route.notes.iter().any(|n| n
            == "Gamma has no model of its own, so it uses the company default model, Ollama › qwen3.5:4b."),
        "{:?}",
        route.notes
    );
    assert!(none_mentions(&route, "has no model and"), "{route:?}");

    // A seat with its own model never takes the default.
    let alpha = seat(
        "Alpha",
        "Writer",
        Some(choice(LMSTUDIO, "gpt-oss-20b")),
        Vec::new(),
    );
    let route = resolve_seat(&alpha, &f);
    assert_eq!(route.model, Some(choice(LMSTUDIO, "gpt-oss-20b")));
    assert_eq!(route.source, Some(Source::Seat));
    assert!(none_mentions(&route, "company default"), "{route:?}");

    // Row 3: no default; a warning, never a refusal.
    let route = resolve_seat(&gamma, &facts());
    assert_eq!(route.model, None);
    assert_eq!(route.source, None);
    assert!(
        route
            .warnings
            .iter()
            .any(|w| w
                == "Gamma has no model and the company has no default model; choose one for it."),
        "{:?}",
        route.warnings
    );
    // The role's Recommended model is still offered.
    assert_eq!(
        route.recommended.map(|r| r.choice),
        Some(choice(LMSTUDIO, "gpt-oss-20b"))
    );
}

// ------------------------------------------------------------ rows 4, 6, 8

#[test]
fn warnings_name_the_gap_and_never_refuse() {
    // Row 4: a fallback, and a model, on an Account this Mac lacks.
    let delta = seat(
        "Delta",
        "Researcher",
        Some(choice(LMSTUDIO, "gpt-oss-20b")),
        vec![choice("openai", "gpt-5-mini")],
    );
    let route = resolve_seat(&delta, &facts());
    assert!(
        has(
            &route,
            "Delta's fallback names the Account openai, which is not on this Mac. Add that Account on this Mac: the Account card in Models & Costs."
        ),
        "{route:?}"
    );
    assert_eq!(route.fallback, vec![choice("openai", "gpt-5-mini")]);
    let epsilon = seat(
        "Epsilon",
        "Researcher",
        Some(choice("openai", "gpt-5-mini")),
        Vec::new(),
    );
    let route = resolve_seat(&epsilon, &facts());
    assert!(
        has(
            &route,
            "Epsilon's model names the Account openai, which is not on this Mac. Add that Account on this Mac: the Account card in Models & Costs."
        ),
        "{route:?}"
    );
    assert_eq!(
        route.model,
        Some(choice("openai", "gpt-5-mini")),
        "never refused"
    );
    // A reserved Account is always on this Mac.
    let local = seat(
        "Theta",
        "Researcher",
        Some(choice(OLLAMA, "qwen3.5:4b")),
        Vec::new(),
    );
    assert!(none_mentions(
        &resolve_seat(&local, &facts()),
        "not on this Mac"
    ));

    // Row 6: tool grants on a model whose facts say no tools.
    let mut zeta = seat(
        "Zeta",
        "Researcher",
        Some(choice(OLLAMA, "tiny:1b")),
        Vec::new(),
    );
    zeta.uses = vec!["Web search".into(), "Browse & read pages".into()];
    let tools_words =
        "May struggle with tool calls — Zeta uses Web search and Browse & read pages.";
    // From discovery (Ollama `capabilities` without `tools`).
    let mut f = facts();
    f.local.insert(
        OLLAMA.into(),
        healthy(vec![local_model("tiny:1b", None, Some(false), None)]),
    );
    let route = resolve_seat(&zeta, &f);
    assert!(has(&route, tools_words), "{route:?}");
    assert_eq!(
        route.model,
        Some(choice(OLLAMA, "tiny:1b")),
        "the row stays selectable"
    );
    // From `models/capabilities.yaml`, with no discovery.
    let mut f = facts();
    f.models.insert(
        choice(OLLAMA, "tiny:1b"),
        ModelFact {
            tools: Some(false),
            ..ModelFact::default()
        },
    );
    assert!(has(&resolve_seat(&zeta, &f), tools_words));
    // Three capabilities read `A, B and C`.
    let mut three = zeta.clone();
    three.uses = vec![
        "Web search".into(),
        "Browse & read pages".into(),
        "Tables".into(),
    ];
    assert!(has(
        &resolve_seat(&three, &f),
        "May struggle with tool calls — Zeta uses Web search, Browse & read pages and Tables."
    ));
    // Unknown (no fact), or tools known: no warning; no tool grants: none.
    assert!(none_mentions(
        &resolve_seat(&zeta, &facts()),
        "May struggle"
    ));
    let mut f = facts();
    f.local.insert(
        OLLAMA.into(),
        healthy(vec![local_model("tiny:1b", None, Some(true), None)]),
    );
    assert!(none_mentions(&resolve_seat(&zeta, &f), "May struggle"));
    let mut f = facts();
    f.local.insert(
        OLLAMA.into(),
        healthy(vec![local_model("tiny:1b", None, Some(false), None)]),
    );
    let mut quiet = zeta.clone();
    quiet.uses.clear();
    assert!(none_mentions(&resolve_seat(&quiet, &f), "May struggle"));

    // Row 8: LM Studio stopped, with and without a fallback.
    let mut f = facts();
    f.local.insert(LMSTUDIO.into(), stopped());
    let eta = seat(
        "Eta",
        "Researcher",
        Some(choice(LMSTUDIO, "gpt-oss-20b")),
        vec![choice(OLLAMA, "qwen2.5:7b-instruct")],
    );
    let route = resolve_seat(&eta, &f);
    assert!(
        has(
            &route,
            "LM Studio is not running. Eta will use its fallback, Ollama › qwen2.5:7b-instruct."
        ),
        "{route:?}"
    );
    assert!(none_mentions(&route, "does not list"), "{route:?}");
    assert_eq!(
        route.model,
        Some(choice(LMSTUDIO, "gpt-oss-20b")),
        "never refused"
    );
    let alone = seat(
        "Eta",
        "Researcher",
        Some(choice(LMSTUDIO, "gpt-oss-20b")),
        Vec::new(),
    );
    assert!(has(
        &resolve_seat(&alone, &f),
        "LM Studio is not running. Start it, or choose another model for Eta."
    ));
    // Without facts (as in `agentic run`), nothing is said about health.
    assert!(none_mentions(
        &resolve_seat(&alone, &facts()),
        "not running"
    ));
}

/// Story 12.45 (DR-627): the command that pulls a model takes the name as
/// one plain argument, whatever a seat's file or the company's names.
#[test]
fn the_pull_command_takes_the_models_name_as_one_argument() {
    let mut f = facts();
    f.local.insert(OLLAMA.into(), healthy(Vec::new()));
    let told = |model: Option<ModelChoice>, f: &RouteFacts| {
        let route = resolve_seat(&seat("Eta", "Researcher", model, Vec::new()), f);
        let words = route.warnings.iter().find(|w| w.contains("does not list"));
        words.expect("the warning").clone()
    };
    for name in ODD_NAMES
        .into_iter()
        .chain([ODD.trim_start_matches('-')])
        .chain(CONTROL_NAMES)
    {
        let words = told(Some(choice(OLLAMA, name)), &f);
        assert_suggests_value(&words, &["ollama", "pull"], name);
        f.default_model = Some(choice(OLLAMA, name));
        assert_eq!(told(None, &f), words);
    }
    for name in ["qwen3.5:9b", "org/model-1.2"] {
        assert_eq!(
            told(Some(choice(OLLAMA, name)), &f),
            format!(
                "Ollama does not list {name}. Pull it with `ollama pull {name}`, or choose another model for Eta."
            )
        );
    }
}

// ------------------------------------------------------------ row 7

#[test]
fn a_thinking_model_is_noted() {
    let note = "qwen3.5:4b thinks before it answers; its thinking is kept apart from the answer and counts toward each step's output limit (max_tokens).";
    let alpha = seat(
        "Alpha",
        "Writer",
        Some(choice(OLLAMA, "qwen3.5:4b")),
        Vec::new(),
    );

    // Ollama's `thinking` capability.
    let mut f = facts();
    f.local.insert(
        OLLAMA.into(),
        healthy(vec![local_model(
            "qwen3.5:4b",
            Some(32768),
            Some(true),
            Some(true),
        )]),
    );
    let route = resolve_seat(&alpha, &f);
    assert!(route.notes.iter().any(|n| n == note), "{route:?}");
    assert!(
        !route.warnings.iter().any(|w| w == note),
        "a note, not a warning"
    );

    // `models/capabilities.yaml` says so (LM Studio's `reasoning` reads the
    // same way through discovery).
    let mut f = facts();
    f.models.insert(
        choice(OLLAMA, "qwen3.5:4b"),
        ModelFact {
            thinks: Some(true),
            ..ModelFact::default()
        },
    );
    assert!(resolve_seat(&alpha, &f).notes.iter().any(|n| n == note));

    // The default model is noted the same way.
    let gamma = seat("Gamma", "Writer", None, Vec::new());
    f.default_model = Some(choice(OLLAMA, "qwen3.5:4b"));
    assert!(resolve_seat(&gamma, &f).notes.iter().any(|n| n == note));

    // Not thinking, or not known: no note.
    let mut f = facts();
    f.local.insert(
        OLLAMA.into(),
        healthy(vec![local_model(
            "qwen3.5:4b",
            None,
            Some(true),
            Some(false),
        )]),
    );
    assert!(none_mentions(
        &resolve_seat(&alpha, &f),
        "thinks before it answers"
    ));
    assert!(none_mentions(
        &resolve_seat(&alpha, &facts()),
        "thinks before it answers"
    ));
}

/// Story 12.49 (security review): what a seat is told of a model whose name is
/// shaped as a key shows the marker, and gives no command with it: these words
/// reach the log file, the terminal and the picker.
#[test]
fn no_words_about_a_model_show_a_key_shaped_name() {
    for canary in [
        "sk-ant-api03-Q7zcanary-0123456789-w9Kx",
        "sk-Q7zcanary9",
        "Q7z4canary8Kd02w9KxTm31PbV5canar",
        "vendor/sk-Q7zcanary9",
        "my sk-Q7zcanary9",
    ] {
        for account in [LMSTUDIO, OLLAMA] {
            let mut f = facts();
            f.local.insert(account.into(), healthy(Vec::new()));
            f.models.insert(
                choice(account, canary),
                ModelFact {
                    thinks: Some(true),
                    ..ModelFact::default()
                },
            );
            f.default_model = Some(choice(account, canary));
            for own in [Some(choice(account, canary)), None] {
                let route = resolve_seat(&seat("Eta", "Researcher", own, Vec::new()), &f);
                let listed = route
                    .warnings
                    .iter()
                    .find(|w| w.contains("does not list [redacted]"));
                assert!(listed.is_some(), "{:?}", route.warnings);
                assert!(
                    route
                        .notes
                        .iter()
                        .any(|n| n.starts_with("[redacted] thinks before it answers")),
                    "{:?}",
                    route.notes
                );
                for words in route.warnings.iter().chain(&route.notes) {
                    assert!(!words.contains("Q7z"), "{words}");
                    assert!(!words.contains("ollama pull"), "{words}");
                }
            }
        }
    }
}

// ------------------------------------------------------------ row 9

#[test]
fn the_model_list_groups_by_account_with_local_first() {
    let mut f = facts();
    // An extra Account whose id sorts first, to show the reserved two lead.
    f.accounts.push(AccountFact {
        id: "aaa-cloud".into(),
        provider: "openai".into(),
        name: Some("Early".into()),
        local: false,
    });
    f.local.insert(
        LMSTUDIO.into(),
        healthy(vec![local_model(
            "gpt-oss-20b",
            Some(32768),
            Some(true),
            Some(true),
        )]),
    );
    f.local.insert(
        OLLAMA.into(),
        healthy(vec![
            local_model("qwen3.5:4b", Some(32768), Some(true), Some(true)),
            local_model("qwen2.5:7b-instruct", None, Some(true), Some(false)),
        ]),
    );
    f.prices = vec![
        PriceFact {
            provider: "anthropic".into(),
            model: "claude-haiku-5-5".into(),
            input_micro_usd_per_mtok: 100_000,
            output_micro_usd_per_mtok: 500_000,
        },
        PriceFact {
            provider: "anthropic".into(),
            model: "claude-sonnet-5-5".into(),
            input_micro_usd_per_mtok: 2_000_000,
            output_micro_usd_per_mtok: 10_000_000,
        },
    ];
    let seats = vec![
        seat(
            "Alpha",
            "Researcher",
            Some(choice(LMSTUDIO, "gpt-oss-20b")),
            vec![choice("anthropic", "claude-haiku-5-5")],
        ),
        seat(
            "Beta",
            "Writer",
            Some(choice("anthropic", "claude-opus-5-5")),
            Vec::new(),
        ),
        seat(
            "Gamma",
            "Writer",
            Some(choice("bench", "bench-model")),
            Vec::new(),
        ),
    ];

    let groups = model_list(&seats, &f);
    let ids: Vec<&str> = groups.iter().map(|g| g.account.as_str()).collect();
    assert_eq!(
        ids,
        vec![LMSTUDIO, OLLAMA, "bench", "aaa-cloud", "anthropic"],
        "every Account on this Mac before every cloud one (story 5.4)"
    );
    let labels: Vec<&str> = groups.iter().map(|g| g.label.as_str()).collect();
    assert_eq!(
        labels,
        vec!["LM Studio", "Ollama", "bench", "Early", "Anthropic"]
    );
    let local: Vec<bool> = groups.iter().map(|g| g.local).collect();
    assert_eq!(local, vec![true, true, true, false, false]);

    let group = |id: &str| groups.iter().find(|g| g.account == id).unwrap();
    let names = |id: &str| -> BTreeSet<String> {
        group(id).models.iter().map(|m| m.model.clone()).collect()
    };
    let row = |id: &str, model: &str| {
        group(id)
            .models
            .iter()
            .find(|m| m.model == model)
            .unwrap_or_else(|| panic!("{id} lists no {model}: {:?}", group(id)))
            .clone()
    };

    // The reserved two list what discovery found, free, with their facts.
    assert_eq!(
        names(OLLAMA),
        BTreeSet::from(["qwen3.5:4b".to_string(), "qwen2.5:7b-instruct".to_string()])
    );
    let qwen = row(OLLAMA, "qwen3.5:4b");
    assert_eq!(qwen.cost, Cost::Local);
    assert_eq!(qwen.cost.words(), "Free (local)");
    assert_eq!(qwen.fact.tools, Some(true));
    assert_eq!(qwen.fact.thinks, Some(true));
    assert_eq!(qwen.fact.context, Some(32768));
    // Recommended marks: Researcher's and Writer's first listed preference.
    let marked = row(LMSTUDIO, "gpt-oss-20b");
    assert_eq!(marked.cost, Cost::Local);
    assert_eq!(
        marked
            .recommended_for
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["Researcher".to_string(), "Writer".to_string()])
    );
    assert!(row(OLLAMA, "qwen3.5:4b").recommended_for.is_empty());

    // A cloud Account: the models seats name and its provider's priced ones.
    assert_eq!(
        names("anthropic"),
        BTreeSet::from([
            "claude-haiku-5-5".to_string(),
            "claude-sonnet-5-5".to_string(),
            "claude-opus-5-5".to_string(),
        ])
    );
    assert_eq!(
        row("anthropic", "claude-haiku-5-5").cost,
        Cost::Priced {
            input_micro_usd_per_mtok: 100_000,
            output_micro_usd_per_mtok: 500_000,
        }
    );
    assert_eq!(row("anthropic", "claude-opus-5-5").cost, Cost::Unpriced);
    // An Account no seat uses and with no priced model lists nothing.
    assert!(names("aaa-cloud").is_empty(), "{:?}", group("aaa-cloud"));
    // A keyless loopback Account is free (local).
    assert_eq!(row("bench", "bench-model").cost, Cost::Local);

    // The company default's model is listed on its Account too.
    f.default_model = Some(choice("anthropic", "claude-default-5"));
    let groups = model_list(&seats, &f);
    let anthropic = groups.iter().find(|g| g.account == "anthropic").unwrap();
    assert!(
        anthropic
            .models
            .iter()
            .any(|m| m.model == "claude-default-5"),
        "{anthropic:?}"
    );
}
