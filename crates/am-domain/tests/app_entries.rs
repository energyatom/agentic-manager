//! Story 4.53 (AD-17, AD-32): the one list of the app's own Keychain
//! entries that are no Account's, so `accounts list` never flags them.
#![forbid(unsafe_code)]

use am_domain::secrets::is_app_entry;

#[test]
fn the_backup_key_of_any_project_is_the_apps_own_and_nothing_looser() {
    assert!(is_app_entry(
        "backup-key:0190a1b2-0000-7000-8000-000000000001"
    ));
    for name in [
        "",
        "cloud",
        "backup-key",
        "backup-keys",
        "Backup-Key:x",
        " backup-key:x",
        "my-backup-key:x",
    ] {
        assert!(!is_app_entry(name), "{name:?}");
    }
}

/// An Account can never take such a name: an Account id is kebab-case.
#[test]
fn no_account_id_is_one_of_them() {
    assert!(!am_domain::config_names::is_config_id("backup-key:x"));
}
