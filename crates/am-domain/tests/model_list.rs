//! Story 5.4 (AD-31; DR-278, DR-279): `am_domain::routing::model_list` as the
//! Account › Model picker shows it: every Account on this Mac before every
//! cloud one, and a model known only from the shipped (or the project's)
//! list as a row of each Account of its provider. The known models reach it
//! in `RouteFacts::models`, by Account and model. A local server lists what
//! it has: a known model is never invented as a row of one. Written first.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use am_domain::local::{LocalHealth, LocalModel, LocalModelKind};
use am_domain::routing::{
    AccountFact, AccountGroup, Cost, ModelChoice, ModelFact, RouteFacts, SeatInput, model_list,
};

const LMSTUDIO: &str = "local-lmstudio";
const OLLAMA: &str = "local-ollama";

fn account(id: &str, provider: &str, local: bool) -> AccountFact {
    AccountFact {
        id: id.into(),
        provider: provider.into(),
        name: None,
        local,
    }
}

fn known(context: Option<u32>) -> ModelFact {
    ModelFact {
        tools: Some(true),
        thinks: None,
        context,
    }
}

/// A seat that names `model`.
fn seat(model: ModelChoice) -> SeatInput {
    SeatInput {
        id: "alpha".into(),
        name: "Alpha".into(),
        role: "Analyst".into(),
        human: false,
        model: Some(model),
        fallback: Vec::new(),
        uses: Vec::new(),
    }
}

fn ids(groups: &[AccountGroup]) -> Vec<&str> {
    groups.iter().map(|g| g.account.as_str()).collect()
}

fn models(groups: &[AccountGroup], id: &str) -> Vec<String> {
    let group = groups.iter().find(|g| g.account == id).unwrap();
    group.models.iter().map(|m| m.model.clone()).collect()
}

/// Row "Local first": a keyless loopback Account `zed` comes before the
/// cloud Account `abc`; each half is in id order.
#[test]
fn accounts_on_this_mac_come_before_cloud_ones() {
    let facts = RouteFacts {
        accounts: vec![
            account("abc", "anthropic", false),
            account("zed", "openai-compatible", true),
            account("abd", "openai", false),
            account("yak", "openai-compatible", true),
        ],
        ..RouteFacts::default()
    };
    let groups = model_list(&[], &facts);
    assert_eq!(ids(&groups), [LMSTUDIO, OLLAMA, "yak", "zed", "abc", "abd"]);
    let local: Vec<bool> = groups.iter().map(|g| g.local).collect();
    assert_eq!(local, [true, true, true, true, false, false]);
}

/// Row "Known facts": a model no seat names and no price holds is a row of
/// each Account it is known for, with its facts, once.
#[test]
fn a_known_model_is_a_row_of_each_account_of_its_provider() {
    let facts = RouteFacts {
        accounts: vec![
            account("abc", "anthropic", false),
            account("abd", "anthropic", false),
            account("other", "openai", false),
        ],
        models: BTreeMap::from([
            (ModelChoice::new("abc", "example-large"), known(None)),
            (ModelChoice::new("abd", "example-large"), known(None)),
        ]),
        ..RouteFacts::default()
    };
    // A seat that names it too gives no second row.
    let groups = model_list(&[seat(ModelChoice::new("abc", "example-large"))], &facts);
    assert_eq!(models(&groups, "abc"), ["example-large"]);
    assert_eq!(models(&groups, "abd"), ["example-large"]);
    assert!(models(&groups, "other").is_empty());
    let abd = groups.iter().find(|g| g.account == "abd").unwrap();
    assert_eq!(abd.models[0].fact.tools, Some(true));
    assert_eq!(abd.models[0].fact.context, None, "never a guessed window");
    assert_eq!(abd.models[0].cost, Cost::Unpriced);
}

/// Row "Local first", its error: a server that does not answer keeps its
/// group with no rows, although a model of its provider is known; one that
/// answers lists its own models and no others.
#[test]
fn a_local_server_lists_only_what_it_has() {
    let mut facts = RouteFacts {
        models: BTreeMap::from([(
            ModelChoice::new(LMSTUDIO, "known-only"),
            known(Some(131_072)),
        )]),
        ..RouteFacts::default()
    };
    facts.local.insert(
        LMSTUDIO.into(),
        LocalHealth::Unhealthy {
            why: "not answering: connection refused".into(),
        },
    );
    let groups = model_list(&[], &facts);
    assert_eq!(ids(&groups), [LMSTUDIO, OLLAMA]);
    assert!(models(&groups, LMSTUDIO).is_empty());

    facts.local.insert(
        LMSTUDIO.into(),
        LocalHealth::Healthy {
            models: vec![LocalModel {
                id: "here".into(),
                kind: LocalModelKind::Chat,
                loaded_contexts: vec![Some(32_768)],
                max_context: Some(131_072),
                instance_id: None,
                tools: Some(true),
                thinks: None,
                vision: None,
            }],
            more: 0,
            dropped: 0,
        },
    );
    let groups = model_list(&[], &facts);
    assert_eq!(models(&groups, LMSTUDIO), ["here"]);
    assert_eq!(groups[0].models[0].fact.context, Some(32_768), "as loaded");
}
