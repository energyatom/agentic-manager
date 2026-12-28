//! Story 5.33 (AD-7, AD-10): `migration_listing` gives the state of every
//! older config file as data, so the page chooses its own words: the offers
//! with typed notes, the files that wait for a fix and why, and the files
//! with no step path. Written before it exists.
#![forbid(unsafe_code)]

mod common;

use am_config::{BlockedWhy, MigrationNote, migration_listing};
use common::{copy_of, edit, write};

const CANARY: &str = "sk-ant-api03-canaryCANARYcanaryCANARYcanaryCANARYcanary";

#[test]
fn the_offers_carry_typed_notes_and_the_hash_of_every_file_they_read() {
    let dir = copy_of("hosts-v1");
    let listing = migration_listing(dir.path()).unwrap();
    assert!(listing.waits());
    assert!(listing.blocked.is_empty() && listing.no_path.is_empty());
    let said = |file: &str| {
        &listing
            .offers
            .iter()
            .find(|o| o.file == file)
            .unwrap_or_else(|| panic!("no offer for {file}"))
            .said
    };
    assert_eq!(
        said("seats/searcher.md"),
        &[MigrationNote::Gains {
            hosts: vec!["docs.example.org".into()]
        }]
    );
    assert!(said("seats/quiet.md").is_empty());
    assert!(matches!(
        said("tools.yaml").as_slice(),
        [MigrationNote::Dropped { entry, .. }] if entry == "10.1.2.3"
    ));
    assert_eq!(listing.inputs, listing.offers[0].inputs);
    assert_eq!(listing.inputs.len(), listing.offers.len());
}

#[test]
fn hosts_that_reach_no_seat_are_said_on_tools_yaml() {
    let dir = copy_of("hosts-v1");
    std::fs::remove_file(dir.path().join("sources/notes.yaml")).unwrap();
    edit(dir.path(), "seats/searcher.md", "on: true", "on: false");
    let listing = migration_listing(dir.path()).unwrap();
    let tools = listing
        .offers
        .iter()
        .find(|o| o.file == "tools.yaml")
        .unwrap();
    assert!(tools.said.contains(&MigrationNote::ReachedNoSeat {
        hosts: vec!["docs.example.org".into()]
    }));
}

/// Review round 1: `tools.yaml` advises a host by hand only for a seat that
/// this app cannot give it to and that lacks it.
#[test]
fn a_seat_that_holds_the_hosts_or_waits_for_a_fix_is_no_note_on_tools_yaml() {
    let not_stepped = |root: &std::path::Path| -> Vec<(String, Vec<String>)> {
        migration_listing(root)
            .unwrap()
            .offers
            .into_iter()
            .find(|o| o.file == "tools.yaml")
            .unwrap()
            .said
            .into_iter()
            .filter_map(|n| match n {
                MigrationNote::SeatNotStepped { seat, hosts } => Some((seat, hosts)),
                _ => None,
            })
            .collect()
    };

    // An accept that was cut before tools.yaml: every seat has its hosts.
    let cut = copy_of("hosts-v1");
    for o in migration_listing(cut.path()).unwrap().offers {
        if o.file.starts_with("seats/") {
            std::fs::write(cut.path().join(&o.file), &o.after).unwrap();
        }
    }
    assert_eq!(not_stepped(cut.path()), []);

    // Taken out by hand since, the host is named.
    edit(
        cut.path(),
        "seats/searcher.md",
        "- docs.example.org",
        "- other.example.org",
    );
    assert_eq!(
        not_stepped(cut.path()),
        [("searcher".into(), vec!["docs.example.org".into()])]
    );

    // A seat that waits for a fix gets its hosts from the update after it.
    let waits = copy_of("hosts-v1");
    let key = format!("Use {CANARY}.\n");
    let seat = std::fs::read_to_string(waits.path().join("seats/searcher.md")).unwrap();
    write(waits.path(), "seats/searcher.md", &(seat + &key));
    assert_eq!(not_stepped(waits.path()), []);
}

#[test]
fn each_blocked_file_says_why_as_data_and_never_its_content() {
    let dir = copy_of("hosts-v1");
    let root = dir.path();
    edit(
        root,
        "seats/searcher.md",
        "team: core\n",
        "team: core\nallowed_hosts: docs.example.org\n",
    );
    edit(
        root,
        "seats/quiet.md",
        "Write from",
        &format!("Use {CANARY}. Write from"),
    );
    let real = root.join("elsewhere.yaml");
    std::fs::rename(root.join("company.yaml"), &real).unwrap();
    std::os::unix::fs::symlink(&real, root.join("company.yaml")).unwrap();

    let listing = migration_listing(root).unwrap();

    let why = |file: &str| {
        &listing
            .blocked
            .iter()
            .find(|b| b.file == file)
            .unwrap_or_else(|| panic!("{file} is not blocked: {listing:?}"))
            .why
    };
    assert_eq!(why("seats/quiet.md"), &BlockedWhy::Secret);
    assert_eq!(
        why("company.yaml"),
        &BlockedWhy::Link {
            link: "company.yaml".into()
        }
    );
    assert!(matches!(
        why("seats/searcher.md"),
        BlockedWhy::HostsNotAList { .. }
    ));
    assert!(!format!("{listing:?}").contains(CANARY));
}

#[test]
fn a_file_with_no_step_path_is_listed_apart_and_a_current_project_waits_for_nothing() {
    let dir = copy_of("hosts-v1");
    write(
        dir.path(),
        "workflows/old.yaml",
        "schema_version: -1\nname: Old\nteam: core\nsteps: []\n",
    );
    let listing = migration_listing(dir.path()).unwrap();
    assert_eq!(listing.no_path.len(), 1);
    assert_eq!(listing.no_path[0].file, "workflows/old.yaml");
    assert_eq!(listing.no_path[0].from, -1);
    assert!(
        listing
            .offers
            .iter()
            .all(|o| o.file != "workflows/old.yaml")
    );

    let current = copy_of("valid");
    assert!(!migration_listing(current.path()).unwrap().waits());
}
