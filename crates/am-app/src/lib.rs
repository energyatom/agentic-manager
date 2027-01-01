//! `am-app`: the composition root (AD-32). It wires adapters to ports and
//! hosts the `agentic` CLI: `serve`, `validate` (story 1.4), `audit export`
//! and `audit verify` (story 1.7), the journaled spike run used by criterion
//! 2, and the `spike` subcommands for the owner's live runs. Since story
//! 1.13 it resolves each project's runtime folder outside the project
//! ([`runtime`]) through the OS identity adapters ([`identity`]). Story 2.1
//! adds `agentic accounts` ([`accounts`]; since story 5.5a an Account is
//! added and removed on its card in the app, over [`accounts::card`]) and
//! the owner's real terminal ([`terminal`]).
//! Epic 3 story 1 adds `agentic run <workflow>` and `agentic status`
//! ([`run`]): a configured workflow's run on am-engine's driver. Story 2.2
//! wires the egress client ([`egress`]): the project's egress directory and
//! the store-backed audit sink; the spike's `c1` and `c4` commands left the
//! binary (owner decision 9, 2026-11-22). Story 2.12 moves Accounts to this
//! Mac ([`user`]) and makes [`key_use`] the one check before any key read.
//! Story 3.2 adds [`serving`]: `agentic serve`'s owner-only check at start
//! and its per-launch CLI token file. Story 3.4 adds `agentic gate`
//! ([`gate`]): the owner decides open Inbox items on a terminal. Story 3.7
//! prices a run's steps from its pinned snapshot (`prices`) and adds spend
//! to `agentic status` (`spend`). Story 2.5 adds [`logging`]: the
//! redacting log sink, the panic hook and the CLI's redacting writers.
//! Story 4.11 adds [`department`]: `agentic export` and `agentic import`.
//! Story 5.4 adds [`model_desk`]: the seat sheet's model picker and test.
//! Story 5.9 adds [`access_desk`]: its tools, budget and touch panel.
//! Story 5.10 adds [`org_desk`]: seats and teams added, moved and removed.
#![forbid(unsafe_code)]

// The composition root depends on every adapter (Design Paradigm table); the
// crates the spike leaves empty are linked here so the graph stays as designed.
use am_api as _;
use am_connectors as _;
use am_extract as _;
use am_mcp as _;
use am_render as _;
use am_services as _;

pub mod access_desk;
pub mod accounts;
pub mod budgets;
pub mod cli;
pub mod config_edit;
pub mod config_update;
pub mod department;
pub mod drop_watch;
pub mod egress;
pub mod exec_clean;
pub mod extract;
pub mod gate;
pub mod golden_local;
pub mod golden_record;
pub mod grant_hold;
mod host_pace;
pub mod identity;
pub mod import_apply;
pub mod import_desk;
pub mod key_use;
pub mod lineage;
pub mod locale;
pub mod logging;
pub mod model_desk;
pub mod open_cli;
mod opener;
pub mod org;
pub mod org_desk;
mod prices;
pub mod projects;
pub mod proposal_apply;
pub mod providers;
pub mod raw_stream;
pub mod resume;
pub mod routing;
pub mod run;
pub mod runtime;
pub mod sample_seed;
pub mod schedule_driver;
pub mod schedules;
mod seat_card;
mod seat_files;
pub mod serve;
pub mod serve_driver;
pub mod service;
pub mod serving;
pub mod smoke;
pub mod sources;
mod spend;
pub mod spike;
pub mod stop_hold;
pub mod stop_watch;
pub mod stored_keys;
pub mod terminal;
mod touch;
pub mod user;
pub mod web_sources;
pub mod workflows;

use std::sync::Arc;

use am_domain::SecretStore;

/// The Anthropic model `agentic accounts test` calls when none is named.
pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-opus-5-5";

/// The OS keychain store.
pub fn keychain() -> Arc<dyn SecretStore> {
    Arc::new(am_secrets::KeychainStore::new())
}
