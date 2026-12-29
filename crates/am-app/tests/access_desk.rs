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
