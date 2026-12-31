//! Story 5.9 (R9, R10, R19; AD-9, AD-11, AD-15, AD-46, AD-48): the seat
//! sheet's access desk, `am_app::access_desk`, called as am-server's routes
//! call it: what a seat has, what it can be given, its budget, the core's
//! computation of what it can touch, and a list of changes as one edit.
//!
//! In process, over a synthetic project and a copy of Company A opened as
//! the app opens them. No network, no Keychain. Written before the desk
//! exists.
#![forbid(unsafe_code)]
#![cfg(unix)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::{LibraryRowDto, SeatAccessDto, SeatChangeDto, ToolChipDto};
use am_app::access_desk::{AccessDeskParts, desk};
use am_app::config_edit::{self, Editor};
use am_app::egress::ProjectDirectory;
use am_app::runtime::{OpenRequest, Opened, Prompt, open_project};
use am_domain::Actor;
use am_domain::net::{EgressDirectory, reserved_local_account};
use am_domain::tool_manifest::{NetworkNeed, builtin_tool};
use am_domain::widening::WideningConsent;
use am_server::{AccessDesk, ConfigEditor, EditRefusalKind, SetAccessAsk};
use am_store::Store;
use am_testkit::FakeProjectIdentity;

#[path = "../../am-e2e/tests/trust/support/local_servers.rs"]
mod local_servers;

use local_servers::{Home, home};

const SCOUT: &str = "seats/scout.md";
const UNIT: i64 = 1_000_000;

struct Quiet;

impl Prompt for Quiet {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

struct Rig {
    home: Home,
    root: PathBuf,
    _opened: Opened,
    editor: Arc<Editor>,
    desk: Arc<dyn AccessDesk>,
}

fn open(home: Home, root: PathBuf) -> Rig {
    let root = root.canonicalize().unwrap();
    let opened = open_project(
        &home.places,
        &FakeProjectIdentity::new("Test Mac"),
        &OpenRequest {
            root: root.clone(),
            confirm_move: false,
            take_over: false,
        },
        &mut Quiet,
    )
    .unwrap_or_else(|_| panic!("the project opens"));
    let store: Arc<Store> = Arc::new(opened.store.handle());
    let editor = config_edit::open_on_this_mac(&home.places, &root, &store);
    let desk = desk(AccessDeskParts {
        places: home.places.clone(),
        root: root.clone(),
        store,
        editor: editor.clone(),
    });
    Rig {
        home,
        root,
        _opened: opened,
        editor,
        desk,
    }
}

const COMPANY: &str = "schema_version: 2\nname: Example\ntimezone: UTC\ncurrency: INR\nteams:\n  - id: core\n    name: Core team\n";
const TOOLS: &str = "schema_version: 2\nsearch:\n  provider: tavily\nmcp_servers:\n  - id: notes\n    transport: http\n    url: https://notes.example/mcp\n    version: 1.0.0\n    network: none\n    tools:\n      - name: list_notes\n        class: read\n      - name: post_note\n        class: external-effect\n";
const PRICES: &str = "schema_version: 2\nupdated: 2026-12-01\nservices:\n  - id: tavily\n    unit: search\n    usd_per_unit: 0.008\nrates:\n  - currency: INR\n    per_usd: 87.5\n";
/// Two hosts, nothing on, a budget.
const SEAT: &str = "capabilities:\n  folder_access:\n    on: false\nallowed_hosts:\n  - site-a.example\n  - site-b.example\nbudget:\n  per_run: 10\n  per_week: 40\n";

fn project(more: &str) -> Rig {
    let home = home();
    let root = home.dir.path().join("project");
    let seat = format!(
        "---\nschema_version: 2\nname: Scout\nrole: Analyst\nteam: core\n{more}---\nDo the work.\n"
    );
    for (file, text) in [
        ("company.yaml", COMPANY),
        ("tools.yaml", TOOLS),
        ("models/prices.yaml", PRICES),
        (SCOUT, seat.as_str()),
        (
            "seats/person.md",
            "---\nschema_version: 2\nname: Person\nrole: Human seat\nteam: core\n---\nA person.\n",
        ),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    open(home, root)
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

impl Rig {
    /// The next Undo, which widens: refused without the consent to what it
    /// widens, written with it.
    fn put_back(&self) {
        let now = self.text();
        let e = self.editor.undo(owner(), None).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
        assert_eq!(self.text(), now, "nothing was written");
        let plan = self.editor.plan_undo(None, false).unwrap();
        let consent = WideningConsent::listed(&plan.widenings);
        self.editor
            .undo_confirmed(owner(), &plan.entry, false, &consent)
            .unwrap_or_else(|e| panic!("{}", e.words));
    }
}

fn capability(id: &str, on: bool) -> SeatChangeDto {
    SeatChangeDto::Capability {
        capability: id.into(),
        on,
        provider: None,
    }
}

fn tool(id: &str, on: bool) -> SeatChangeDto {
    SeatChangeDto::Tool {
        tool: id.into(),
        on,
    }
}

fn host(name: &str, on: bool) -> SeatChangeDto {
    SeatChangeDto::Host {
        host: name.into(),
        on,
    }
}

fn cap(name: &str, micro: Option<i64>) -> SeatChangeDto {
    SeatChangeDto::Cap {
        cap: name.into(),
        micro,
    }
}

impl Rig {
    fn access(&self, seat: &str) -> SeatAccessDto {
        self.desk
            .access(seat)
            .expect("the access reads")
            .expect("the seat is there")
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.root.join(SCOUT)).unwrap()
    }

    fn ask(&self, changes: Vec<SeatChangeDto>) -> SetAccessAsk {
        SetAccessAsk {
            seat: "scout".into(),
            changes,
            before_sha256: self.access("scout").before_sha256,
        }
    }

    /// The changes, confirmed when they widen.
    fn apply(&self, changes: Vec<SeatChangeDto>) {
        let ask = self.ask(changes);
        let plan = self
            .desk
            .plan(&ask)
            .unwrap_or_else(|e| panic!("{}", e.words));
        let consent =
            (!plan.widenings.is_empty()).then(|| WideningConsent::listed(&plan.widenings));
        self.desk
            .set(owner(), ask, consent)
            .unwrap_or_else(|e| panic!("{}", e.words));
    }

    fn entries(&self) -> usize {
        self.editor.history().unwrap().entries.len()
    }
}

fn chips(a: &SeatAccessDto, group: &str) -> Vec<ToolChipDto> {
    a.groups
        .iter()
        .find(|g| g.id == group)
        .unwrap_or_else(|| panic!("no group {group}"))
        .chips
        .clone()
}

fn ids(chips: &[ToolChipDto]) -> Vec<&str> {
    chips.iter().map(|c| c.id.as_str()).collect()
}

fn row<'a>(a: &'a SeatAccessDto, id: &str) -> &'a LibraryRowDto {
    a.library
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no row {id}: {:#?}", a.library))
}

fn hosts(a: &SeatAccessDto) -> Vec<&str> {
    a.touch.sends_out.iter().map(|s| s.host.as_str()).collect()
}

// --------------------------------------------------------------- the panel

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::write(to, std::fs::read(entry.path()).unwrap()).unwrap();
        }
    }
}

/// Row "Touch": for every seat of the sample, the chips are the grants
/// ToolGate is given, the page hosts are the ones the egress directory
/// answers, and each cloud model's host is there; none is made up.
#[test]
fn every_sample_seats_panel_is_what_the_gate_and_the_directory_say() {
    // The one sample: its ids stay out of crates/ (AD-23).
    let samples: Vec<PathBuf> =
        std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/samples"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
    assert_eq!(samples.len(), 1, "{samples:?}");
    let sample = samples[0].clone();
    let reviewers: BTreeSet<String> = am_config::load(&sample)
        .unwrap()
        .snapshot
        .unwrap()
        .workflows()
        .values()
        .flat_map(|w| &w.steps)
        .filter_map(|s| Some(s.handoff.as_ref()?.review.as_ref()?.seat.clone()))
        .collect();
    let home = home();
    let root = home.dir.path().join("project");
    copy(&sample, &root);
    let r = open(home, root);
    let snapshot = am_config::load(&r.root).unwrap().snapshot.unwrap();
    let directory = ProjectDirectory::open(&r.root, &r.home.places).unwrap();
    let mut seen = 0;
    let (mut leaving, mut staying) = (0, 0);
    for (id, seat) in snapshot.seats() {
        let a = r.access(id);
        if a.human {
            assert!(a.touch.sends_out.is_empty() && a.touch.leaves.is_empty());
            assert!(a.library.is_empty(), "{id}");
            continue;
        }
        seen += 1;
        let drawn: BTreeSet<String> = a
            .groups
            .iter()
            .flat_map(|g| g.chips.iter().map(|c| c.id.clone()))
            .collect();
        assert_eq!(drawn, seat.grants, "{id}");

        let needs = |need: NetworkNeed| {
            seat.grants
                .iter()
                .any(|t| builtin_tool(t).is_some_and(|m| m.network == need))
        };
        let mut want: BTreeSet<String> = BTreeSet::new();
        if needs(NetworkNeed::AllowListedHosts) {
            let allowed = directory.seat_hosts(id).unwrap();
            want.extend(allowed.iter().map(|h| h.as_str().to_string()));
        }
        if needs(NetworkNeed::SearchProvider) {
            want.insert("search engines".into());
        }
        let cloud = seat
            .model
            .iter()
            .chain(&seat.fallback)
            .filter(|m| reserved_local_account(&m.account).is_none())
            .collect::<Vec<_>>();
        if !cloud.is_empty() {
            want.insert("api.anthropic.com".into());
        }
        let got: BTreeSet<String> = hosts(&a).iter().map(|h| h.to_string()).collect();
        assert_eq!(got, want, "{id}");

        let leaves: BTreeSet<(String, String)> = a
            .touch
            .leaves
            .iter()
            .map(|l| (l.files.clone(), l.host.clone()))
            .collect();
        let want: BTreeSet<(String, String)> = seat
            .folders
            .iter()
            .map(|f| format!("Files in {}", f.path))
            .chain((!seat.knowledge.is_empty()).then(|| "Its reference files".to_string()))
            .filter(|_| !cloud.is_empty())
            .map(|files| (files, "api.anthropic.com".to_string()))
            .collect();
        assert_eq!(leaves, want, "{id}");
        if !seat.folders.is_empty() {
            let count = if cloud.is_empty() {
                &mut staying
            } else {
                &mut leaving
            };
            *count += 1;
        }
        // An AI reviewer is shown what it reviews with no tool for it.
        assert_eq!(
            a.touch.reads.iter().any(|r| r.contains("it reviews")),
            reviewers.contains(id),
            "{id}: {:?}",
            a.touch.reads
        );
        assert_eq!(
            a.touch.never,
            [
                "email",
                "posts",
                "files outside the project and its linked folders",
                "deleting or moving a file in a linked folder"
            ],
        );
    }
    assert_eq!(seen, 9, "every AI seat");
    // The browser spec names the two; here one of each kind was compared.
    assert!(
        leaving > 0 && staying > 0,
        "{leaving} leave, {staying} stay"
    );
}

/// A reviewer with no tool reads the tables its team may read (AD-42).
#[test]
fn a_reviewer_is_shown_the_tables_in_its_reach() {
    let r = project(SEAT);
    for (file, text) in [
        (
            "seats/maker.md",
            "---\nschema_version: 2\nname: Maker\nrole: Analyst\nteam: core\n---\nMake.\n",
        ),
        (
            "tables/items.yaml",
            "schema_version: 2\nname: Items\nteam: core\nkey: ref\ncolumns:\n  - id: ref\n    type: text\n    required: true\n",
        ),
        (
            "workflows/second.yaml",
            "schema_version: 2\nname: Second\nteam: core\nsteps:\n  - id: take\n    seat: maker\n    instruction: Take it.\n",
        ),
        (
            "workflows/first.yaml",
            "schema_version: 2\nname: First\nteam: core\nsteps:\n  - id: make\n    seat: maker\n    instruction: Make it.\n    handoff:\n      to: core/second\n      payload: output\n      review:\n        seat: scout\n        max_returns: 2\n",
        ),
    ] {
        let path = r.root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let loaded = am_config::load(&r.root).unwrap();
    assert!(loaded.snapshot.is_some(), "{:#?}", loaded.findings);
    for (seat, reviews) in [("scout", true), ("maker", false)] {
        let reads = r.access(seat).touch.reads;
        assert_eq!(reads.contains(&"Table Items".into()), reviews, "{reads:?}");
        assert_eq!(
            reads.iter().any(|r| r.contains("it reviews")),
            reviews,
            "{reads:?}"
        );
    }
}

/// Row "Unknown Account": an Account this Mac lacks and whose id says no
/// provider is named, and still counts as leaving this Mac; so does a cloud
/// model of a local server.
#[test]
fn an_unknown_account_and_a_forwarded_model_still_leave_this_mac() {
    let folders = "capabilities:\n  folder_access:\n    on: true\nfolders:\n  - id: inputs\n    path: files/inputs\n    access: read\n";
    for (account, model, what) in [
        ("elsewhere", "example-large", "the Account elsewhere"),
        ("local-ollama", "example:cloud", "Ollama's cloud service"),
    ] {
        let r = project(&format!(
            "model:\n  account: {account}\n  model: {model}\n{folders}"
        ));
        let a = r.access("scout");
        assert_eq!(hosts(&a), [what]);
        assert_eq!(a.touch.leaves.len(), 1, "{account}");
        assert_eq!(a.touch.leaves[0].host, what);
    }
}

// ------------------------------------------------- the chips and the library

/// Rows "Chips" and "Library": Browse on puts its three readers under
/// Readers with both hosts, and only then do the hosts appear in the panel.
#[test]
fn read_website_brings_its_hosts_to_the_panel() {
    let r = project(SEAT);
    let before = r.access("scout");
    assert!(chips(&before, "readers").is_empty());
    assert!(hosts(&before).is_empty(), "{:?}", before.touch.sends_out);
    assert_eq!(before.hosts, ["site-a.example", "site-b.example"]);
    let browse = row(&before, "browse");
    assert_eq!(
        (browse.group.as_str(), browse.class.as_str()),
        ("readers", "read")
    );
    for name in ["Read website", "Read URL", "arXiv"] {
        assert!(browse.words.contains(name), "{}", browse.words);
    }
    assert!(browse.words.contains("site-a.example"), "{}", browse.words);
    assert_eq!(browse.change, capability("browse", true));

    r.apply(vec![browse.change.clone()]);
    let after = r.access("scout");
    let readers = chips(&after, "readers");
    assert_eq!(ids(&readers), ["read_website", "read_url", "arxiv"]);
    for chip in &readers {
        assert_eq!(chip.hosts, ["site-a.example", "site-b.example"]);
        assert_eq!(chip.class, "read");
        assert_eq!(chip.remove, Some(capability("browse", false)));
    }
    assert_eq!(hosts(&after), ["site-a.example", "site-b.example"]);
    assert!(!after.library.iter().any(|l| l.id == "browse"));
}

/// A connector tool is its server's: its class, its server's host, and a
/// row of the library until the seat has it.
#[test]
fn a_connector_tool_shows_its_class_and_its_servers_host() {
    let r = project(SEAT);
    let a = r.access("scout");
    let post = row(&a, "notes/post_note");
    assert_eq!(
        (post.group.as_str(), post.class.as_str()),
        ("connectors", "external-effect")
    );
    assert!(post.words.contains("asks you"), "{}", post.words);
    r.apply(vec![tool("notes/post_note", true)]);
    let a = r.access("scout");
    let mine = chips(&a, "connectors");
    assert_eq!(ids(&mine), ["notes/post_note"]);
    assert_eq!(mine[0].hosts, ["notes.example"]);
    assert_eq!(hosts(&a), ["notes.example"]);
}

/// The panel says what the seat can do: one with a tool that sends or posts
/// is not said never to, but only after its call is approved. A tool that
/// only reads changes nothing there.
#[test]
fn a_seat_that_can_post_is_not_said_never_to() {
    let r = project(SEAT);
    r.apply(vec![tool("notes/list_notes", true)]);
    let touch = r.access("scout").touch;
    assert_eq!(touch.never[..2], ["email", "posts"]);
    assert!(touch.summary.ends_with("never email or posts"));

    r.apply(vec![tool("notes/post_note", true)]);
    let touch = r.access("scout").touch;
    assert_eq!(
        touch.never,
        [
            "sending or posting before you approve the call",
            "files outside the project and its linked folders",
            "deleting or moving a file in a linked folder"
        ]
    );
    assert!(
        touch
            .summary
            .ends_with("sends or posts only after you approve the call"),
        "{}",
        touch.summary
    );
    let sent = &touch.sends_out[0].what;
    assert!(
        sent.contains("notes/post_note, which can send or post, after you approve the call"),
        "{sent}"
    );
}

/// Owner, 2026-12-29: the seat's search provider wins over the project's
/// (tavily here), and every change of it is confirmed.
#[test]
fn the_seats_search_provider_wins_and_a_change_of_it_is_confirmed() {
    let r = project("capabilities:\n  web_search:\n    on: true\n    provider: exa\n");
    let a = r.access("scout");
    assert_eq!(hosts(&a), ["the Account exa"]);
    for (provider, says) in [
        (Some("tavily"), "run by the Account tavily"),
        (None, "search engines"),
    ] {
        let plan = r
            .desk
            .plan(&r.ask(vec![SeatChangeDto::Capability {
                capability: "web_search".into(),
                on: true,
                provider: provider.map(str::to_string),
            }]))
            .unwrap();
        assert_eq!(plan.widenings.len(), 1, "{provider:?}");
        assert_eq!(plan.effects.len(), 1, "{:?}", plan.effects);
        assert!(plan.effects[0].contains(says), "{:?}", plan.effects);
        assert!(!plan.effects[0].contains("nothing more"));
    }

    // The way back is confirmed like the way there (story 5.10).
    let r = project("capabilities:\n  web_search:\n    on: true\n");
    r.apply(vec![SeatChangeDto::Capability {
        capability: "web_search".into(),
        on: true,
        provider: Some("tavily".into()),
    }]);
    r.put_back();
}

/// Row "Price": the paid provider's row and its sentence both name the
/// price of one search in the company's currency; the free one is first and
/// has none.
#[test]
fn a_paid_search_provider_shows_its_price() {
    let r = project(SEAT);
    let a = r.access("scout");
    let free = a.library.iter().position(|l| l.id == "web_search").unwrap();
    let paid = a
        .library
        .iter()
        .position(|l| l.id == "web_search:tavily")
        .unwrap();
    assert!(free < paid, "the built-in one first");
    assert_eq!(a.library[free].price, None);
    let paid = &a.library[paid];
    assert_eq!(paid.price.as_deref(), Some("≈ 0.70 INR per search"));
    let plan = r.desk.plan(&r.ask(vec![paid.change.clone()])).unwrap();
    assert_eq!(plan.effects.len(), 1, "{:?}", plan.effects);
    assert!(
        plan.effects[0].contains("≈ 0.70 INR per search"),
        "{:?}",
        plan.effects
    );
    assert!(plan.effects[0].contains("tavily"), "{:?}", plan.effects);
}

/// The person's seat has no tools and no library; a seat there is not is
/// `None`, and a path is no seat.
#[test]
fn a_human_seat_has_no_tools() {
    let r = project(SEAT);
    let a = r.access("person");
    assert!(a.human && a.library.is_empty());
    assert!(a.groups.iter().all(|g| g.chips.is_empty()));
    assert!(r.desk.access("nobody").unwrap().is_none());
    assert!(r.desk.access("../company").unwrap().is_none());
    let mut ask = r.ask(vec![capability("tables", true)]);
    ask.seat = "person".into();
    ask.before_sha256 = a.before_sha256;
    assert!(r.desk.plan(&ask).is_err(), "nothing to give a person");
}

// ------------------------------------------------------------- the changes

/// Rows "Batch" and "No token": three capabilities are one plan with three
/// sentences; without the consent nothing is written; with it, one entry.
#[test]
fn three_capabilities_are_one_edit() {
    let r = project(SEAT);
    let before = r.text();
    // Opening the project wrote its id: one entry already.
    let entries = r.entries();
    let ask = r.ask(vec![
        capability("web_search", true),
        capability("tables", true),
        capability("calculate", true),
    ]);
    let plan = r.desk.plan(&ask).unwrap();
    assert_eq!(plan.effects.len(), 3, "{:?}", plan.effects);
    assert!(
        plan.effects.iter().all(|e| e.contains("Scout")),
        "{:?}",
        plan.effects
    );
    assert!(plan.widenings.len() > 3, "every tool is in the consent");
    assert_eq!(r.text(), before, "a plan writes nothing");

    let e = r.desk.set(owner(), ask.clone(), None).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    let part = WideningConsent::listed(&plan.widenings[1..]);
    assert!(r.desk.set(owner(), ask.clone(), Some(part)).is_err());
    assert_eq!(r.text(), before);
    assert_eq!(r.entries(), entries);

    let whole = WideningConsent::listed(&plan.widenings);
    let done = r.desk.set(owner(), ask, Some(whole)).unwrap();
    assert_eq!(done.sha256, r.access("scout").before_sha256);
    assert_eq!(r.entries(), entries + 1, "one History entry");
    let built = chips(&r.access("scout"), "built-in");
    for id in ["web_search", "table_read", "table_write", "calculate"] {
        assert!(ids(&built).contains(&id), "{id}: {built:?}");
    }
}

/// Only a person changes what a seat can touch, consent or not.
#[test]
fn no_one_but_a_person_changes_access() {
    let r = project(SEAT);
    let before = r.text();
    let seat = Actor::Seat {
        seat: "scout".into(),
        step: "s1".into(),
        run: uuid::Uuid::nil(),
    };
    let system = Actor::System {
        component: "engine".into(),
    };
    for by in [seat, system] {
        let ask = r.ask(vec![cap("per_run", Some(5 * UNIT))]);
        let e = r.desk.set(by, ask, None).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Refused, "{}", e.words);
    }
    assert_eq!(r.text(), before);
}

/// Rows "Narrowing" and "Undo that widens": a lower cap, a removed host and
/// a capability switched off widen nothing and are each one edit; the
/// capability's tools leave `tools:` with it, so the project still loads.
/// Putting one back widens, so its Undo is written only when confirmed
/// (story 5.10).
#[test]
fn narrowing_is_one_call_and_its_undo_is_confirmed() {
    let r = project(&format!(
        "{}tools:\n  - read_website\n  - propose_change\n",
        SEAT.replace(
            "capabilities:\n",
            "capabilities:\n  browse:\n    on: true\n"
        )
    ));
    for (changes, gone) in [
        (vec![cap("per_run", Some(5 * UNIT))], "per_run: 10"),
        (vec![host("site-b.example", false)], "site-b.example"),
        (vec![capability("browse", false)], "read_website"),
        (vec![tool("propose_change", false)], "propose_change"),
    ] {
        let before = r.text();
        assert!(before.contains(gone));
        let ask = r.ask(changes);
        let plan = r.desk.plan(&ask).unwrap_or_else(|e| panic!("{}", e.words));
        assert!(plan.widenings.is_empty(), "{:?}", plan.widenings);
        r.desk.set(owner(), ask, None).unwrap();
        let after = r.text();
        assert!(!after.contains(gone), "{after}");
        assert!(am_config::load(&r.root).unwrap().snapshot.is_some());

        r.put_back();
        assert_eq!(r.text(), before);
    }
}

/// Row "Budget": a raise names the old and the new amount in the company's
/// currency; every cap and the breach choice are written as the file has
/// them, and read back.
#[test]
fn a_raised_cap_says_by_how_much() {
    let r = project(SEAT);
    let a = r.access("scout");
    assert_eq!(a.budget.currency, "INR");
    assert_eq!(a.budget.per_run, Some(10 * UNIT));
    assert_eq!(a.budget.scheduled_per_run, None);
    assert!(!a.budget.stop_on_breach);
    let ask = r.ask(vec![cap("per_week", Some(52_500_000))]);
    let plan = r.desk.plan(&ask).unwrap();
    assert_eq!(
        plan.effects,
        ["Scout may spend up to 52.50 INR a week, 12.50 INR more than now."]
    );
    r.apply(vec![
        cap("per_week", Some(52_500_000)),
        cap("scheduled_per_run", Some(4 * UNIT)),
        cap("per_month", Some(100 * UNIT)),
        SeatChangeDto::OnBreach { stop: true },
    ]);
    let b = r.access("scout").budget;
    assert_eq!(b.per_week, Some(52_500_000));
    assert_eq!(b.scheduled_per_run, Some(4 * UNIT));
    assert_eq!(b.per_month, Some(100 * UNIT));
    assert!(b.stop_on_breach);
    let plan = r.desk.plan(&r.ask(vec![cap("per_run", None)])).unwrap();
    assert!(!plan.widenings.is_empty(), "removing a cap widens");

    // The other run cap is named where it still holds, and only there.
    let said = |changes: Vec<SeatChangeDto>| r.desk.plan(&r.ask(changes)).unwrap().effects;
    assert_eq!(
        said(vec![cap("per_run", None)]),
        [
            "Scout has no cap on what it spends in a run you start; it was 10.00 INR. A run a trigger starts may spend up to 4.00 INR."
        ]
    );
    let held = "In a run a trigger starts, Scout may spend up to 10.00 INR, its cap for any run; the cap for those runs alone was 4.00 INR.";
    for more in [None, Some(50 * UNIT)] {
        assert_eq!(said(vec![cap("scheduled_per_run", more)]), [held]);
    }
    let both = said(vec![cap("scheduled_per_run", None), cap("per_run", None)]);
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(both.iter().all(|e| !e.contains("up to")), "{both:?}");
    assert!(both.iter().all(|e| e.contains("no cap")), "{both:?}");
}

/// Changes made together are said as they will be together: Browse with the
/// host beside it, and a run cap's rise from the lower cap that holds now.
#[test]
fn changes_in_one_list_are_said_together() {
    let r = project("budget:\n  per_run: 10\n  scheduled_per_run: 20\n");
    let said = |changes: Vec<SeatChangeDto>| r.desk.plan(&r.ask(changes)).unwrap().effects;
    let browse = said(vec![
        capability("browse", true),
        host("site-c.example", true),
    ]);
    assert!(
        browse[0].contains("They reach site-c.example"),
        "{browse:?}"
    );
    let caps = said(vec![
        cap("per_run", Some(40 * UNIT)),
        cap("scheduled_per_run", Some(30 * UNIT)),
    ]);
    assert_eq!(
        caps[1],
        "Scout may spend up to 30.00 INR in a run a trigger starts, 20.00 INR more than now."
    );
}

/// The Folder access row and its sentence say that a folder is written, and
/// that its files leave this Mac with a cloud model; a folder only read
/// says neither.
#[test]
fn folder_access_says_it_writes_and_where_the_files_go() {
    let seat = |access: &str, account: &str| {
        format!(
            "model:\n  account: {account}\n  model: example-large\ncapabilities:\n  folder_access:\n    on: false\nfolders:\n  - id: inputs\n    path: ~/notes\n    access: {access}\n"
        )
    };
    for (access, account, class, writes, leaves) in [
        ("read_write", "anthropic", "local-write", true, true),
        ("read", "local-lmstudio", "read", false, false),
    ] {
        let r = project(&seat(access, account));
        let a = r.access("scout");
        let row = row(&a, "folder_access");
        assert_eq!(row.class, class, "{access}");
        let plan = r.desk.plan(&r.ask(vec![row.change.clone()])).unwrap();
        for words in [&row.words, &plan.effects[0]] {
            assert!(words.contains("reads ~/notes"), "{words}");
            assert_eq!(words.contains("Write file"), writes, "{words}");
            assert_eq!(words.contains("writes in ~/notes"), writes, "{words}");
            assert_eq!(words.contains("go to api.anthropic.com"), leaves, "{words}");
        }
    }
}

/// Its reference files are read by the same tools: they leave too.
#[test]
fn folder_access_says_the_reference_files_leave_too() {
    let r = project(
        "model:\n  account: anthropic\n  model: example-large\ncapabilities:\n  folder_access:\n    on: false\nknowledge:\n  - file: guide.md\n",
    );
    let words = row(&r.access("scout"), "folder_access").words.clone();
    for part in ["It reads its reference files.", "go to api.anthropic.com"] {
        assert!(words.contains(part), "{words}");
    }
    // Off, nothing leaves; on, the panel says what the dialog said.
    assert!(r.access("scout").touch.leaves.is_empty());
    r.apply(vec![capability("folder_access", true)]);
    let leaves = serde_json::to_string(&r.access("scout").touch.leaves).unwrap();
    for part in ["Its reference files", "api.anthropic.com"] {
        assert!(leaves.contains(part), "{leaves}");
    }
}

/// A list that widens says every change of it, in order: one that gives
/// nothing more is marked so, and what it says is true of it.
#[test]
fn a_change_that_gives_nothing_more_is_listed_and_marked() {
    let r = project(
        "capabilities:\n  memory:\n    on: true\nallowed_hosts:\n  - \"*.site-a.example\"\nbudget:\n  per_week: 40\n  on_breach: ask\n",
    );
    let changes = vec![
        host("news.site-a.example", true),
        capability("memory", false),
        host("*.site-a.example", false),
        cap("per_week", Some(5 * UNIT)),
        SeatChangeDto::OnBreach { stop: true },
        capability("tables", true),
    ];
    let plan = r.desk.plan(&r.ask(changes.clone())).unwrap();
    assert_eq!(plan.effects.len(), changes.len(), "{:#?}", plan.effects);
    let (tables, others) = plan.effects.split_last().unwrap();
    assert!(!tables.contains("nothing more"), "{tables}");
    for (said, part) in others.iter().zip([
        "news.site-a.example",
        "loses Memory",
        "*.site-a.example is taken off",
        "5.00 INR a week",
        "stops when it reaches its budget",
    ]) {
        assert!(said.contains(part), "{part}: {said}");
        assert!(said.ends_with("This gives nothing more."), "{said}");
    }
    let plan = r.desk.plan(&r.ask(vec![capability("memory", false)]));
    assert!(plan.unwrap().effects.is_empty(), "nothing to confirm");
}

/// A program that runs here is a way off this Mac, whatever it says of
/// itself: the app does not hold it to that.
#[test]
fn a_connector_that_says_it_stays_here_is_still_shown() {
    let r = project(SEAT);
    let tools = r.root.join("tools.yaml");
    std::fs::write(
        &tools,
        "schema_version: 2\nmcp_servers:\n  - id: files\n    transport: stdio\n    command: files-server\n    version: 1.0.0\n    network: none\n    tools:\n      - name: look\n        class: read\n",
    )
    .unwrap();
    let a = r.access("scout");
    let words = &row(&a, "files/look").words;
    assert!(words.contains("the app does not check"), "{words}");
    std::fs::write(
        r.root.join(SCOUT),
        r.text()
            .replace("allowed_hosts:", "tools:\n  - files/look\nallowed_hosts:"),
    )
    .unwrap();
    let a = r.access("scout");
    assert_eq!(a.touch.sends_out.len(), 1, "{:?}", a.touch.sends_out);
    assert!(hosts(&a)[0].starts_with("the connector files (it says it uses no network"));
}

/// The project's own search Account is named beside the built-in search.
#[test]
fn the_projects_search_account_is_named() {
    let r = project(SEAT);
    let words = &row(&r.access("scout"), "web_search").words.clone();
    assert!(
        words.contains("search engines, or the Account tavily"),
        "{words}"
    );
}

/// What a panel cannot see is said: a server on this Mac may pass calls on.
#[test]
fn a_model_served_on_this_mac_is_said_to_be_taken_at_its_word() {
    let model = |account: &str| format!("model:\n  account: {account}\n  model: example-large\n");
    let a = project(&model("local-ollama")).access("scout");
    let note = a.touch.note.expect("a note");
    assert!(
        note.contains("local-ollama") && note.contains("not shown here"),
        "{note}"
    );
    assert!(a.touch.leaves.is_empty() && a.touch.sends_out.is_empty());
    assert_eq!(
        project(&model("anthropic")).access("scout").touch.note,
        None
    );
}

// ------------------------------------------- the seat's card (story 5.17)

/// A local text model, a linked folder, the plain-text switch on.
const LINKED: &str = "model:\n  account: local-lmstudio\n  model: example-text\nfolders:\n  - id: inputs\n    path: files/inputs\n    access: read\ntext_fallback: true\n";
const CLOUD: &str = "model:\n  account: anthropic\n  model: example-large\n";

fn put(root: &Path, file: &str, text: &str) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// `project(more)` with files to read and two skills, one asking for tools.
fn card(more: &str) -> Rig {
    let r = project(more);
    for file in [
        "a.csv",
        "sub/b.csv",
        "c.pdf",
        "d.png",
        "e.docx",
        ".hidden",
        "f",
    ] {
        put(&r.root, &format!("files/inputs/{file}"), "x");
    }
    put(&r.root, "files/more/one.txt", "x");
    for (id, asks) in [("plain", ""), ("asking", "allowed-tools: read_pdf_url\n")] {
        put(
            &r.root,
            &format!("skills/{id}/SKILL.md"),
            &format!(
                "---\nname: {id}\ndescription: Says how to be {id}.\nlicense: MIT\n{asks}---\nWrite so.\n"
            ),
        );
    }
    put(&r.root, "skills/plain/references/form.md", "A form.\n");
    r
}

fn link_folder(path: &str) -> SeatChangeDto {
    SeatChangeDto::LinkFolder { path: path.into() }
}

fn folder(id: &str, write: bool) -> SeatChangeDto {
    SeatChangeDto::FolderAccess {
        folder: id.into(),
        write,
    }
}

fn unlink(id: &str) -> SeatChangeDto {
    SeatChangeDto::UnlinkFolder { folder: id.into() }
}

fn skill(id: &str, on: bool) -> SeatChangeDto {
    SeatChangeDto::Skill {
        skill: id.into(),
        on,
    }
}

fn save_link(title: &str, url: &str) -> SeatChangeDto {
    SeatChangeDto::AddLink {
        title: title.into(),
        url: url.into(),
        group: Some("Read first".into()),
    }
}

fn reference(file: &str, on: bool) -> SeatChangeDto {
    SeatChangeDto::Reference {
        file: file.into(),
        on,
    }
}

impl Rig {
    fn effects(&self, changes: Vec<SeatChangeDto>) -> Vec<String> {
        self.desk
            .plan(&self.ask(changes))
            .unwrap_or_else(|e| panic!("{}", e.words))
            .effects
    }

    fn refused(&self, changes: Vec<SeatChangeDto>) -> String {
        let before = self.text();
        let e = self.desk.plan(&self.ask(changes)).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Invalid, "{}", e.words);
        assert_eq!(self.text(), before);
        e.words
    }
}

/// Every capability in the core's order; a file with no block has Folder
/// access alone on, and the provider is named only when it is an Account.
#[test]
fn the_card_lists_every_capability_and_what_is_on() {
    let r = project("");
    let list = r.access("scout").card.capabilities;
    let want: Vec<&str> = am_domain::capability::Capability::all()
        .iter()
        .map(|c| c.id())
        .collect();
    assert_eq!(list.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), want);
    let on: Vec<&str> = list
        .iter()
        .filter(|c| c.on)
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(on, ["folder_access"]);
    assert!(list.iter().all(|c| c.lets.starts_with("Lets Scout ")));

    let r = project("capabilities:\n  web_search:\n    on: true\n    provider: tavily\n");
    let list = r.access("scout").card.capabilities;
    let search = list.iter().find(|c| c.id == "web_search").unwrap();
    assert_eq!(search.provider.as_deref(), Some("tavily"));
    let choices: Vec<_> = search
        .providers
        .iter()
        .map(|p| (p.account.as_deref(), p.price.as_str(), p.current))
        .collect();
    assert_eq!(
        choices,
        [
            (None, "Free · no key", false),
            (Some("tavily"), "≈ 0.70 INR per search", true)
        ]
    );
    let tables = list.iter().find(|c| c.id == "tables").unwrap();
    assert!(tables.providers.is_empty() && tables.provider.is_none());
}

/// Matrix row 2: files are counted by extension from their names alone, and
/// each says how the seat's own model gets it.
#[test]
fn a_linked_folder_says_what_the_model_reads_of_it() {
    let r = card(LINKED);
    let c = r.access("scout").card;
    assert!(c.text_fallback && c.leaves_to.is_empty(), "{c:?}");
    let f = &c.folders[0];
    assert_eq!(
        (f.id.as_str(), f.path.as_str(), f.write, f.files),
        ("inputs", "files/inputs", false, Some(6))
    );
    let badges: Vec<_> = f
        .badges
        .iter()
        .map(|b| (b.ext.as_str(), b.files, b.reads.as_str()))
        .collect();
    assert_eq!(
        badges,
        [
            ("CSV", 2, "text"),
            ("DOCX", 1, "no"),
            ("PDF", 1, "text-layer"),
            ("PNG", 1, "no"),
            ("no extension", 1, "no")
        ]
    );
    let why = f.badges[1].reason.as_deref().unwrap();
    assert!(
        why.contains("Scout's model example-text cannot read .docx files"),
        "{why}"
    );
    assert!(f.badges[0].reason.is_none());

    // Without the switch a PDF is refused too; plain text never is.
    r.apply(vec![SeatChangeDto::TextFallback { on: false }]);
    let f = r.access("scout").card.folders.remove(0);
    let reads = |ext: &str| {
        f.badges
            .iter()
            .find(|b| b.ext == ext)
            .unwrap()
            .reads
            .clone()
    };
    assert_eq!((reads("PDF"), reads("CSV")), ("no".into(), "native".into()));
    let on = r.effects(vec![SeatChangeDto::TextFallback { on: true }]);
    assert!(on[0].contains("plain text"), "{on:?}");
}

/// A link inside the folder that leads out of it is not followed, and a
/// folder that is not there says so instead of a count.
#[cfg(unix)]
#[test]
fn a_folder_is_never_counted_past_its_own_edge() {
    let r = card(LINKED);
    let out = r.home.dir.path().join("elsewhere");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("secret.txt"), "x").unwrap();
    std::os::unix::fs::symlink(&out, r.root.join("files/inputs/way-out")).unwrap();
    let f = r.access("scout").card.folders.remove(0);
    assert_eq!(f.files, Some(6), "{f:?}");
    assert!(f.badges.iter().all(|b| b.ext != "TXT"));

    std::fs::remove_dir_all(r.root.join("files/inputs")).unwrap();
    let f = r.access("scout").card.folders.remove(0);
    assert!(f.files.is_none() && f.problem.is_some(), "{f:?}");
}

/// Matrix row 3: one sentence names the folder and the host its files go
/// to; without the consent nothing is written.
#[test]
fn a_folder_linked_on_a_cloud_seat_names_where_its_files_go() {
    let r = card(CLOUD);
    let before = r.text();
    let ask = r.ask(vec![link_folder("files/inputs")]);
    let plan = r.desk.plan(&ask).unwrap();
    assert_eq!(plan.effects.len(), 1, "{:?}", plan.effects);
    for part in [
        "Files in files/inputs will be sent to",
        "api.anthropic.com",
        "when Scout reads them. They leave this Mac.",
    ] {
        assert!(plan.effects[0].contains(part), "{part}: {:?}", plan.effects);
    }
    assert!(r.desk.set(owner(), ask, None).is_err());
    assert_eq!(r.text(), before);

    r.apply(vec![link_folder("files/inputs")]);
    let c = r.access("scout").card;
    assert_eq!(c.folders[0].id, "inputs");
    assert!(!c.folders[0].write, "linked read only");
    assert_eq!(c.leaves_to, ["api.anthropic.com"]);
    // A second one of the same name gets an id of its own.
    put(&r.root, "other/inputs/a.txt", "x");
    r.apply(vec![link_folder("other/inputs/")]);
    let ids: Vec<String> = r
        .access("scout")
        .card
        .folders
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(ids, ["inputs", "inputs-2"]);
    // On this Mac, nothing is said to leave.
    let r = card("model:\n  account: local-lmstudio\n  model: example-text\n");
    let said = r.effects(vec![link_folder("files/inputs")]);
    assert!(!said[0].contains("leave"), "{said:?}");
}

/// Matrix row 4: writing is confirmed in the words of the ticket; taking it
/// back and unlinking are plain edits that touch no file.
#[test]
fn writing_in_a_folder_is_confirmed_and_unlinking_touches_no_file() {
    // Beside the project: a folder inside one is only read (AD-30).
    let r = card("folders:\n  - id: shared\n    path: ../shared\n");
    put(&r.root, "../shared/sub/b.csv", "x");
    assert_eq!(
        r.effects(vec![folder("shared", true)]),
        ["Scout may create and replace files in ../shared. It never deletes or moves them."]
    );
    r.apply(vec![folder("shared", true)]);
    let a = r.access("scout");
    assert!(a.card.folders[0].write);
    assert!(a.touch.writes.contains(&"Folder ../shared".to_string()));
    for change in [folder("shared", false), unlink("shared")] {
        assert!(r.effects(vec![change.clone()]).is_empty(), "{change:?}");
        r.apply(vec![change]);
    }
    assert!(r.access("scout").card.folders.is_empty());
    assert!(!r.text().contains("folders:"), "{}", r.text());
    assert!(r.root.join("../shared/sub/b.csv").is_file());

    let words = card(LINKED).refused(vec![folder("inputs", true)]);
    assert!(words.contains("is inside the project"), "{words}");
}

/// Matrix row 5: in one list each change lands on its own folder, whichever
/// goes first.
#[test]
fn folder_changes_in_one_list_keep_to_their_folders() {
    let r = card(&format!(
        "{CLOUD}folders:\n  - id: one\n    path: files/inputs\n    include:\n      - \"*.csv\"\n  - id: two\n    path: ../shared\n"
    ));
    put(&r.root, "../shared/a.txt", "x");
    r.apply(vec![
        unlink("one"),
        folder("two", true),
        link_folder("files/more"),
    ]);
    let folders = r.access("scout").card.folders;
    let now: Vec<_> = folders
        .iter()
        .map(|f| (f.id.as_str(), f.path.as_str(), f.write))
        .collect();
    assert_eq!(
        now,
        [("two", "../shared", true), ("more", "files/more", false)]
    );
    let twice = r.refused(vec![folder("two", false), unlink("two")]);
    assert!(twice.contains("twice"), "{twice}");
}

/// The patterns of a folder decide what is counted.
#[test]
fn a_folders_patterns_are_shown_and_counted() {
    let r = card(
        "folders:\n  - id: one\n    path: files/inputs\n    include:\n      - \"**/*.csv\"\n      - \"*.pdf\"\n    exclude:\n      - \"sub/**\"\n",
    );
    let f = r.access("scout").card.folders.remove(0);
    assert_eq!(f.include, ["**/*.csv", "*.pdf"]);
    assert_eq!(f.exclude, ["sub/**"]);
    assert_eq!(f.files, Some(2), "{:?}", f.badges);
}

/// Matrix row 6: the config's own rules judge the path.
#[test]
fn a_folder_that_may_not_be_linked_is_refused() {
    let r = card(LINKED);
    for path in ["~", "~/Library", "/etc", "../up", "", "  "] {
        r.refused(vec![link_folder(path)]);
    }
    let words = r.refused(vec![link_folder("./files/inputs/")]);
    assert!(words.contains("linked already"), "{words}");
    let words = r.refused(vec![link_folder("files/nowhere")]);
    assert!(words.contains("no folder"), "{words}");
    r.refused(vec![folder("other", true)]);
    r.refused(vec![unlink("other")]);
}

/// Matrix rows 7 and 8. A skill gives words, never a tool it asks for: with
/// one there already, neither the grants nor the panel move by a byte.
#[test]
fn a_skill_is_attached_without_the_tool_it_asks_for() {
    let r = card("skills:\n  - plain\n");
    let panel = |r: &Rig| {
        let a = r.access("scout");
        let grants = am_config::load(&r.root).unwrap().snapshot.unwrap().seats()["scout"]
            .grants
            .clone();
        (
            serde_json::to_string(&(&a.touch, &a.groups)).unwrap(),
            grants,
        )
    };
    let (before, text) = (panel(&r), r.text());
    let cards = r.access("scout").card.skills;
    let by = |id: &str| cards.iter().find(|s| s.id == id).unwrap();
    assert_eq!((by("plain").attached, by("plain").references), (true, 1));
    assert!(by("plain").asks.is_empty() && !by("asking").attached);
    assert_eq!(by("asking").description, "Says how to be asking.");
    let ask = &by("asking").asks[0];
    assert_eq!((ask.tool.as_str(), ask.granted), ("read_pdf_url", false));

    assert!(r.effects(vec![skill("asking", true)]).is_empty());
    let entries = r.entries();
    r.apply(vec![skill("asking", true)]);
    assert_eq!(r.entries(), entries + 1);
    assert_eq!(panel(&r), before);
    let changed: Vec<String> = r
        .text()
        .lines()
        .filter(|l| !text.contains(*l))
        .map(str::to_string)
        .collect();
    assert_eq!(changed, ["  - asking"], "skills: only");
    r.apply(vec![skill("asking", false)]);
    assert_eq!(panel(&r), before);
    assert_eq!(r.text(), text);
    r.refused(vec![skill("nothing", true)]);

    // The first skill brings the tool that reads its files, so the writer
    // asks for a person's yes.
    let r = card("");
    let said = r.effects(vec![skill("plain", true)]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("Read skill file"), "{said:?}");
}

/// Matrix row 9.
#[test]
fn a_saved_link_says_whether_its_host_is_allowed() {
    let r = card(SEAT);
    let far = save_link("Far", "https://far.example/page");
    let said = r.effects(vec![far.clone()]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("far.example"), "{said:?}");
    r.apply(vec![far.clone()]);
    r.apply(vec![save_link("Near", "https://site-a.example/x")]);
    let links = r.access("scout").card.links;
    let seen: Vec<_> = links
        .iter()
        .map(|l| (l.title.as_str(), l.host.as_str(), l.allowed))
        .collect();
    assert_eq!(
        seen,
        [
            ("Far", "far.example", false),
            ("Near", "site-a.example", true)
        ]
    );
    assert_eq!(links[0].group.as_deref(), Some("Read first"));
    r.apply(vec![host("far.example", true)]);
    assert!(r.access("scout").card.links[0].allowed);

    // Readers open the web's usual ports alone, so allowing the host would
    // widen the seat and open nothing: the card is told not to offer it.
    let odd = save_link("Odd", "https://odd.example:8443/");
    let said = r.effects(vec![odd.clone()]);
    assert!(!said[0].contains("until you allow"), "{said:?}");
    assert!(said[0].contains("would not change that"), "{said:?}");
    r.apply(vec![odd]);
    let links = r.access("scout").card.links;
    let can: Vec<_> = links.iter().map(|l| l.can_allow).collect();
    assert_eq!(can, [true, true, false]);
    r.apply(vec![SeatChangeDto::RemoveLink {
        url: "https://odd.example:8443/".into(),
    }]);

    assert!(r.refused(vec![far]).contains("saved already"));
    r.refused(vec![save_link("No", "file:///etc/hosts")]);
    r.refused(vec![save_link("No", "https://name:word@far.example/")]);
    r.refused(vec![save_link(" ", "https://far.example/two")]);
    let gone = SeatChangeDto::RemoveLink {
        url: "https://far.example/page".into(),
    };
    assert!(r.effects(vec![gone.clone()]).is_empty());
    r.apply(vec![gone]);
    assert_eq!(r.access("scout").card.links.len(), 1);
}

/// Matrix rows 10 and 11: the copy is the seat's own and only its owner
/// reads it; the same file twice is one copy, another of that name is
/// refused; taking it off the list leaves the copy.
#[test]
fn a_reference_file_is_copied_kept_and_listed() {
    use std::os::unix::fs::PermissionsExt;
    let r = card(SEAT);
    let kept = r
        .desk
        .keep_file(owner(), "scout", "guide one.md", b"Read me.")
        .unwrap();
    assert_eq!((kept.file.as_str(), kept.size), ("guide one.md", 8));
    let copy = r._opened.layout.knowledge("scout").join("guide one.md");
    assert_eq!(std::fs::read(&copy).unwrap(), b"Read me.");
    let mode = std::fs::metadata(&copy).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let entries = r.entries();
    assert!(r.effects(vec![reference("guide one.md", true)]).is_empty());
    r.apply(vec![reference("guide one.md", true)]);
    assert_eq!(r.entries(), entries + 1);
    let listed = r.access("scout").card.references;
    assert_eq!(listed[0].file, "guide one.md");
    assert_eq!(listed[0].size, Some(8));

    r.desk
        .keep_file(owner(), "scout", "guide one.md", b"Read me.")
        .expect("the same bytes");
    let e = r
        .desk
        .keep_file(owner(), "scout", "guide one.md", b"Other.")
        .unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Invalid);
    assert_eq!(std::fs::read(&copy).unwrap(), b"Read me.");

    r.apply(vec![reference("guide one.md", false)]);
    assert!(r.access("scout").card.references.is_empty());
    assert!(copy.is_file(), "the copy stays");
    // One that is not there is not listed.
    let nowhere = r.refused(vec![reference("nowhere.md", true)]);
    // A path is refused in the same words, whether or not it is there.
    std::fs::write(r._opened.layout.knowledge_dir().join("up.md"), "x").unwrap();
    let up = r.refused(vec![reference("../up.md", true)]);
    assert_eq!(up, nowhere.replace("nowhere.md", "../up.md"));
    for name in ["../up.md", "a/b.md", ".hidden", "", "a\\b", "a\nb"] {
        let e = r.desk.keep_file(owner(), "scout", name, b"x").unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Invalid, "{name:?}");
    }
    assert!(r.desk.keep_file(owner(), "nobody", "a.md", b"x").is_err());
    assert!(r.desk.keep_file(owner(), "person", "a.md", b"x").is_err());
    let engine = Actor::System {
        component: "engine".into(),
    };
    assert!(r.desk.keep_file(engine, "scout", "b.md", b"x").is_err());
}

/// The seat's knowledge folder swapped for a link: nothing goes through it.
#[test]
fn a_reference_file_never_goes_through_a_link() {
    let r = card(SEAT);
    let out = r.home.dir.path().join("elsewhere");
    std::fs::create_dir_all(&out).unwrap();
    let top = r._opened.layout.knowledge_dir();
    std::fs::create_dir_all(&top).unwrap();
    std::os::unix::fs::symlink(&out, top.join("scout")).unwrap();
    assert!(r.desk.keep_file(owner(), "scout", "a.md", b"x").is_err());
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
}

/// Matrix row 12: three links are one list in the drop folder; the hosts
/// the seat may not open are named.
#[test]
fn pasted_links_make_one_list_in_the_drop_folder() {
    let r = card(SEAT);
    put(
        &r.root,
        "seats/other.md",
        "---\nschema_version: 2\nname: Other\nrole: Analyst\nteam: core\n---\nWork.\n",
    );
    put(
        &r.root,
        "tables/items.yaml",
        "schema_version: 2\nname: Items\nteam: core\nkey: ref\ncolumns:\n  - id: ref\n    type: text\n    required: true\n",
    );
    for (id, seat) in [("mine", "scout"), ("theirs", "other")] {
        put(
            &r.root,
            &format!("sources/{id}.yaml"),
            &format!(
                "schema_version: 2\nname: {id}\ntype: local-repository\nowner_seat: {seat}\noutput:\n  table: items\n  key: ref\n  mapping:\n    ref: ref\n"
            ),
        );
    }
    let loaded = am_config::load(&r.root).unwrap();
    assert!(loaded.snapshot.is_some(), "{:#?}", loaded.findings);
    let text = "https://site-a.example/one\n\n  https://far.example/two  \nhttps://site-a.example/one\nhttp://near.example/three\n";
    let done = r.desk.paste_links(owner(), "scout", "mine", text).unwrap();
    assert_eq!(done.links, 3, "one is there twice");
    assert_eq!(done.not_allowed, ["far.example", "near.example"]);
    assert!(
        done.file.starts_with("links-") && done.file.ends_with(".txt"),
        "{}",
        done.file
    );
    let folder = r._opened.layout.drop("mine");
    let files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(files, std::slice::from_ref(&done.file));
    assert_eq!(
        std::fs::read_to_string(folder.join(&done.file)).unwrap(),
        "https://site-a.example/one\nhttps://far.example/two\nhttp://near.example/three\n"
    );
    let many: String = (0..51)
        .map(|i| format!("https://site-a.example/{i}\n"))
        .collect();
    for (source, text) in [
        ("theirs", text),
        ("nowhere", text),
        ("../mine", text),
        ("mine", ""),
        ("mine", "not a link"),
        ("mine", "https://site-a.example/x\nfile:///etc/hosts"),
        ("mine", many.as_str()),
    ] {
        let e = r
            .desk
            .paste_links(owner(), "scout", source, text)
            .unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Invalid, "{source}: {}", e.words);
    }
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
}

/// The two new files are in the audit log, by the person, with no content.
#[test]
fn a_kept_file_and_a_pasted_list_are_audited() {
    let r = card(SEAT);
    r.desk
        .keep_file(owner(), "scout", "guide.md", b"CANARY-TEXT")
        .unwrap();
    let mut out = Vec::new();
    r._opened
        .store
        .handle()
        .reader()
        .unwrap()
        .export_audit_jsonl(&mut out)
        .unwrap();
    let log = String::from_utf8(out).unwrap();
    let line = log
        .lines()
        .find(|l| l.contains("knowledge.file-kept"))
        .expect("an entry");
    assert!(line.contains("scout/guide.md"), "{line}");
    assert!(!log.contains("CANARY-TEXT"));
}

// ------------------------------------- a kept file and its entry (story 5.47)

const KEPT: &str = "knowledge.file-kept";
const PASTED: &str = "inbox.links-pasted";

impl Rig {
    fn sql(&self, text: &str) {
        rusqlite::Connection::open(self._opened.layout.state_db())
            .unwrap()
            .execute_batch(text)
            .unwrap();
    }

    /// Every entry of `action` is refused by the database until
    /// `audit_works` is called.
    fn audit_fails(&self, action: &str) {
        self.sql(&format!(
            "CREATE TRIGGER test_no_entry BEFORE INSERT ON audit_log WHEN NEW.action = '{action}' \
             BEGIN SELECT RAISE(ABORT, 'test fault: no entry'); END;"
        ));
    }

    fn audit_works(&self) {
        self.sql("DROP TRIGGER test_no_entry;");
    }

    /// This project's keyed hash of `data`, as an entry has it for a target.
    fn tag(&self, data: &str) -> String {
        let key = am_store::audit_key::AuditKey::open(&self._opened.layout);
        key.unwrap().tag(data)
    }

    /// The hash an entry has for content `text`: keyed, and never that of a
    /// target, which holds no NUL.
    fn keyed(&self, text: &str) -> String {
        self.tag(&format!("content\0{text}"))
    }

    /// Puts an entry of an older version in the log: a plain hash of `text`,
    /// and since story 5.47 (`named`) a keyed one of the target.
    fn old_entry(&self, action: &str, target: &str, text: &str, named: bool) {
        let tag = named.then(|| ("target_hmac_sha256".to_string(), self.tag(target)));
        let old = am_store::WriteCommand::Audit {
            action: action.into(),
            target: target.into(),
            outcome: "ok".into(),
            hash: Some(am_config::sha256_hex(text.as_bytes())),
            args: tag.into_iter().collect(),
        };
        self._opened.store.writer().exec(owner(), old).unwrap();
    }

    /// The target and hash of each entry of `action`, the plain hash for one
    /// of an older version; the chain holds and no entry has any of the
    /// files' text.
    fn audited(&self, action: &str) -> Vec<(String, String)> {
        let reader = self._opened.store.handle().reader().unwrap();
        assert_eq!(reader.verify_audit_chain().unwrap(), None);
        let mut out = Vec::new();
        reader.export_audit_jsonl(&mut out).unwrap();
        let log = String::from_utf8(out).unwrap();
        assert!(!log.contains("CANARY"), "{log}");
        log.lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|e| e["action"] == action)
            .map(|e| {
                assert_eq!(e["actor"], serde_json::to_value(owner()).unwrap());
                let text = |v: &serde_json::Value| v.as_str().unwrap().to_string();
                let args = &e["args"];
                let hash = args.get("content_hmac_sha256").or(args.get("sha256"));
                (text(&e["target"]), text(hash.unwrap()))
            })
            .collect()
    }

    /// The names in the drop folder of the Source `mine`, sorted.
    fn dropped(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self._opened.layout.drop("mine"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

/// A card whose seat owns the drop folder `mine`.
fn card_with_a_drop_folder() -> Rig {
    let r = card(SEAT);
    put(
        &r.root,
        "tables/items.yaml",
        "schema_version: 2\nname: Items\nteam: core\nkey: ref\ncolumns:\n  - id: ref\n    type: text\n    required: true\n",
    );
    put(
        &r.root,
        "sources/mine.yaml",
        "schema_version: 2\nname: mine\ntype: local-repository\nowner_seat: scout\noutput:\n  table: items\n  key: ref\n  mapping:\n    ref: ref\n",
    );
    r
}

/// DR-574: the copy is there and its entry is not. Adding the file again is
/// OK only once the entry is written; each try before that is refused.
#[test]
fn a_kept_file_without_its_entry_gets_it_on_the_next_try() {
    let r = card(SEAT);
    let text = b"CANARY-TEXT";
    let copy = r._opened.layout.knowledge("scout").join("guide.md");
    let add = || r.desk.keep_file(owner(), "scout", "guide.md", text);

    r.audit_fails(KEPT);
    for attempt in 1..=3 {
        let e = add().expect_err("no entry, no OK");
        assert_eq!(e.kind, EditRefusalKind::Failed, "try {attempt}");
        assert!(e.words.contains("audit log"), "{}", e.words);
        assert_eq!(std::fs::read(&copy).unwrap(), text, "try {attempt}");
        assert!(r.audited(KEPT).is_empty());
    }
    r.audit_works();

    // Another file of that name is refused, and is not what gets the entry.
    let other = r.desk.keep_file(owner(), "scout", "guide.md", b"Other.");
    assert_eq!(other.unwrap_err().kind, EditRefusalKind::Invalid);
    assert!(r.audited(KEPT).is_empty());

    let entry = [("scout/guide.md".to_string(), r.keyed("CANARY-TEXT"))];
    for _ in 0..2 {
        assert_eq!(add().expect("the entry is written").size, 11);
        assert_eq!(r.audited(KEPT), entry);
    }
    assert_eq!(std::fs::read(&copy).unwrap(), text);
}

/// An entry counts for its own seat, name and content alone.
#[test]
fn another_files_entry_does_not_stand_in_for_a_missing_one() {
    let r = card(SEAT);
    let add = |name: &str, text: &[u8]| r.desk.keep_file(owner(), "scout", name, text);
    add("one.md", b"Same.").unwrap();
    r.audit_fails(KEPT);
    add("two.md", b"Same.").unwrap_err();
    r.audit_works();
    add("two.md", b"Same.").unwrap();
    // The name's entry is there, for what the copy held before.
    std::fs::write(
        r._opened.layout.knowledge("scout").join("one.md"),
        "Changed.",
    )
    .unwrap();
    add("one.md", b"Changed.").unwrap();
    let hash = |text: &str| r.keyed(text);
    assert_eq!(
        r.audited(KEPT),
        [
            ("scout/one.md".to_string(), hash("Same.")),
            ("scout/two.md".to_string(), hash("Same.")),
            ("scout/one.md".to_string(), hash("Changed.")),
        ]
    );
}

/// Owner, 2026-12-31: an entry names its file by a keyed hash under the
/// project's own key, never by a plain one. The key is owner-only and in no
/// entry, export or database file.
#[test]
fn an_entry_has_a_keyed_hash_of_its_target_and_never_the_key() {
    let tags = |r: &Rig| -> Vec<String> {
        r.desk
            .keep_file(owner(), "scout", "guide.md", b"Read me.")
            .unwrap();
        let text = "https://site-a.example/one\n";
        let list = r.desk.paste_links(owner(), "scout", "mine", text).unwrap();
        let layout = &r._opened.layout;
        let key = std::fs::read(layout.audit_target_key()).unwrap();
        let meta = std::fs::metadata(layout.audit_target_key()).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
        assert_eq!((key.len(), mode & 0o777), (32, 0o600));

        let mut out = Vec::new();
        let reader = r._opened.store.handle().reader().unwrap();
        reader.export_audit_jsonl(&mut out).unwrap();
        let log = String::from_utf8(out.clone()).unwrap();
        let mut places = vec![out];
        for file in std::fs::read_dir(layout.dir()).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with("state.db") {
                places.push(std::fs::read(&path).unwrap());
            }
        }
        assert!(places.len() > 1, "the database was looked at");
        let hex = hex::encode(&key);
        for bytes in &places {
            assert!(!bytes.windows(32).any(|w| w == key), "the key itself");
            assert!(!bytes.windows(64).any(|w| w == hex.as_bytes()), "its hex");
        }
        let targets = ["scout/guide.md".to_string(), format!("mine/{}", list.file)];
        for target in &targets {
            let plain = am_config::sha256_hex(target.as_bytes());
            assert!(!log.contains(&plain), "a plain hash of {target}");
        }
        assert!(!log.contains("target_sha256"), "{log}");
        log.lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|e| e["action"] == KEPT || e["action"] == PASTED)
            .map(|e| e["args"]["target_hmac_sha256"].as_str().unwrap().into())
            .collect()
    };
    let (one, two) = (card_with_a_drop_folder(), card_with_a_drop_folder());
    let (a, b) = (tags(&one), tags(&two));
    assert_eq!((a.len(), b.len()), (2, 2));
    assert_ne!(a[0], b[0], "one file, two projects, two keys");
    assert_eq!(a[0].len(), 64);
}

/// In one project a name has one keyed hash, in every entry it gets, and
/// another name has another.
#[test]
fn the_same_file_has_the_same_keyed_hash_again() {
    let r = card(SEAT);
    let layout = &r._opened.layout;
    let add = |name: &str| {
        r.desk
            .keep_file(owner(), "scout", name, b"Read me.")
            .unwrap()
    };
    let tag = |name: &str| {
        let reader = r._opened.store.handle().reader().unwrap();
        let args = reader.audit_args(KEPT, &format!("scout/{name}")).unwrap();
        args.last().unwrap()["target_hmac_sha256"].clone()
    };
    add("one.md");
    let first = tag("one.md");
    std::fs::write(layout.knowledge("scout").join("one.md"), "Other.").unwrap();
    r.desk
        .keep_file(owner(), "scout", "one.md", b"Other.")
        .unwrap();
    assert_eq!(r.audited(KEPT).len(), 2);
    assert_eq!(tag("one.md"), first);
    add("two.md");
    assert_ne!(tag("two.md"), first);
}

/// An entry of the version before the keyed hash still counts for its file,
/// and stays as it is.
#[test]
fn an_entry_from_before_the_keyed_hash_still_counts() {
    let r = card(SEAT);
    let folder = r._opened.layout.knowledge("scout");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("guide.md"), "Read me.").unwrap();
    r.old_entry(KEPT, "scout/guide.md", "Read me.", false);
    r.desk
        .keep_file(owner(), "scout", "guide.md", b"Read me.")
        .unwrap();
    assert_eq!(r.audited(KEPT).len(), 1);
    let reader = r._opened.store.handle().reader().unwrap();
    let args = reader.audit_args(KEPT, "scout/guide.md").unwrap();
    assert!(!args[0].contains_key("target_hmac_sha256"), "{args:?}");
}

/// Story 5.53 (DR-598): a pasted list can hold tokens, so a plain hash of
/// what was kept is nowhere: not in the log, its export, the database's
/// files or the app's log. The keyed one is another in another project, and
/// the key is in none of these places.
#[test]
fn no_plain_hash_of_the_content_is_kept_anywhere() {
    let file = "Read me.";
    let list = "https://site-a.example/one?token=c25unit-CANARY-0123\n";
    let hashes = || -> Vec<String> {
        let r = card_with_a_drop_folder();
        let layout = &r._opened.layout;
        let logger = am_app::logging::Logger::new(Box::new(std::io::sink()));
        logger.open_file(layout).unwrap();
        let _default = tracing::subscriber::set_default(logger.clone());
        tracing::info!("the log is open");
        let add = |text: &str| {
            let text = text.as_bytes();
            r.desk.keep_file(owner(), "scout", "guide.md", text)
        };
        let paste = || r.desk.paste_links(owner(), "scout", "mine", list);
        // The failed tries are what the app's log speaks of.
        for action in [KEPT, PASTED] {
            r.audit_fails(action);
            assert_eq!(add(file).is_err(), action == KEPT);
            assert_eq!(paste().is_err(), action == PASTED);
            r.audit_works();
        }
        add(file).unwrap();
        paste().unwrap();
        add("Other.").unwrap_err();

        let reader = r._opened.store.handle().reader().unwrap();
        let mut export = Vec::new();
        reader.export_audit_jsonl(&mut export).unwrap();
        am_store::verify_jsonl(export.as_slice()).unwrap();
        let mut places = vec![("the export".to_string(), export)];
        let app_log = am_app::logging::LOG_FILE;
        let mut dirs = vec![layout.dir().to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    dirs.push(path);
                } else if name.starts_with("state.db") || name.starts_with(app_log) {
                    places.push((name, std::fs::read(&path).unwrap()));
                }
            }
        }
        for name in ["state.db", app_log] {
            assert!(places.iter().any(|p| p.0 == name), "{name} was looked at");
        }
        let logged = places.iter().find(|p| p.0 == app_log).unwrap();
        let logged = String::from_utf8_lossy(&logged.1).into_owned();
        assert!(logged.contains("could not be written"), "{logged}");

        let key = std::fs::read(layout.audit_target_key()).unwrap();
        let mut secret = vec![
            ("the key", key.clone()),
            ("its hex", hex::encode(key).into()),
        ];
        for text in [file, list, "Other."] {
            let plain = am_config::sha256_hex(text.as_bytes());
            secret.push(("a plain hash", hex::decode(&plain).unwrap()));
            secret.push(("a plain hash in hex", plain.into_bytes()));
        }
        for (place, bytes) in &places {
            for (what, never) in &secret {
                let there = bytes.windows(never.len()).any(|w| w == never);
                assert!(!there, "{what} in {place}");
            }
        }
        let (kept, pasted) = (r.audited(KEPT), r.audited(PASTED));
        assert_eq!((kept.len(), pasted.len()), (1, 2));
        assert_eq!(kept[0].1, r.keyed(file));
        assert!(pasted.iter().all(|e| e.1 == r.keyed(list)), "{pasted:?}");
        vec![kept[0].1.clone(), pasted[0].1.clone()]
    };
    let (a, b) = (hashes(), hashes());
    assert_ne!(a[0], b[0], "one file, two projects, two keys");
    assert_ne!(a[1], b[1], "one list, two projects, two keys");
}

/// Story 5.53, its review: a file that holds just its own target's words has
/// two different hashes in its entry, and the target's is as 5.47 wrote it.
#[test]
fn a_files_content_never_has_the_hash_of_a_target() {
    let r = card(SEAT);
    let target = "scout/guide.md";
    r.desk
        .keep_file(owner(), "scout", "guide.md", target.as_bytes())
        .unwrap();
    let reader = r._opened.store.handle().reader().unwrap();
    let args = reader.audit_args(KEPT, target).unwrap().remove(0);
    assert_eq!(args["target_hmac_sha256"], r.tag(target));
    assert_ne!(args["content_hmac_sha256"], args["target_hmac_sha256"]);
}

/// Story 5.53: an entry of either older version, with a plain hash of the
/// content, still counts for that content and no other, and stays as it is.
#[test]
fn an_entry_with_a_plain_hash_still_counts_for_its_content() {
    for named in [false, true] {
        let r = card_with_a_drop_folder();
        let folder = r._opened.layout.knowledge("scout");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("guide.md"), "Read me.").unwrap();
        r.old_entry(KEPT, "scout/guide.md", "Read me.", named);
        let list = "https://site-a.example/one\n";
        let first = "links-20260101T000000000Z.txt";
        let drop = r._opened.layout.drop("mine");
        std::fs::create_dir_all(&drop).unwrap();
        std::fs::write(drop.join(first), list).unwrap();
        r.old_entry(PASTED, &format!("mine/{first}"), list, named);

        let add = |text: &[u8]| r.desk.keep_file(owner(), "scout", "guide.md", text);
        let plain = |text: &str| am_config::sha256_hex(text.as_bytes());
        let old = ("scout/guide.md".to_string(), plain("Read me."));
        for _ in 0..2 {
            add(b"Read me.").unwrap();
            assert_eq!(r.audited(KEPT), std::slice::from_ref(&old), "{named}");
        }
        // Its list has its entry, so the same links pasted again are a new
        // list, and the old one gets no second entry.
        let second = r.desk.paste_links(owner(), "scout", "mine", list).unwrap();
        assert_eq!(
            r.audited(PASTED),
            [
                (format!("mine/{first}"), plain(list)),
                (format!("mine/{}", second.file), r.keyed(list)),
            ],
            "{named}"
        );
        // Other content under that name is not what the old entry is for.
        std::fs::write(folder.join("guide.md"), "Changed.").unwrap();
        for _ in 0..2 {
            add(b"Changed.").unwrap();
            let new = ("scout/guide.md".to_string(), r.keyed("Changed."));
            assert_eq!(r.audited(KEPT), [old.clone(), new], "{named}");
        }
    }
}

/// A key that cannot be used is not an OK, and is not replaced.
#[test]
fn a_key_that_cannot_be_used_is_not_an_ok() {
    let r = card_with_a_drop_folder();
    let key = r._opened.layout.audit_target_key();
    let add = || r.desk.keep_file(owner(), "scout", "guide.md", b"Read me.");
    let paste = || {
        let text = "https://site-a.example/one\n";
        r.desk.paste_links(owner(), "scout", "mine", text)
    };
    std::fs::write(&key, "cut").unwrap();
    for _ in 0..2 {
        assert_eq!(add().unwrap_err().kind, EditRefusalKind::Failed);
        assert_eq!(paste().unwrap_err().kind, EditRefusalKind::Failed);
    }
    assert_eq!(std::fs::read(&key).unwrap(), b"cut");
    assert_eq!(r.dropped().len(), 1, "no second list");
    assert!(r.audited(KEPT).is_empty() && r.audited(PASTED).is_empty());
    std::fs::remove_file(&key).unwrap();
    add().unwrap();
    paste().unwrap();
    assert_eq!((r.audited(KEPT).len(), r.audited(PASTED).len()), (1, 1));

    // One that others can read: the person is told what to do about it.
    let mode = |m| {
        let to = std::os::unix::fs::PermissionsExt::from_mode(m);
        std::fs::set_permissions(&key, to).unwrap();
    };
    mode(0o644);
    let words = add().unwrap_err().words;
    assert!(words.contains("chmod 600"), "{words}");
    assert!(words.contains(&key.display().to_string()), "{words}");
    mode(0o600);
    add().unwrap();
}

/// The log keeps a key-shaped name redacted, and the entry is still found.
#[test]
fn a_file_whose_name_is_redacted_in_the_log_has_one_entry() {
    let r = card(SEAT);
    let name = ["sk-ant-", "api03-c25unitA-0123456789.md"].concat();
    for _ in 0..2 {
        r.desk
            .keep_file(owner(), "scout", &name, b"Read me.")
            .unwrap();
    }
    let entries = r.audited(KEPT);
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].0.contains("[redacted]"), "{entries:?}");
}

/// Review round 1: two names that look the same in the log are two files,
/// and the entry of one does not count for the other.
#[test]
fn a_redacted_names_entry_does_not_stand_in_for_another() {
    let r = card(SEAT);
    let name = |n: &str| ["sk-ant-", "api03-c25unit", n, "-0123456789.md"].concat();
    let add = |n: &str| r.desk.keep_file(owner(), "scout", &name(n), b"Same.");
    add("A").unwrap();
    r.audit_fails(KEPT);
    for _ in 0..2 {
        assert_eq!(add("B").unwrap_err().kind, EditRefusalKind::Failed);
    }
    r.audit_works();
    for n in ["B", "B", "A"] {
        add(n).unwrap();
        assert_eq!(r.audited(KEPT).len(), 2, "{n}");
    }
}

/// A name that the log redacts only from now on still has its entry.
#[test]
fn a_name_that_is_redacted_later_keeps_its_one_entry() {
    let r = card(SEAT);
    let secret = "c25unit-registered-after-the-entry";
    let add = || {
        r.desk
            .keep_file(owner(), "scout", &format!("{secret}.md"), b"Read me.")
            .unwrap()
    };
    add();
    am_domain::redaction::register(secret);
    add();
    assert_eq!(r.audited(KEPT).len(), 1);
}

/// Review round 1: where the disk takes `GUIDE.md` for `guide.md`, the entry
/// is that of the file that is there, by its own name.
#[test]
fn a_name_in_other_letters_gets_the_entry_of_the_file_that_is_there() {
    let r = card(SEAT);
    let add = |name: &str| r.desk.keep_file(owner(), "scout", name, b"Read me.");
    r.audit_fails(KEPT);
    add("guide.md").unwrap_err();
    r.audit_works();
    let folder = r._opened.layout.knowledge("scout");
    if !folder.join("GUIDE.md").exists() {
        return; // A disk that tells the two apart keeps two files.
    }
    for name in ["GUIDE.md", "guide.md", "Guide.md"] {
        assert_eq!(add(name).unwrap().file, "guide.md");
        let targets: Vec<_> = r.audited(KEPT).into_iter().map(|e| e.0).collect();
        assert_eq!(targets, ["scout/guide.md"], "{name}");
    }
}

/// A log that cannot be read says nothing about the entry: refused.
#[test]
fn a_log_that_cannot_be_read_is_not_an_ok() {
    let r = card_with_a_drop_folder();
    let add = || r.desk.keep_file(owner(), "scout", "guide.md", b"Read me.");
    let paste = || {
        let text = "https://site-a.example/one\n";
        r.desk.paste_links(owner(), "scout", "mine", text)
    };
    add().unwrap();
    paste().unwrap();
    r.sql("ALTER TABLE audit_log RENAME TO test_log_away;");
    assert_eq!(add().unwrap_err().kind, EditRefusalKind::Failed);
    assert_eq!(paste().unwrap_err().kind, EditRefusalKind::Failed);
    r.sql("ALTER TABLE test_log_away RENAME TO audit_log;");
    assert_eq!(r.dropped().len(), 1, "no second list");
    add().unwrap();
    assert_eq!(r.audited(KEPT).len(), 1);
}

/// The same file added many times at once is one copy with one entry.
#[test]
fn a_file_added_twice_at_once_has_one_entry() {
    let r = card(SEAT);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                r.desk
                    .keep_file(owner(), "scout", "guide.md", b"Read me.")
                    .unwrap_or_else(|e| panic!("{}", e.words));
            });
        }
    });
    assert_eq!(r.audited(KEPT).len(), 1);
}

/// The same gap for pasted links: the next try gives the list that is there
/// its entry, and makes no second list.
#[test]
fn a_pasted_list_without_its_entry_gets_it_on_the_next_try() {
    let r = card_with_a_drop_folder();
    let text = "https://site-a.example/CANARY\n";
    let paste = || r.desk.paste_links(owner(), "scout", "mine", text);

    r.audit_fails(PASTED);
    for attempt in 1..=3 {
        let e = paste().expect_err("no entry, no OK");
        assert_eq!(e.kind, EditRefusalKind::Failed, "try {attempt}");
        assert_eq!(r.dropped().len(), 1, "one list, try {attempt}");
        assert!(r.audited(PASTED).is_empty());
    }
    r.audit_works();
    let first = r.dropped().remove(0);

    let done = paste().expect("the entry is written");
    assert_eq!((done.file.as_str(), done.links), (first.as_str(), 1));
    assert_eq!(r.dropped(), std::slice::from_ref(&first));
    let hash = r.keyed(text);
    assert_eq!(r.audited(PASTED), [(format!("mine/{first}"), hash.clone())]);
    let folder = r._opened.layout.drop("mine");
    assert_eq!(std::fs::read_to_string(folder.join(&first)).unwrap(), text);

    // Its entry is there, so the same links pasted again are a new list.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let second = paste().unwrap().file;
    assert_ne!(second, first);
    assert_eq!(
        r.audited(PASTED),
        [
            (format!("mine/{first}"), hash.clone()),
            (format!("mine/{second}"), hash)
        ]
    );
}

/// Only a list this app names, with these links in it, is given an entry:
/// not a link to one, not a person's own file, not another list.
#[test]
fn a_paste_gives_no_entry_to_what_is_not_its_list() {
    let r = card_with_a_drop_folder();
    let text = "https://site-a.example/one\n";
    let folder = r._opened.layout.drop("mine");
    std::fs::create_dir_all(&folder).unwrap();
    let outside = r.home.dir.path().join("outside.txt");
    std::fs::write(&outside, text).unwrap();
    std::os::unix::fs::symlink(&outside, folder.join("links-20260101T000000000Z.txt")).unwrap();
    std::fs::write(folder.join("links-of-mine.txt"), text).unwrap();
    std::fs::write(
        folder.join("links-20260102T000000000Z.txt"),
        "https://site-a.example/two\n",
    )
    .unwrap();
    let done = r.desk.paste_links(owner(), "scout", "mine", text).unwrap();
    assert_eq!(r.dropped().len(), 4);
    let entries = r.audited(PASTED);
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].0, format!("mine/{}", done.file));
}

/// Two lists of an older version without their entries both get one, and the
/// first is named. Review round 1: one that cannot be read is not passed over.
#[test]
fn every_list_of_the_same_links_gets_its_entry() {
    use std::os::unix::fs::PermissionsExt;
    let r = card_with_a_drop_folder();
    let text = "https://site-a.example/one\n";
    let paste = || r.desk.paste_links(owner(), "scout", "mine", text);
    let folder = r._opened.layout.drop("mine");
    std::fs::create_dir_all(&folder).unwrap();
    let names = [
        "links-20260101T000000000Z.txt",
        "links-20260102T000000000Z.txt",
    ];
    for name in names {
        std::fs::write(folder.join(name), text).unwrap();
    }
    let mode = |m| {
        let to = std::fs::Permissions::from_mode(m);
        std::fs::set_permissions(folder.join(names[0]), to).unwrap();
    };
    mode(0o000);
    let e = paste().unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Failed, "{}", e.words);
    assert!(e.words.contains(names[0]), "{}", e.words);
    assert_eq!(r.dropped(), names);
    assert!(r.audited(PASTED).is_empty());
    mode(0o600);
    assert_eq!(paste().unwrap().file, names[0]);
    assert_eq!(r.dropped(), names);
    let targets: Vec<_> = r.audited(PASTED).into_iter().map(|e| e.0).collect();
    assert_eq!(targets, names.map(|n| format!("mine/{n}")));
}

/// The card says when the budget is still the role template's.
#[test]
fn a_budget_as_the_role_brings_it_is_said_to_be_so() {
    let r = project("budget:\n  per_run: 30\n  per_week: 120\n");
    assert!(r.access("scout").card.budget_is_template);
    r.apply(vec![cap("per_run", Some(20 * UNIT))]);
    assert!(!r.access("scout").card.budget_is_template);
}

/// With an Account the search words' host is said first.
#[test]
fn a_search_accounts_host_comes_first() {
    let r = project(SEAT);
    std::fs::create_dir_all(r.home.places.user.accounts_file().parent().unwrap()).unwrap();
    std::fs::write(
        r.home.places.user.accounts_file(),
        "schema_version: 2\naccounts:\n  - id: finder\n    provider: tavily\n    name: Finder\n    base_url: https://search.example/v1\n    secret_ref: finder\n",
    )
    .unwrap();
    let said = r.effects(vec![SeatChangeDto::Capability {
        capability: "web_search".into(),
        on: true,
        provider: Some("finder".into()),
    }]);
    assert!(
        said[0].starts_with("Scout may send search queries to search.example."),
        "{said:?}"
    );
}

/// What the sheet never sends is refused before a write: an unknown
/// capability, tool or cap, a bad host, a negative cap, nothing at all, the
/// same thing twice; and a stale hash is `Changed`.
#[test]
fn a_change_that_is_not_one_is_refused() {
    let r = project(SEAT);
    let before = r.text();
    for changes in [
        vec![],
        vec![capability("everything", true)],
        vec![SeatChangeDto::Capability {
            capability: "tables".into(),
            on: true,
            provider: Some("tavily".into()),
        }],
        vec![tool("notes/unknown", true)],
        vec![tool("read_website", true)],
        vec![host("https://site-c.example/x", true)],
        vec![cap("per_day", Some(UNIT))],
        vec![cap("per_run", Some(-1))],
        vec![cap("per_run", Some(UNIT)), cap("per_run", Some(99 * UNIT))],
    ] {
        let e = r.desk.plan(&r.ask(changes.clone())).unwrap_err();
        assert_eq!(e.kind, EditRefusalKind::Invalid, "{changes:?}: {}", e.words);
    }
    let same = r.desk.plan(&r.ask(vec![cap("per_run", Some(10 * UNIT))]));
    assert_eq!(same.unwrap_err().kind, EditRefusalKind::NoChange);
    let mut stale = r.ask(vec![cap("per_run", Some(UNIT))]);
    stale.before_sha256 = "0".repeat(64);
    let e = r.desk.plan(&stale).unwrap_err();
    assert_eq!(e.kind, EditRefusalKind::Changed, "{}", e.words);
    assert_eq!(r.text(), before);
}
