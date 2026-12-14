//! Story 4.16 (AD-13, AD-47): the sandbox self-test and `agentic doctor
//! --sandbox`, on the real `agentic` and `agentic-extract` binaries. The
//! self-test launches the helper (through `agentic __exec-clean`, as every
//! parse) on a fresh canary in the app data dir and passes only when the
//! open is refused by the sandbox; otherwise extraction fails closed with
//! the Doctor sentence. Each macOS test lays out its own `agentic` (a hard
//! link, or a copy) beside a copy of `agentic-extract`, signed or not, in a
//! folder of its own (`am_testkit::sandbox`), so the shared build folder is
//! never signed or changed here. Off macOS the self-test reports "not
//! supported on this platform yet". No override exists: nothing turns
//! extraction on when the self-test fails.
#![forbid(unsafe_code)]
#![cfg(any(target_os = "linux", target_os = "macos"))]
// Off macOS only the not-supported test and the config test run.
#![cfg_attr(not(target_os = "macos"), allow(unused_imports, dead_code))]

use std::path::{Path, PathBuf};
use std::process::Command;

use am_app::extract::{Isolation, PAUSED};
use am_domain::{Access, GrantRoot, UntrustedContent};
use am_extract::{ExtractCaps, ExtractKind, Extraction, Extractor};

fn agentic() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agentic"))
}

fn agentic_extract() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agentic-extract"))
}

/// A home whose app data dir exists, in a fresh temporary folder.
struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Home {
        let home = Home {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir_all(home.app_data()).unwrap();
        home
    }
    fn home(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }
    fn app_data(&self) -> PathBuf {
        #[cfg(target_os = "macos")]
        let support = self.home().join("Library").join("Application Support");
        #[cfg(not(target_os = "macos"))]
        let support = self.home().join(".local").join("share");
        support.join("agentic-manager")
    }
    /// What is left in the app data dir.
    fn left(&self) -> Vec<String> {
        std::fs::read_dir(self.app_data())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }
}

/// `agentic` beside a copy of `agentic-extract` (signed or not), in the
/// copy's own folder: a hard link, or a copy when the link cannot be made.
#[cfg(target_os = "macos")]
fn layout(signed: bool) -> (am_testkit::sandbox::HelperCopy, PathBuf) {
    let helper = am_testkit::sandbox::helper_copy(&agentic_extract(), signed).unwrap();
    let linked = helper.dir.join("agentic");
    if std::fs::hard_link(agentic(), &linked).is_err() {
        std::fs::write(&linked, std::fs::read(agentic()).unwrap()).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&linked, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    (helper, linked)
}

fn doctor(agentic: &Path, home: &Home) -> (i32, String, String) {
    let out = Command::new(agentic)
        .args(["doctor", "--sandbox"])
        .env_clear()
        .env("HOME", home.home())
        .env("XDG_DATA_HOME", home.home().join(".local").join("share"))
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_signed_helper_passes_the_self_test_and_extracts() {
    let home = Home::new();
    let (_helper, agentic) = layout(true);
    let got = am_app::extract::self_test(&agentic, &home.app_data()).await;
    assert_eq!(got, Isolation::Isolated);
    assert!(
        home.left().is_empty(),
        "the canary is removed: {:?}",
        home.left()
    );
    let isolated = am_app::extract::isolated_command(&agentic, &home.app_data())
        .await
        .expect("an isolated helper gives the command");
    let command = isolated
        .checked()
        .expect("the helper is the one the self-test ran");
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("a.txt"), b"inside the sandbox").unwrap();
    let root = GrantRoot::new("work", work.path().canonicalize().unwrap(), Access::Read);
    match Extractor::new(command, ExtractCaps::default())
        .extract_file(&root, "a.txt", ExtractKind::Text)
        .await
        .unwrap()
    {
        Extraction::Text(part) => {
            assert!(
                matches!(part.content(), UntrustedContent::Text(t) if t == "inside the sandbox")
            )
        }
        other => panic!("{other:?}"),
    }
}

/// The command is tied to the helper file the self-test ran: a helper
/// replaced afterwards (an update, a rebuild, another program) is refused
/// before it is started, in the Doctor's words.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_helper_replaced_after_the_self_test_is_refused() {
    let home = Home::new();
    let (helper, agentic) = layout(true);
    let isolated = am_app::extract::isolated_command(&agentic, &home.app_data())
        .await
        .unwrap();
    assert!(isolated.checked().is_ok());
    let unsigned = am_testkit::sandbox::helper_copy(&agentic_extract(), false).unwrap();
    let staged = helper.dir.join("staged");
    std::fs::write(&staged, std::fs::read(&unsigned.path).unwrap()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::rename(&staged, &helper.path).unwrap();
    let err = isolated.checked().unwrap_err();
    assert!(err.starts_with(PAUSED), "{err}");
}

/// The self-test also reads what the helper is signed with: a helper that
/// carries any entitlement beside the App Sandbox (a network one, say)
/// fails it, even though the sandbox refuses the canary.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_helper_with_another_entitlement_fails_the_self_test() {
    let home = Home::new();
    let (helper, agentic) = layout(false);
    let extra = tempfile::tempdir().unwrap();
    let file = extra.path().join("wider.entitlements");
    std::fs::write(
        &file,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\t<key>com.apple.security.app-sandbox</key>\n\t<true/>\n\t<key>com.apple.security.network.client</key>\n\t<true/>\n</dict>\n</plist>\n",
    )
    .unwrap();
    am_testkit::sandbox::sign_with(&helper.path, &file).unwrap();
    match am_app::extract::self_test(&agentic, &home.app_data()).await {
        Isolation::NotIsolated(reason) => assert!(reason.contains("entitlement"), "{reason}"),
        other => panic!("{other:?}"),
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn an_unsigned_helper_fails_the_self_test_and_extraction_refuses() {
    let home = Home::new();
    let (_helper, agentic) = layout(false);
    match am_app::extract::self_test(&agentic, &home.app_data()).await {
        // The unsigned helper carries no entitlement, so the self-test
        // stops at its signature, before any canary is written.
        Isolation::NotIsolated(reason) => {
            assert!(reason.contains("entitlement"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
    assert!(
        home.left().is_empty(),
        "the canary is removed: {:?}",
        home.left()
    );
    let err = am_app::extract::isolated_command(&agentic, &home.app_data())
        .await
        .unwrap_err();
    assert!(err.starts_with(PAUSED), "{err}");
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_missing_helper_fails_closed() {
    let home = Home::new();
    let (helper, agentic) = layout(true);
    std::fs::remove_file(&helper.path).unwrap();
    match am_app::extract::self_test(&agentic, &home.app_data()).await {
        Isolation::NotIsolated(reason) => assert!(reason.contains("is missing"), "{reason}"),
        other => panic!("{other:?}"),
    }
    let err = am_app::extract::isolated_command(&agentic, &home.app_data())
        .await
        .unwrap_err();
    assert!(err.starts_with(PAUSED), "{err}");
}

/// The App Sandbox lets a helper read its own folder and everything under
/// it: a signed helper whose folder holds the app data dir is sandboxed
/// but not isolated, and the self-test says so.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_signed_helper_whose_folder_holds_the_app_data_dir_fails_the_self_test() {
    let (helper, agentic) = layout(true);
    let app_data = helper.dir.join("data").join("agentic-manager");
    std::fs::create_dir_all(&app_data).unwrap();
    match am_app::extract::self_test(&agentic, &app_data).await {
        Isolation::NotIsolated(reason) => {
            assert!(reason.contains("holds the app data dir"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read_dir(&app_data).unwrap().count(), 0);
}

/// The same holds for a project or linked folder: one under the helper's
/// folder is readable inside the sandbox, so the command refuses it.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_folder_under_the_helper_s_folder_is_refused() {
    let home = Home::new();
    let (helper, agentic) = layout(true);
    let isolated = am_app::extract::isolated_command(&agentic, &home.app_data())
        .await
        .unwrap();
    let inside = helper.dir.join("projects").join("one");
    std::fs::create_dir_all(&inside).unwrap();
    let err = isolated.checked_for(&inside).unwrap_err();
    assert!(err.starts_with(PAUSED), "{err}");
    assert!(err.contains("under the helper's folder"), "{err}");
    let outside = tempfile::tempdir().unwrap();
    assert!(isolated.checked_for(outside.path()).is_ok());
}

/// A canary left by a self-test that never finished (its process was
/// killed) is removed by the next one once it is ten minutes old; a fresh
/// one (another self-test running now) is kept.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_stale_canary_is_removed_by_the_next_self_test() {
    let home = Home::new();
    let (_helper, agentic) = layout(true);
    let old = home.app_data().join("sandbox-canary-0123abcd");
    let fresh = home.app_data().join("sandbox-canary-4567ef01");
    std::fs::write(&old, "x").unwrap();
    std::fs::write(&fresh, "x").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(660))
        .unwrap();
    assert_eq!(
        am_app::extract::self_test(&agentic, &home.app_data()).await,
        Isolation::Isolated
    );
    assert_eq!(home.left(), vec!["sandbox-canary-4567ef01".to_string()]);
}

#[cfg(target_os = "macos")]
#[test]
fn doctor_reports_isolation_on_with_a_signed_helper() {
    let home = Home::new();
    let (_helper, agentic) = layout(true);
    let (code, out, err) = doctor(&agentic, &home);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Parser isolation: on (App Sandbox)."), "{out}");
}

#[cfg(target_os = "macos")]
#[test]
fn doctor_reports_the_pause_with_an_unsigned_helper() {
    let home = Home::new();
    let (_helper, agentic) = layout(false);
    let (code, out, err) = doctor(&agentic, &home);
    assert_eq!(code, 1, "{out}{err}");
    assert!(out.contains(PAUSED), "{out}{err}");
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn off_macos_the_self_test_is_not_supported_yet() {
    let home = Home::new();
    assert_eq!(
        am_app::extract::self_test(&agentic(), &home.app_data()).await,
        Isolation::NotSupported
    );
    let (code, out, err) = doctor(&agentic(), &home);
    assert_eq!(code, 1, "{out}{err}");
    assert!(
        out.contains("Parser isolation: not supported on this platform yet."),
        "{out}{err}"
    );
    // Debug and test builds run the helper unsandboxed off macOS (AD-47).
    assert!(
        am_app::extract::isolated_command(&agentic(), &home.app_data())
            .await
            .is_ok()
    );
}

/// "Run parsers without OS isolation" is not built (it is privilege-
/// widening and needs story 17's classifier): a company file that tries
/// to set it is refused as an unknown key, so nothing can turn extraction
/// on when the self-test fails.
#[test]
fn no_override_can_be_set_in_config() {
    let project = tempfile::tempdir().unwrap();
    am_testkit::copy_tree(&am_testkit::fixture("projects/one-step"), project.path());
    let file = project.path().join("company.yaml");
    let mut yaml = std::fs::read_to_string(&file).unwrap();
    yaml.push_str("run_parsers_without_os_isolation: true\n");
    std::fs::write(&file, yaml).unwrap();
    let out = Command::new(agentic())
        .args(["validate", "--template"])
        .arg(project.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.contains("unknown key 'run_parsers_without_os_isolation'"),
        "{text}"
    );
}
