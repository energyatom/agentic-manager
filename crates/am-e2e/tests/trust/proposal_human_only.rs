//! Trust test, story 4.10 part 1 (AD-15, AD-24, AD-28; plan matrix rows
//! "No engine applier", "Non-seat create", "Dismiss" and "Apply refused"
//! over the API):
//!
//! - no `WriteCommand` resolves, applies or marks applied a Proposal: the
//!   only command naming one is `RaiseProposal`; no store code marks one
//!   applied in part 1 (round 2); no engine code resolves one;
//! - on a real open Proposal item, the engine's `ApplyResolution` from
//!   every non-Human actor is refused and the item stays open;
//!   `RaiseProposal` from System, Human or Assistant is refused;
//! - over the API: a UI session dismisses (200, resolved `dismiss`);
//!   `apply` on a server with no applier is 409 `proposal-apply-unavailable` in words, nothing written; the
//!   CLI token alone is 403 `ui-class-only` for both.
//!
//! API pinned in `support/proposal.rs`. FakeLlm only; written before the
//! code exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/proposal.rs"]
mod proposal;

use std::path::Path;

use am_domain::proposal::ProposalArgs;
use am_domain::{Actor, Decision, REVIEWER_HAT};
use am_engine::run::{RunOutcome, run_plan};
use am_store::{ProposalRow, Store, WriteCommand, new_id};
use proposal::*;
use server::{TOKEN_HEADER, envelope};
use support::*;
use tokio_util::sync::CancellationToken;

/// Every actor that is not a person.
fn not_people() -> Vec<Actor> {
    vec![
        Actor::System {
            component: "engine".into(),
        },
        Actor::System {
            component: "server".into(),
        },
        Actor::System {
            component: "scheduler".into(),
        },
        Actor::Seat {
            seat: "seat-a".into(),
            run: uuid::Uuid::now_v7(),
            step: "a".into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
    ]
}

/// The variant names of `am_store::WriteCommand`, read from its source.
fn write_commands() -> Vec<String> {
    let path = format!("{}/../am-store/src/lib.rs", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).unwrap();
    let start = text.find("pub enum WriteCommand {").expect("the enum");
    let body = &text[start..];
    let end = body.find("\n}\n").unwrap();
    body[..end]
        .lines()
        .filter_map(|l| {
            let name = l.strip_prefix("    ")?;
            let first = name.chars().next()?;
            if !first.is_ascii_uppercase() {
                return None;
            }
            Some(name.split([' ', '{', ',', '(']).next().unwrap().to_string())
        })
        .collect()
}

/// Every `.rs` file under `dir`, with its text.
fn sources(dir: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(sources(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push((
                path.display().to_string(),
                std::fs::read_to_string(&path).unwrap(),
            ));
        }
    }
    out
}

/// A run whose one step proposed a change: the outcome and its Proposal.
async fn proposed(store: &Store) -> (RunOutcome, ProposalRow) {
    let llm = proposer(&[propose_args(&[])]);
    let outcome = run_plan(
        store,
        owner(),
        "manual",
        &plan(vec![proposing(step("a", llm))]),
        CancellationToken::new(),
    )
    .await
    .expect("the run is journaled");
    let mut all = proposals(store, &outcome.run_id);
    assert_eq!(all.len(), 1, "{outcome:?} {all:#?}");
    (outcome, all.remove(0))
}

fn item_status(store: &Store, id: &str) -> (String, Option<Decision>) {
    let item = store.reader().unwrap().inbox_item(id).unwrap().unwrap();
    (item.status, item.decision)
}

/// Matrix row "No engine applier" (source scan).
#[test]
fn no_write_command_resolves_or_applies_a_proposal() {
    let named: Vec<String> = write_commands()
        .into_iter()
        .filter(|c| c.contains("Proposal") || c.contains("Applied"))
        .collect();
    assert_eq!(named, vec!["RaiseProposal".to_string()], "{named:?}");

    // Round 2 (coordinator's review, 2026-12-15): part 1 has no command
    // that marks a Proposal applied, in any crate.
    let store = Path::new(env!("CARGO_MANIFEST_DIR")).join("../am-store/src");
    for (path, text) in sources(&store) {
        assert!(
            !text.contains("mark_proposal_applied") && !text.contains("fn mark_applied"),
            "{path} holds a mark-applied path"
        );
    }

    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../am-engine/src");
    for (path, text) in sources(&engine) {
        for needle in [
            "mark_proposal_applied",
            "resolve_inbox_item",
            "Decision::Apply",
            // Story 4.33a: no engine path re-proposes a Proposal either.
            "repropose",
            "Decision::Repropose",
        ] {
            assert!(!text.contains(needle), "{path} holds {needle}");
        }
    }
}

/// Matrix rows "No engine applier" and "Non-seat create" on a real open
/// Proposal item.
#[tokio::test]
async fn no_actor_but_a_person_resolves_and_no_non_seat_raises() {
    let p = project();
    let (outcome, made) = proposed(&p.store).await;
    let before = journal(&p.db);
    for actor in not_people() {
        assert!(
            p.store
                .writer()
                .exec(
                    actor.clone(),
                    WriteCommand::ApplyResolution {
                        item_id: made.item_id.clone(),
                        past_max: None,
                    },
                )
                .is_err(),
            "{actor:?}"
        );
        assert_eq!(item_status(&p.store, &made.item_id).0, "open", "{actor:?}");
    }
    let args: ProposalArgs = am_store::parse_proposal_args(&propose_args(&[])).unwrap();
    for actor in [
        Actor::System {
            component: "engine".into(),
        },
        Actor::Human {
            person: "owner".into(),
            hat: REVIEWER_HAT.into(),
        },
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
    ] {
        assert!(
            p.store
                .writer()
                .exec(
                    actor.clone(),
                    WriteCommand::RaiseProposal {
                        step_run_id: made.step_run_id.clone().expect("a step run"),
                        tool_call_id: new_id(),
                        call_seq: 9,
                        proposal_id: new_id(),
                        args: args.clone(),
                        snapshot_hash: HASH.into(),
                        receipt: "Proposal recorded.".into(),
                    },
                )
                .is_err(),
            "{actor:?}"
        );
    }
    let after = journal(&p.db);
    assert_eq!(after.items, before.items);
    assert_eq!(after.audit.len(), before.audit.len());
    assert_eq!(proposals(&p.store, &outcome.run_id), vec![made]);
}

/// Matrix rows "Dismiss" and "Apply refused" over the API.
#[tokio::test]
async fn over_the_api_a_session_dismisses_and_apply_is_refused_in_words() {
    let rig = inbox::with_project_writer().await;
    let store = rig.store.as_ref().expect("a project").handle();
    let db = rig.runtime.as_ref().unwrap().state_db();
    let (_, made) = proposed(&store).await;
    let item = made.item_id.clone();
    let s = rig.sign_in().await;

    // The CLI token alone: UI class.
    let token = vec![(TOKEN_HEADER, rig.token())];
    for body in [r#"{"decision":"dismiss"}"#, r#"{"decision":"apply"}"#] {
        let r = rig
            .send("POST", &inbox::resolve_path(&item), &token, body)
            .await;
        envelope(&r, 403, "ui-class-only");
        assert_eq!(item_status(&store, &item).0, "open");
    }

    // Apply on a server with no applier: 409 in words, nothing written.
    let _ws = rig.events_with_session(&s, None).await;
    let before = journal(&db);
    let r = inbox::resolve(&rig, &s, &item, r#"{"decision":"apply"}"#).await;
    let e = envelope(&r, 409, "proposal-apply-unavailable");
    assert!(e.message.contains("Nothing was written"), "{}", e.message);
    assert!(e.message.contains("Dismiss"), "{}", e.message);
    let after = journal(&db);
    assert_eq!(after.items, before.items);
    assert_eq!(
        after.entries("inbox.resolved").len(),
        before.entries("inbox.resolved").len()
    );

    // Dismiss: 200, resolved by the person.
    let r = inbox::resolve(&rig, &s, &item, r#"{"decision":"dismiss"}"#).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        item_status(&store, &item),
        ("resolved".to_string(), Some(Decision::Dismiss))
    );
    let resolved = journal(&db).entries("inbox.resolved");
    assert_eq!(resolved.len(), 1, "{resolved:#?}");
    assert_eq!(resolved[0]["actor"]["kind"], "human", "{resolved:#?}");
}

/// Story 4.33b (plan T8): the Proposal applier port is named only in
/// am-server's handlers and state (and its re-export), implemented and
/// wired only in am-app; no engine, tool, schedule or provider crate holds
/// it, and no am-server code but the UI-class handlers calls it.
#[test]
fn the_applier_port_is_held_only_by_the_ui_class_handlers() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let allowed = [
        "am-server/src/proposal.rs",
        "am-server/src/state.rs",
        "am-server/src/lib.rs",
        "am-app/src/proposal_apply.rs",
        "am-app/src/main.rs",
    ];
    for (path, text) in sources(&crates) {
        if !path.contains("/src/") || path.contains("/tests/") {
            continue;
        }
        if text.contains("ProposalApplier") || text.contains("proposal_applier") {
            assert!(
                allowed.iter().any(|a| path.ends_with(a)),
                "{path} names the Proposal applier"
            );
        }
    }
    // Round 2, H1: the person comes only from the Inbox route's private
    // `owner()`; the Proposal handlers are handed it and never build one.
    let server = std::fs::read_to_string(crates.join("am-server/src/proposal.rs")).unwrap();
    assert!(!server.contains("owner()"), "proposal.rs builds a person");
    let inbox = std::fs::read_to_string(crates.join("am-server/src/inbox.rs")).unwrap();
    assert!(
        inbox.contains("\nfn owner() -> HumanActor"),
        "inbox.rs's owner() is private"
    );
    // Round 2, H1: the binding methods are named in shipped code only on
    // the apply chain (port, store adapter, store, writer, applier).
    let chain = [
        "am-domain/src/config_history.rs",
        "am-store/src/config_history.rs",
        "am-store/src/lib.rs",
        "am-config/src/writer.rs",
        "am-app/src/proposal_apply.rs",
    ];
    for (path, text) in sources(&crates) {
        if !path.contains("/src/") || path.contains("/tests/") {
            continue;
        }
        for name in ["begin_proposal_intent", "apply_proposal("] {
            if text.contains(name) {
                assert!(
                    chain.iter().any(|c| path.ends_with(c)),
                    "{path} names {name}"
                );
            }
        }
    }
    let routes: String = std::fs::read_to_string(crates.join("am-server/src/routes.rs"))
        .unwrap()
        .split_whitespace()
        .collect();
    for route in ["undo-apply\",UiClass,", "own-edit\",UiClass,"] {
        assert!(routes.contains(route), "{route}");
    }
}
