//! Story 5.10 (DR-545; owner, 2026-12-30; AD-15, AD-16): the one way the
//! config writer deletes a seat file. Only a person removes one (or undoes
//! its create), only while the file is as it was, and History keeps its
//! bytes; an Undo of the removal puts them back, confirmed when that widens.
//! Written before the removal exists.
#![forbid(unsafe_code)]

mod common;

use std::path::Path;
use std::sync::Arc;

use am_config::{ConfigWriter, FailPoint, NewSeat, NewSeatModel, WriteError, sha256_hex};
use am_domain::widening::WideningConsent;
use am_domain::{Actor, ConfigHistory, HistoryKind};
use am_testkit::InMemoryConfigHistory;
use common::{copy_of, write};

/// A seat nothing names, which may search the web.
const SPARE: &str = "seats/spare.md";
/// Where a removal holds the file while it is compared a last time.
const ASIDE: &str = "seats/.spare.md.am-removing";
const SPARE_TEXT: &str = "---\nschema_version: 2\nname: Spare\nrole: Analyst\nteam: core\ncapabilities:\n  web_search:\n    on: true\n    provider: builtin\n---\nWait for work.\n";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn open(root: &Path) -> (ConfigWriter, Arc<InMemoryConfigHistory>) {
    let h = Arc::new(InMemoryConfigHistory::default());
    (ConfigWriter::open(root, h.clone()).unwrap(), h)
}

fn sha(root: &Path, file: &str) -> String {
    sha256_hex(&std::fs::read(root.join(file)).unwrap())
}

fn with_spare() -> tempfile::TempDir {
    let p = copy_of("valid");
    write(p.path(), SPARE, SPARE_TEXT);
    p
}

fn new_seat(id: &str) -> NewSeat {
    NewSeat {
        role: "writer".into(),
        id: id.into(),
        name: "Fresh".into(),
        team: "core".into(),
        reports_to: Some("alpha".into()),
        model: NewSeatModel::CompanyDefault,
    }
}

#[test]
fn a_person_removes_an_unused_seat_and_history_keeps_its_bytes() {
    let p = with_spare();
    let (w, h) = open(p.path());
    let e = w
        .remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
        .unwrap();
    assert!(!p.path().join(SPARE).exists());
    assert_eq!(e.kind, HistoryKind::Removal);
    assert_eq!(e.before, SPARE_TEXT.as_bytes());
    assert!(e.after.is_empty());
    assert_eq!(h.entries(None).unwrap(), vec![e]);
    assert!(h.pending_intents().unwrap().is_empty());
}

#[test]
fn only_a_person_removes_a_seat_or_undoes_its_create() {
    let p = with_spare();
    let (w, h) = open(p.path());
    let made = w.create_seat(owner(), &new_seat("fresh"), None).unwrap();
    for by in [
        Actor::System {
            component: "scheduler".into(),
        },
        Actor::Import {
            source: "folder".into(),
        },
    ] {
        let err = w
            .remove_seat(by.clone(), SPARE, &sha(p.path(), SPARE), None)
            .unwrap_err();
        assert!(matches!(err, WriteError::AgentWrite { .. }), "{err}");
        let err = w.undo(by, &made.id).unwrap_err();
        assert!(matches!(err, WriteError::AgentWrite { .. }), "{err}");
    }
    assert!(p.path().join(SPARE).exists());
    assert!(p.path().join("seats/fresh.md").exists());
    assert_eq!(h.entries(None).unwrap().len(), 1);
}

#[test]
fn a_seat_file_changed_since_is_never_deleted() {
    let p = with_spare();
    let (w, _) = open(p.path());
    let read = sha(p.path(), SPARE);
    let theirs = SPARE_TEXT.replace("Wait for work.", "My own words.");
    write(p.path(), SPARE, &theirs);
    let err = w.remove_seat(owner(), SPARE, &read, None).unwrap_err();
    assert!(matches!(err, WriteError::ChangedOnDisk { .. }), "{err}");
    assert_eq!(
        std::fs::read_to_string(p.path().join(SPARE)).unwrap(),
        theirs
    );

    let made = w.create_seat(owner(), &new_seat("fresh"), None).unwrap();
    let fresh = p.path().join("seats/fresh.md");
    let mine = std::fs::read_to_string(&fresh).unwrap() + "More.\n";
    std::fs::write(&fresh, &mine).unwrap();
    let err = w.undo(owner(), &made.id).unwrap_err();
    assert!(matches!(err, WriteError::ChangedSince { .. }), "{err}");
    assert_eq!(std::fs::read_to_string(&fresh).unwrap(), mine);
}

/// Saved between the checks and the unlink: still kept.
#[test]
fn a_save_while_the_removal_runs_is_kept() {
    let p = with_spare();
    let (w, h) = open(p.path());
    let read = sha(p.path(), SPARE);
    let path = p.path().join(SPARE);
    let theirs = SPARE_TEXT.replace("Wait for work.", "My own words.");
    let (at, text) = (path.clone(), theirs.clone());
    w.after_classify(Some(Arc::new(move || std::fs::write(&at, &text).unwrap())));
    let err = w.remove_seat(owner(), SPARE, &read, None).unwrap_err();
    assert!(matches!(err, WriteError::ChangedOnDisk { .. }), "{err}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    assert!(h.entries(None).unwrap().is_empty());
    assert!(h.pending_intents().unwrap().is_empty());
}

/// Saved after the last read, right before the file goes: kept too.
#[test]
fn a_save_after_the_last_check_is_put_back() {
    let p = with_spare();
    let (w, h) = open(p.path());
    let path = p.path().join(SPARE);
    let theirs = SPARE_TEXT.replace("Wait for work.", "My own words.");
    let (at, text) = (path.clone(), theirs.clone());
    w.before_removal(Some(Arc::new(move || std::fs::write(&at, &text).unwrap())));
    let err = w
        .remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
        .unwrap_err();
    assert!(matches!(err, WriteError::ChangedOnDisk { .. }), "{err}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    assert!(h.entries(None).unwrap().is_empty());
    assert!(h.pending_intents().unwrap().is_empty());
    assert!(!p.path().join(ASIDE).exists());

    // As it now stands it goes, and leaves nothing beside it.
    w.before_removal(None);
    w.remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
        .unwrap();
    assert!(!path.exists() && !p.path().join(ASIDE).exists());
}

/// On a volume without hard links nothing is ever written under the file's
/// name: it stays aside whole and the refusal names it. A file saved under
/// the name in between stays as it is.
#[test]
fn a_put_back_without_hard_links_writes_nothing_and_names_the_file_aside() {
    let theirs = SPARE_TEXT.replace("Wait for work.", "My own words.");
    let newer = SPARE_TEXT.replace("Wait for work.", "Newer words.");
    for saved_again in [false, true] {
        let p = with_spare();
        let (w, h) = open(p.path());
        let path = p.path().join(SPARE);
        let (at, text) = (path.clone(), theirs.clone());
        w.before_removal(Some(Arc::new(move || std::fs::write(&at, &text).unwrap())));
        let (at, text) = (path.clone(), newer.clone());
        w.before_put_back(Some(Arc::new(move || {
            if saved_again {
                std::fs::write(&at, &text).unwrap();
            }
        })));
        let err = w
            .remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
            .unwrap_err();
        let now = std::fs::read_to_string(&path).ok();
        let aside = std::fs::read_to_string(p.path().join(ASIDE)).ok();
        assert_eq!(now.as_ref(), saved_again.then_some(&newer), "{err}");
        assert_eq!(aside.as_ref(), Some(&theirs));
        let words = err.to_string();
        assert!(words.contains(".spare.md.am-removing"), "{words}");
        assert!(words.contains("move it back to seats/spare.md"), "{words}");
        assert!(h.entries(None).unwrap().is_empty());
        assert!(h.pending_intents().unwrap().is_empty());
    }
}

/// A crash while the file was aside: the next start puts it back, and
/// never over a file made since.
#[test]
fn a_file_left_aside_by_a_crash_is_put_back() {
    let p = with_spare();
    std::fs::rename(p.path().join(SPARE), p.path().join(ASIDE)).unwrap();
    open(p.path());
    assert_eq!(
        std::fs::read_to_string(p.path().join(SPARE)).unwrap(),
        SPARE_TEXT
    );
    assert!(!p.path().join(ASIDE).exists());

    write(p.path(), ASIDE, "Older.");
    let (w, h) = open(p.path());
    let text = |file: &str| std::fs::read_to_string(p.path().join(file)).unwrap();
    assert_eq!(
        (text(SPARE), text(ASIDE)),
        (SPARE_TEXT.into(), "Older.".into())
    );
    // The start says where it is, and what to do.
    let said = w.reconcile(owner()).unwrap().left_aside;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains(".spare.md.am-removing"), "{said:?}");
    assert!(said[0].contains("move it back to seats/spare.md"));
    // Nor is what is still aside replaced by the next removal.
    assert!(
        w.remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
            .is_err()
    );
    assert_eq!(
        (text(SPARE), text(ASIDE)),
        (SPARE_TEXT.into(), "Older.".into())
    );
    assert!(h.pending_intents().unwrap().is_empty());
}

/// What a person saved while the removal ran (story 5.51): a CRLF and no last
/// newline, so a file written anew instead of put back would show.
const SAVED: &str = "---\nschema_version: 2\nname: Spare\nrole: Analyst\nteam: core\n---\nMy own words.\r\nNo last line end";

/// Story 5.51 (DR-580): a project as a power cut leaves it while the changed
/// file was put back, made by hand. [`SAVED`] stands under each of `names`,
/// and the removal's intent is still pending.
fn cut_while_put_back(names: &[&str]) -> (tempfile::TempDir, Arc<InMemoryConfigHistory>) {
    let p = with_spare();
    let (w, h) = open(p.path());
    w.fail_at(Some(FailPoint::BeforeRename));
    let err = w
        .remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
        .unwrap_err();
    assert!(matches!(err, WriteError::Interrupted(_)), "{err}");
    assert_eq!(h.pending_intents().unwrap().len(), 1);
    let saved = p.path().join("saved");
    std::fs::rename(p.path().join(SPARE), &saved).unwrap();
    std::fs::write(&saved, SAVED).unwrap();
    for name in names {
        std::fs::hard_link(&saved, p.path().join(name)).unwrap();
    }
    std::fs::remove_file(saved).unwrap();
    (p, h)
}

/// The next start leaves `own` under the seat's name and `aside` under the
/// temporary one, byte for byte. The stopped removal is dropped, never
/// finished, and History has no entry of it. Returns what the start says.
fn start_again(
    root: &Path,
    h: &Arc<InMemoryConfigHistory>,
    own: &str,
    aside: Option<&str>,
) -> Vec<String> {
    let w = ConfigWriter::open(root, h.clone()).unwrap();
    let report = w
        .reconcile(Actor::System {
            component: "startup".into(),
        })
        .unwrap();
    let text = |file: &str| std::fs::read_to_string(root.join(file)).ok();
    assert_eq!(text(SPARE).as_deref(), Some(own), "own name");
    assert_eq!(text(ASIDE).as_deref(), aside, "temporary name");
    assert!(report.completed.is_empty());
    assert!(h.entries(None).unwrap().is_empty());
    assert!(h.pending_intents().unwrap().is_empty());
    report.left_aside
}

#[test]
fn a_power_cut_with_the_file_under_its_temporary_name_alone_loses_nothing() {
    let (p, h) = cut_while_put_back(&[ASIDE]);
    assert!(!p.path().join(SPARE).exists());
    let said = start_again(p.path(), &h, SAVED, None);
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn a_power_cut_with_the_file_under_both_names_loses_nothing_and_the_start_says_so() {
    let (p, h) = cut_while_put_back(&[SPARE, ASIDE]);
    // Each start until the person clears it finds and says the same.
    for _ in 0..2 {
        let said = start_again(p.path(), &h, SAVED, Some(SAVED));
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains(".spare.md.am-removing"), "{said:?}");
        assert!(said[0].contains("move it back to seats/spare.md"));
    }
}

#[test]
fn a_power_cut_with_the_file_under_its_own_name_alone_loses_nothing() {
    let (p, h) = cut_while_put_back(&[SPARE]);
    let said = start_again(p.path(), &h, SAVED, None);
    assert!(said.is_empty(), "{said:?}");
}

/// Saved again under the name before the cut: the start writes over neither.
#[test]
fn a_power_cut_never_puts_the_file_back_over_a_newer_one() {
    let newer = SAVED.replace("My own words.", "Newer words.");
    let (p, h) = cut_while_put_back(&[ASIDE]);
    write(p.path(), SPARE, &newer);
    let said = start_again(p.path(), &h, &newer, Some(SAVED));
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains(".spare.md.am-removing"), "{said:?}");
}

#[test]
fn nothing_but_a_seat_file_is_ever_removed() {
    let p = with_spare();
    write(p.path(), "seats/notes.txt", "Notes.");
    let (w, h) = open(p.path());
    for file in [
        "company.yaml",
        "workflows/digest.yaml",
        "skills/brief/SKILL.md",
        "seats/notes.txt",
        "seats/../company.yaml",
        "seats/SPARE.md",
        "seats/nobody.md",
        "",
    ] {
        let hash = std::fs::read(p.path().join(file))
            .map(|b| sha256_hex(&b))
            .unwrap_or_default();
        assert!(
            w.remove_seat(owner(), file, &hash, None).is_err(),
            "{file:?}"
        );
    }
    assert!(p.path().join("company.yaml").exists());
    assert!(p.path().join("workflows/digest.yaml").exists());
    assert!(p.path().join(SPARE).exists());
    assert!(h.entries(None).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn a_link_in_the_seats_folder_is_not_removed() {
    let p = with_spare();
    let elsewhere = p.path().join("elsewhere.md");
    std::fs::rename(p.path().join(SPARE), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, p.path().join(SPARE)).unwrap();
    let (w, _) = open(p.path());
    let hash = sha256_hex(SPARE_TEXT.as_bytes());
    assert!(w.remove_seat(owner(), SPARE, &hash, None).is_err());
    assert!(elsewhere.exists() && p.path().join(SPARE).exists());
}

#[test]
fn a_seat_that_is_still_named_is_not_removed_and_each_use_is_said() {
    let p = with_spare();
    let (w, _) = open(p.path());
    let file = "seats/alpha.md";
    let err = w
        .remove_seat(owner(), file, &sha(p.path(), file), None)
        .unwrap_err();
    let WriteError::Invalid { findings, .. } = &err else {
        panic!("{err}");
    };
    assert!(findings.iter().any(|f| f.file == "workflows/digest.yaml"));
    assert!(findings.iter().any(|f| f.file == "seats/beta.md"));
    assert!(p.path().join(file).exists());
}

/// A key typed into the file never reaches History through its removal.
#[test]
fn a_seat_file_with_a_secret_looking_value_is_not_removed() {
    let p = with_spare();
    let canary = concat!("sk-ant-", "api03-canarycanarycanarycanarycanary");
    write(
        p.path(),
        SPARE,
        &SPARE_TEXT.replace("Wait for work.", canary),
    );
    let (w, h) = open(p.path());
    let err = w
        .remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
        .unwrap_err();
    assert!(matches!(err, WriteError::Secret { .. }), "{err}");
    assert!(!err.to_string().contains(canary));
    assert!(p.path().join(SPARE).exists());
    assert!(h.entries(None).unwrap().is_empty());
}

#[test]
fn undo_of_a_removal_puts_the_bytes_back_with_the_consent_to_its_grants() {
    let p = with_spare();
    let (w, h) = open(p.path());
    let gone = w
        .remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
        .unwrap();

    let (entry, diff, found) = w.check_undo(&gone.id).unwrap();
    assert_eq!(entry.id, gone.id);
    assert!(diff.contains("+Wait for work."), "{diff}");
    assert!(!found.is_empty(), "it may search the web again");
    let err = w.undo(owner(), &gone.id).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    assert!(!p.path().join(SPARE).exists());

    let consent = WideningConsent::listed(&found);
    let back = w.undo_confirmed(owner(), &gone.id, &consent).unwrap();
    assert_eq!(back.kind, HistoryKind::Undo);
    assert_eq!(back.ref_entry.as_deref(), Some(gone.id.as_str()));
    assert_eq!(
        std::fs::read_to_string(p.path().join(SPARE)).unwrap(),
        SPARE_TEXT
    );
    assert_eq!(h.audits(&back.id).len(), found.len());

    // Putting it back is itself undone: the file goes again.
    let again = w.undo(owner(), &back.id).unwrap();
    assert!(again.after.is_empty());
    assert!(!p.path().join(SPARE).exists());
}

#[test]
fn undo_of_a_removal_never_replaces_a_file_made_since() {
    let p = with_spare();
    let (w, _) = open(p.path());
    let gone = w
        .remove_seat(owner(), SPARE, &sha(p.path(), SPARE), None)
        .unwrap();
    let theirs = SPARE_TEXT.replace("Spare", "Other");
    write(p.path(), SPARE, &theirs);
    let consent = WideningConsent::listed(&w.classify_undo(&gone.id).unwrap_or_default());
    assert!(w.undo_confirmed(owner(), &gone.id, &consent).is_err());
    assert_eq!(
        std::fs::read_to_string(p.path().join(SPARE)).unwrap(),
        theirs
    );
}

#[test]
fn a_shipped_role_needs_no_consent_and_undo_of_its_create_deletes_the_file() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let (diff, found) = w.check_new_seat(&new_seat("fresh")).unwrap();
    assert!(found.is_empty(), "{found:?}");
    assert!(diff.contains("+name: Fresh"), "{diff}");
    assert!(!p.path().join("seats/fresh.md").exists());

    let made = w.create_seat(owner(), &new_seat("fresh"), None).unwrap();
    let text = std::fs::read_to_string(p.path().join("seats/fresh.md")).unwrap();
    for part in [
        "name: Fresh",
        "role: Writer",
        "team: core",
        "reports_to: alpha",
        "goal: ",
        "backstory: ",
        "write_documents:",
        "per_week: 120",
        "You write documents",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("model:") && !text.contains("fallback:"));

    let undone = w.undo(owner(), &made.id).unwrap();
    assert_eq!(undone.kind, HistoryKind::Undo);
    assert_eq!(undone.before, text.as_bytes());
    assert!(!p.path().join("seats/fresh.md").exists());
}

#[test]
fn a_new_seat_on_a_cloud_account_needs_the_consent() {
    let p = copy_of("valid");
    let (w, _) = open(p.path());
    let mut seat = new_seat("fresh");
    seat.model = NewSeatModel::Pick(am_config::ModelRef {
        account: "cloud".into(),
        model: "example-large".into(),
    });
    let (_, found) = w.check_new_seat(&seat).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let err = w.create_seat(owner(), &seat, None).unwrap_err();
    assert!(matches!(err, WriteError::Widening { .. }), "{err}");
    let consent = WideningConsent::listed(&found);
    w.create_seat(owner(), &seat, Some(&consent)).unwrap();
}

#[test]
fn a_crash_around_the_unlink_is_settled_at_the_next_start() {
    for (point, removed) in [
        (FailPoint::BeforeRename, false),
        (FailPoint::AfterRename, true),
    ] {
        for undo in [false, true] {
            let p = with_spare();
            let (w, h) = open(p.path());
            let (file, before) = if undo {
                let made = w.create_seat(owner(), &new_seat("fresh"), None).unwrap();
                w.fail_at(Some(point));
                assert!(w.undo(owner(), &made.id).is_err());
                ("seats/fresh.md", 1)
            } else {
                w.fail_at(Some(point));
                let hash = sha(p.path(), SPARE);
                assert!(w.remove_seat(owner(), SPARE, &hash, None).is_err());
                (SPARE, 0)
            };
            assert_eq!(p.path().join(file).exists(), !removed, "{point:?} {undo}");
            w.fail_at(None);
            let report = w
                .reconcile(Actor::System {
                    component: "startup".into(),
                })
                .unwrap();
            assert_eq!(report.completed.len(), usize::from(removed));
            assert_eq!(report.dropped.len(), usize::from(!removed));
            let entries = h.entries(None).unwrap();
            assert_eq!(entries.len(), before + usize::from(removed));
        }
    }
}
