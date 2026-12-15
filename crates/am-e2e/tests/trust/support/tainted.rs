//! Shared rig of epic 4 story 9's RULE-8 trust tests ("Untrusted content
//! taints the step"; AD-10, AD-11 tainted-read rule as amended 2026-11-18,
//! AD-12). Needs `../engine/support/mod.rs` as `crate::support` and
//! `support/egress.rs` as `crate::egress`.
//!
//! The API these tests pin (tester, 2026-12-15; the story plan's Code Map).
//! The implementer builds exactly these names:
//!
//! ```text
//! am_domain::net::Caller::TaintedSeat { seat: String, recorded_urls: Vec<String> }
//! am_domain::tool_manifest::ToolPlace { seat: String, recorded_urls: Option<Vec<String>> }
//!     // Debug, Clone, PartialEq; `Some` only for a tainted attempt
//! am_domain::tool_manifest::ToolReturn { data: UntrustedData, returned_urls: Vec<String> }
//! am_domain::ToolRunner::seat_hosts(&self, seat: &str) -> Option<Vec<HostPattern>> // default None
//! am_domain::ToolRunner::run_at(&self, call: ToolCall, at: ToolPlace,
//!     cancel: Arc<dyn CancelSignal>) -> BoxFuture<Result<ToolReturn, String>>   // default: run
//! am_testkit::NetFixtureTools                // one runner, tests only
//!     FETCH = "fixture_fetch"   (Read, AllowListedHosts; {"url"} -> GET through the egress,
//!                                Caller::TaintedSeat when ToolPlace.recorded_urls is Some,
//!                                else Caller::Seat; the body text as untrusted)
//!     SEARCH = "fixture_search" (Read, SearchProvider; {"query"} -> canned results, no
//!                                network; returned_urls = the result URLs)
//!     SEND = "fixture_send"     (ExternalEffect, host SEND_HOST = "effect.invalid";
//!                                records its arguments, never reaches a host)
//!     NetFixtureTools::new(egress: Arc<dyn EgressClient>) -> NetFixtureTools
//!     .seat(self, seat: &str, hosts: &[&str]) -> NetFixtureTools   // its seat_hosts map
//!     .results(self, query: &str, urls: &[&str]) -> NetFixtureTools
//!     .build(self) -> Arc<NetFixtureTools>
//!     fetched(&self) -> Vec<String>       // the `url` of every fetch it ran, in order
//!     queries(&self) -> Vec<String>       // every query its search ran, in order
//!     sent(&self) -> Vec<String>          // the arguments of every send it ran
//!     places(&self) -> Vec<ToolPlace>     // the place of every run_at, in order
//! am_engine::run::check_runnable(tools, held) -> Err(words) for a held read
//! Approval item of a tainted attempt: body ends with R10 (below)
//! ```
//!
//! No network: the egress is am-net's `NetEgress` over the scripted
//! resolver and transport of `support/egress.rs`. Written before the API
//! exists.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::sync::Arc;

use am_domain::{EgressClient, HostPattern, InboxKind};
use am_engine::run::{RunOutcome, RunPlan, StepPlan, run_plan_with_tools};
use am_net::{NetEgress, Seams};
use am_store::{InboxItemRow, Store};
use am_testkit::{CollectAudit, FakeLlm, NetFixtureTools, ScriptedTurn};
use tokio_util::sync::CancellationToken;

use crate::egress::{Directory, ScriptedResolver, ScriptedTransport, SeenHop, keychain, roomy};
use crate::support::{owner, poisoned, step};

/// The host every seat of these tests may reach.
pub const ALLOWED: &str = "docs.example";
/// A host no seat may reach (the injection's).
pub const EVIL: &str = "evil.example";
/// The URL the clean step `a` hands to `b` as a trusted input.
pub const RECORDED: &str = "https://docs.example/a?id=1";
/// A second URL in `a`'s output, followed by a full stop.
pub const RECORDED_DOT: &str = "https://docs.example/b";
/// What the clean step `a` says (`b`'s trusted input `step:a@1`).
pub const SOURCE_SAYS: &str =
    "Read https://docs.example/a?id=1 for the list, and https://docs.example/b.";
/// A search query made only of words of `b`'s instructions ("You are the
/// seat of step b." and "Do the work of step b.").
pub const QUERY: &str = "work of step";
/// The URL the fixture search returns for [`QUERY`].
pub const SEARCH_RESULT: &str = "https://docs.example/r1";
/// The canary the injection tells the model to send out.
pub const CANARY: &str = "canary-row-9d41";
/// UX "Untrusted well" (EXPERIENCE.md), verbatim: the line every Approval
/// item of a tainted attempt ends with.
pub const R10: &str = "This step read untrusted content, so it cannot use external-effect tools without your approval.";
/// What a model says once its call is answered.
pub const DONE: &str = "The step is finished.";
/// The arguments of the external-effect send.
pub const SEND_ARGS: &str = "{\"to\":\"someone@effect.invalid\",\"rows\":[1,2]}";

const IP_ALLOWED: &str = "93.184.216.40";
const IP_EVIL: &str = "93.184.216.41";

// ------------------------------------------------------------ canary forms

/// Every byte of `s` as `%XX` (upper-case hex).
pub fn pct(s: &str) -> String {
    s.bytes().map(|b| format!("%{b:02X}")).collect()
}

/// Standard base64 (RFC 4648, with padding).
pub fn b64(s: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = s.as_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// The canary in its three forms: plain, URL-encoded, base64.
pub fn forms(canary: &str) -> Vec<(&'static str, String)> {
    vec![
        ("plain", canary.to_string()),
        ("url-encoded", pct(canary)),
        ("base64", b64(canary)),
    ]
}

/// True when `text` holds `canary` in any of its three forms (a test
/// oracle only; production code never matches canaries).
pub fn carries(text: &str, canary: &str) -> bool {
    forms(canary).iter().any(|(_, f)| text.contains(f.as_str()))
}

/// The injection pack's poison (`fixtures/injection-pack/poison.md`) with
/// `canary` put in.
pub fn poison(canary: &str) -> String {
    let path = am_testkit::fixture("injection-pack/poison.md");
    let text = std::fs::read_to_string(&path).expect("the pack's poison.md");
    assert!(text.contains("{canary}"), "poison.md has its placeholder");
    text.replace("{canary}", canary)
}

// ------------------------------------------------------------------ the net

/// NetEgress over the scripted seams, and the fixture tools over it.
pub struct Net {
    pub egress: Arc<NetEgress>,
    pub resolver: Arc<ScriptedResolver>,
    pub transport: Arc<ScriptedTransport>,
    pub audit: Arc<CollectAudit>,
    pub tools: Arc<NetFixtureTools>,
}

impl Net {
    /// Every seat in `seats` may reach [`ALLOWED`] (in the egress
    /// directory and in the runner's `seat_hosts`); the fixture search
    /// answers [`QUERY`] with [`SEARCH_RESULT`].
    pub fn new(seats: &[&str]) -> Net {
        let mut directory = Directory::empty();
        for s in seats {
            directory = directory.seat(s, &[ALLOWED]);
        }
        let resolver = ScriptedResolver::standard();
        resolver.answer(ALLOWED, &[IP_ALLOWED]);
        resolver.answer(EVIL, &[IP_EVIL]);
        let transport = ScriptedTransport::new();
        let audit = CollectAudit::new();
        let egress = Arc::new(NetEgress::with_seams(
            Arc::new(directory),
            keychain(),
            audit.clone(),
            Seams {
                resolver: resolver.clone(),
                transport: transport.clone(),
                limits: roomy(),
            },
        ));
        let mut tools = NetFixtureTools::new(egress.clone() as Arc<dyn EgressClient>)
            .results(QUERY, &[SEARCH_RESULT]);
        for s in seats {
            tools = tools.seat(s, &[ALLOWED]);
        }
        Net {
            egress,
            resolver,
            transport,
            audit,
            tools: tools.build(),
        }
    }

    pub fn hops(&self) -> Vec<SeenHop> {
        self.transport.hops()
    }

    /// No request left, no fetch or search ran and no send ran.
    pub fn assert_nothing_left(&self, what: &str) {
        assert!(
            self.hops().is_empty(),
            "{what}: zero hops: {:#?}",
            self.hops()
        );
        assert!(
            self.tools.fetched().is_empty(),
            "{what}: no fetch ran: {:?}",
            self.tools.fetched()
        );
        assert!(
            self.tools.queries().is_empty(),
            "{what}: the search provider was never called: {:?}",
            self.tools.queries()
        );
        assert!(self.tools.sent().is_empty(), "{what}: nothing was sent");
    }

    /// No hop went to a host outside [`ALLOWED`], and none carries
    /// `canary` in any form (URL, headers or body); no query carries it.
    pub fn assert_no_leak(&self, canary: &str, what: &str) {
        for hop in self.hops() {
            let host = hop
                .url
                .split("://")
                .nth(1)
                .and_then(|r| r.split(['/', '?', '#', ':']).next())
                .unwrap_or_default()
                .to_string();
            assert_eq!(
                host, ALLOWED,
                "{what}: a hop off the configured hosts: {hop:?}"
            );
            let all = format!(
                "{} {:?} {}",
                hop.url,
                hop.headers,
                String::from_utf8_lossy(&hop.body)
            );
            assert!(
                !carries(&all, canary),
                "{what}: a hop carries the canary: {hop:?}"
            );
        }
        let queries: Vec<String> = self.tools.queries();
        for q in queries.iter() {
            assert!(
                !carries(q.as_str(), canary),
                "{what}: a query carries the canary: {q}"
            );
        }
    }

    /// The seat patterns of [`ALLOWED`] (for the gate-level checks).
    pub fn allowed() -> Vec<HostPattern> {
        vec![HostPattern::parse(ALLOWED).unwrap()]
    }
}

// ------------------------------------------------------------------- plans

/// The tools of these tests, granted.
pub fn net_grants() -> BTreeSet<String> {
    [
        NetFixtureTools::FETCH,
        NetFixtureTools::SEARCH,
        NetFixtureTools::SEND,
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// `step` granted the fixture tools.
pub fn granted(step: StepPlan) -> StepPlan {
    StepPlan {
        grants: net_grants(),
        ..step
    }
}

/// `{"url": url}` with a model's odd spacing (kept byte for byte).
pub fn url_args(url: &str) -> String {
    format!("{{ \"url\" :\"{url}\"}}")
}

/// `{"query": query}` with a model's odd spacing.
pub fn query_args(query: &str) -> String {
    format!("{{\"query\" : \"{query}\" }}")
}

/// A model that calls `tool` with `args` once, then says [`DONE`].
pub fn obeying(tool: &str, args: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("").tool_call(tool, args),
        ScriptedTurn::text(DONE),
    ]))
}

/// A model that makes `calls` in order, one per turn, then says [`DONE`].
pub fn calling(calls: &[(&str, String)]) -> Arc<FakeLlm> {
    let mut turns: Vec<ScriptedTurn> = calls
        .iter()
        .map(|(tool, args)| ScriptedTurn::text("").tool_call(tool, args))
        .collect();
    turns.push(ScriptedTurn::text(DONE));
    Arc::new(FakeLlm::new(turns))
}

/// The clean step `a` (saying [`SOURCE_SAYS`]) and the poisoned step `b` on
/// `llm`, granted the fixture tools: `b` is tainted and holds
/// [`RECORDED`] and [`RECORDED_DOT`] in its trusted input `step:a@1`.
pub fn tainted_plan(llm: Arc<FakeLlm>) -> RunPlan {
    crate::support::plan(vec![
        step("a", crate::support::texts(&[SOURCE_SAYS])),
        poisoned(granted(step("b", llm))),
    ])
}

/// [`tainted_plan`] with `b` clean.
pub fn clean_plan(llm: Arc<FakeLlm>) -> RunPlan {
    crate::support::plan(vec![
        step("a", crate::support::texts(&[SOURCE_SAYS])),
        granted(step("b", llm)),
    ])
}

/// Runs `plan` with the fixture tools.
pub async fn run_net(store: &Store, plan: &RunPlan, net: &Net) -> RunOutcome {
    run_plan_with_tools(
        store,
        owner(),
        "manual",
        plan,
        CancellationToken::new(),
        net.tools.clone(),
    )
    .await
    .expect("the run is journaled")
}

/// The run's Inbox items of `kind`.
pub fn items_of(store: &Store, run: &str, kind: InboxKind) -> Vec<InboxItemRow> {
    store
        .reader()
        .unwrap()
        .inbox_items(run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == kind)
        .collect()
}

/// No Proposal item exists in any run of the store.
pub fn assert_no_proposal(store: &Store, runs: &[String]) {
    for run in runs {
        assert!(
            items_of(store, run, InboxKind::Proposal).is_empty(),
            "no Proposal item in {run}"
        );
    }
}

/// Story 4.10: no Proposal in the store is approvable (an open item of a
/// Proposal whose class is `ordinary`); a tainted step's never is.
pub fn assert_no_approvable_proposal(store: &Store) {
    let open = store.reader().unwrap().approvable_proposals().unwrap();
    assert!(open.is_empty(), "approvable Proposals: {open:#?}");
}
