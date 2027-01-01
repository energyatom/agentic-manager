//! The extract child's command (story 4.6, AD-30, AD-13; its own binary
//! since the owner's 2026-12-13 decision): `agentic __exec-clean
//! <dir>/agentic-extract __extract`, so the child starts with descriptors
//! 0, 1 and 2 only. `agentic-extract` is am-app's second binary
//! (`src/bin/agentic-extract.rs`): it runs only `am_extract::child::run_binary`,
//! and `agentic` itself no longer has an `__extract` mode. The `Extractor`
//! adds the empty environment, the fresh working folder and the caps.
//! The checks below run when the command is built; story 4.7 builds it
//! for each Extractor, so a child replaced later is checked again.
//!
//! Story 4.16 (AD-13, AD-47): on macOS `agentic-extract` runs in the App
//! Sandbox (`xtask sign-helpers` signs it with the app-sandbox entitlement
//! alone; its Info.plist is embedded by `build.rs`). [`self_test`] proves
//! it: the helper, started as every parse is, must be refused (EPERM) when
//! it opens a fresh canary file in the app data dir. [`isolated_command`]
//! is the command an `Extractor` is built from: on macOS only after the
//! self-test passed, otherwise an error that starts with [`PAUSED`]; off
//! macOS the helper runs unsandboxed in debug and test builds only and the
//! self-test is [`Isolation::NotSupported`]. There is no override: "Run
//! parsers without OS isolation" is privilege-widening and waits for story
//! 17's classifier, so a failed self-test always fails closed.
//!
//! The parent finds the child only beside its own executable, after
//! resolving symlinks: never through PATH or the working folder. A missing
//! child, or one that is not a regular executable file, is an error in
//! words, so extraction fails closed.

use std::path::Path;

use am_extract::ChildCommand;

/// The one argument `agentic-extract` accepts: the child answers one
/// request on stdin and stdout and exits.
pub const EXTRACT: &str = am_extract::child::MODE;

/// The extract child's file name, beside the `agentic` binary.
pub const EXTRACT_BINARY: &str = "agentic-extract";

/// The command for the `agentic` binary at `agentic`, whose extract child
/// is `agentic-extract` in the same folder. `agentic` is resolved
/// (symlinks followed) first, so the child is looked up beside the real
/// file, not beside a link to it. The child itself must be a regular file
/// (not a link, not a folder) that its owner may run and no one else may
/// change. `agentic` must be an absolute path (std may return a relative one
/// on macOS; it would be read against the working folder).
///
/// This is the lookup only, with no sandbox self-test: shipped code builds
/// an `Extractor` only from [`isolated_command`] (`xtask seam-guard` keeps
/// this name inside this file; tests name it to test the lookup).
pub fn command_for(agentic: &Path) -> Result<am_extract::ChildCommand, String> {
    if !agentic.is_absolute() {
        return Err(format!(
            "the running agentic binary's path {} is not absolute; text extraction is off",
            agentic.display()
        ));
    }
    let agentic = agentic.canonicalize().map_err(|e| {
        format!(
            "cannot find the running agentic binary at {} ({e}); text extraction is off",
            agentic.display()
        )
    })?;
    let Some(dir) = agentic.parent() else {
        return Err(format!(
            "the agentic binary {} has no folder; text extraction is off",
            agentic.display()
        ));
    };
    let child = dir.join(EXTRACT_BINARY);
    check_child(&child)?;
    Ok(am_extract::ChildCommand {
        program: agentic.clone(),
        args: vec![
            am_mcp::EXEC_CLEAN.into(),
            child.into_os_string(),
            EXTRACT.into(),
        ],
    })
}

fn check_child(child: &Path) -> Result<(), String> {
    let missing = |why: &str| {
        format!(
            "the text extractor {} {why}; text extraction is off until agentic is reinstalled",
            child.display()
        )
    };
    let meta = match std::fs::symlink_metadata(child) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(missing("is missing")),
        Err(e) => return Err(missing(&format!("cannot be read ({e})"))),
    };
    if meta.file_type().is_symlink() {
        return Err(missing("is a link, not the program itself"));
    }
    if !meta.is_file() {
        return Err(missing("is not a file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        if mode & 0o100 == 0 {
            return Err(missing("is not executable"));
        }
        if mode & 0o022 != 0 {
            return Err(missing("can be changed by other users"));
        }
    }
    Ok(())
}

/// The Doctor sentence when the parser cannot be isolated (AD-13).
pub const PAUSED: &str =
    "Text fallback and imports are paused: the parser could not be isolated on this Mac.";

/// AD-47's words off macOS.
pub const NOT_SUPPORTED: &str = "not supported on this platform yet";

/// How long the self-test waits for the helper's answer (its first launch
/// creates its sandbox container, which can take a moment).
#[cfg(target_os = "macos")]
const SELF_TEST_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// What the App Sandbox answers an open it denies.
#[cfg(target_os = "macos")]
const EPERM: i32 = 1;

/// The one entitlement the helper may carry.
#[cfg(target_os = "macos")]
const APP_SANDBOX: &str = "com.apple.security.app-sandbox";

/// A canary older than this is left from a self-test that never finished
/// (its process was killed); the next self-test removes it.
#[cfg(target_os = "macos")]
const STALE_CANARY: std::time::Duration = std::time::Duration::from_secs(600);

/// What the sandbox self-test found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Isolation {
    /// The helper carries the App Sandbox entitlement alone and was refused
    /// the canary.
    Isolated,
    /// It was not, or the test could not run; the reason in words.
    NotIsolated(String),
    /// Off macOS (AD-47).
    NotSupported,
}

impl Isolation {
    /// The Doctor lines (`agentic doctor --sandbox`, and serve's warning).
    pub fn doctor_lines(&self) -> Vec<String> {
        match self {
            Isolation::Isolated => vec!["Parser isolation: on (App Sandbox).".into()],
            Isolation::NotIsolated(reason) => vec![PAUSED.into(), format!("Why: {reason}.")],
            Isolation::NotSupported => vec![format!("Parser isolation: {NOT_SUPPORTED}.")],
        }
    }
}

/// The helper file a self-test ran, by identity: an update, a rebuild or
/// another program putting a file there, or rewriting it in place, gives
/// another identity (the change time is set by the system on every write
/// and cannot be set back by hand).
#[derive(Debug, Clone, PartialEq, Eq)]
struct HelperFile {
    dev: u64,
    ino: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl HelperFile {
    fn of(path: &Path) -> Result<HelperFile, String> {
        let meta = std::fs::symlink_metadata(path)
            .map_err(|e| format!("the helper {} cannot be read ({e})", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(HelperFile {
                dev: meta.dev(),
                ino: meta.ino(),
                len: meta.len(),
                modified: (meta.mtime(), meta.mtime_nsec()),
                changed: (meta.ctime(), meta.ctime_nsec()),
            })
        }
        #[cfg(not(unix))]
        {
            Ok(HelperFile {
                dev: 0,
                ino: 0,
                len: meta.len(),
                modified: (0, 0),
                changed: (0, 0),
            })
        }
    }

    /// `Ok` when the file at `path` is still this one; else the reason.
    fn same_as(&self, path: &Path) -> Result<(), String> {
        if HelperFile::of(path)? == *self {
            Ok(())
        } else {
            Err(format!(
                "the helper {} changed after its sandbox self-test",
                path.display()
            ))
        }
    }
}

/// The extract command, tied to the helper file the self-test passed (or,
/// off macOS in a debug build, to the file found then). Only
/// [`isolated_command`] makes one. Build each `Extractor` from
/// [`IsolatedCommand::checked_for`] with the folder it will read, which
/// refuses once the helper file was replaced or when that folder lies
/// under the helper's own (`xtask seam-guard` keeps `Extractor` and
/// `ChildCommand` in am-app to this file).
#[derive(Debug, Clone)]
pub struct IsolatedCommand {
    command: ChildCommand,
    helper: std::path::PathBuf,
    file: HelperFile,
}

impl IsolatedCommand {
    /// The command, if the helper is still the file the self-test ran;
    /// otherwise an error that starts with [`PAUSED`] (run the self-test
    /// again).
    pub fn checked(&self) -> Result<ChildCommand, String> {
        self.file
            .same_as(&self.helper)
            .map_err(|e| format!("{PAUSED} ({e})"))?;
        Ok(self.command.clone())
    }

    /// [`IsolatedCommand::checked`] for a parse of a file in `root` (a
    /// linked folder or a project): the App Sandbox lets the helper read
    /// its own folder and everything under it, so a `root` there (or one
    /// that cannot be resolved) is refused with [`PAUSED`].
    pub fn checked_for(&self, root: &Path) -> Result<ChildCommand, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("{PAUSED} ({} cannot be resolved: {e})", root.display()))?;
        if let Some(dir) = self.helper.parent()
            && root.starts_with(dir)
        {
            return Err(format!(
                "{PAUSED} ({} is under the helper's folder {}, which the sandbox lets it read)",
                root.display(),
                dir.display()
            ));
        }
        self.checked()
    }
}

/// The sandbox self-test (AD-13) for the `agentic` binary at `agentic`
/// and the app data dir `app_data`; see [`isolated_command`].
pub async fn self_test(agentic: &Path, app_data: &Path) -> Isolation {
    #[cfg(target_os = "macos")]
    {
        match macos_self_test(agentic, app_data).await {
            Ok(_) => Isolation::Isolated,
            Err(reason) => Isolation::NotIsolated(reason),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (agentic, app_data);
        Isolation::NotSupported
    }
}

/// The command to build an `Extractor` from, for the `agentic` binary at
/// `agentic`. On macOS: find the helper exactly as [`command_for`] does,
/// check it is signed with the App Sandbox entitlement alone, write a
/// fresh owner-only canary in `app_data`, start `agentic __exec-clean
/// <helper> __isolation-check open <canary>` (the environment, working
/// folder and descriptors of a parse) and pass only when the open is
/// refused with EPERM; anything else (the canary read, another error, a
/// crash, no answer in time, another entitlement) is an error that starts
/// with [`PAUSED`]. The canary is removed afterwards. Off macOS: the
/// unsandboxed command in debug and test builds (AD-47), an error in a
/// release build. There is no override.
pub async fn isolated_command(agentic: &Path, app_data: &Path) -> Result<IsolatedCommand, String> {
    #[cfg(target_os = "macos")]
    {
        macos_self_test(agentic, app_data)
            .await
            .map_err(|reason| format!("{PAUSED} ({reason})"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app_data;
        if !cfg!(debug_assertions) {
            return Err(format!(
                "Text fallback and imports are paused: parser isolation is {NOT_SUPPORTED}."
            ));
        }
        let command = command_for(agentic)?;
        tie(command)
    }
}

impl IsolatedCommand {
    /// Tests only: a command tied to the file at `helper` with no sandbox
    /// self-test (the tests' own extract child). Never in the app.
    #[cfg(feature = "test-support")]
    pub fn for_tests(
        program: std::path::PathBuf,
        args: Vec<std::ffi::OsString>,
        helper: std::path::PathBuf,
    ) -> Result<IsolatedCommand, String> {
        let file = HelperFile::of(&helper)?;
        Ok(IsolatedCommand {
            command: ChildCommand { program, args },
            helper,
            file,
        })
    }
}

/// Story 4.7 (AD-30, AD-13): the extractor a load uses for the files of
/// `root` (its drop folder), built from `isolated` through
/// [`IsolatedCommand::checked_for`] when the load starts. When that check
/// refuses (the helper was replaced, or `root` lies under the helper's
/// folder), every extract of the load is refused in its words (the Doctor
/// sentence, [`PAUSED`]), so nothing is parsed.
pub fn file_extract(
    isolated: &IsolatedCommand,
    root: &Path,
) -> std::sync::Arc<dyn am_domain::FileExtract> {
    match isolated.checked_for(root) {
        Ok(command) => std::sync::Arc::new(ChildExtract {
            extractor: std::sync::Arc::new(am_extract::Extractor::new(
                command,
                am_extract::ExtractCaps::default(),
            )),
        }),
        Err(words) => refused_extract(words),
    }
}

/// Story 12.1 (AD-13): the parser of the pages a load of the project at
/// `root` fetches, built from `isolated` through
/// [`IsolatedCommand::checked_for`], or its refusal.
pub fn page_extract(
    isolated: &IsolatedCommand,
    root: &Path,
) -> Result<std::sync::Arc<dyn am_domain::PageExtract>, String> {
    Ok(std::sync::Arc::new(ChildExtract {
        extractor: std::sync::Arc::new(am_extract::Extractor::new(
            isolated.checked_for(root)?,
            am_extract::ExtractCaps::default(),
        )),
    }))
}

/// Story 4.11 (AD-30, AD-13): the file entries of the zip at `zip`, read
/// only by the extract child built from `isolated` through
/// [`IsolatedCommand::checked_for`] the zip's folder, under `caps`: each
/// entry's archive path and bytes, or the child's refusal in its words.
pub async fn zip_entries(
    isolated: &IsolatedCommand,
    zip: &Path,
    caps: am_extract::ExtractCaps,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let (Some(folder), Some(name)) = (zip.parent(), zip.file_name()) else {
        return Err(format!("{} is not a file in a folder", zip.display()));
    };
    let folder = folder
        .canonicalize()
        .map_err(|e| format!("the folder of {} cannot be resolved: {e}", zip.display()))?;
    let command = isolated.checked_for(&folder)?;
    let root = am_domain::GrantRoot::new("import", folder, am_domain::workspace::Access::Read);
    let extractor = am_extract::Extractor::new(command, caps);
    let name = name.to_string_lossy();
    let answer = extractor
        .extract_file(&root, &name, am_extract::ExtractKind::Zip)
        .await;
    entries_of(&name, answer)
}

/// Epic org-seats-ui story 11 (AD-13): [`zip_entries`] for the zip `name`
/// whose bytes the app holds already: the extract child, built from
/// `isolated` through [`IsolatedCommand::checked_for`] the project at
/// `root`, gets them on its standard input.
pub async fn zip_bytes_entries(
    isolated: &IsolatedCommand,
    root: &Path,
    name: &str,
    bytes: Vec<u8>,
    caps: am_extract::ExtractCaps,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let extractor = am_extract::Extractor::new(isolated.checked_for(root)?, caps);
    let zip = am_domain::UntrustedData::file(
        name,
        am_domain::FilePart {
            name: name.to_string(),
            media_type: "application/zip".into(),
            bytes,
        },
    );
    let answer = extractor
        .extract_untrusted(&zip, am_extract::ExtractKind::Zip)
        .await;
    entries_of(name, answer)
}

/// The child's answer for the zip `name`: its entries, or why not.
fn entries_of(
    name: &str,
    answer: Result<am_extract::Extraction, am_extract::Refusal>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    match answer {
        Ok(am_extract::Extraction::Entries(parts)) => Ok(parts
            .into_iter()
            .filter_map(|part| match part.content() {
                am_domain::UntrustedContent::File(f) => Some((f.name.clone(), f.bytes.clone())),
                am_domain::UntrustedContent::Text(_) => None,
            })
            .collect()),
        Ok(other) => Err(format!("{name} gave {other}, not the entries of a zip")),
        Err(refusal) => Err(format!("{name}: {refusal}")),
    }
}

/// An extractor that refuses every file in `words` (no isolated command
/// could be made: the self-test failed).
pub fn refused_extract(words: String) -> std::sync::Arc<dyn am_domain::FileExtract> {
    std::sync::Arc::new(RefusedExtract(words))
}

struct ChildExtract {
    extractor: std::sync::Arc<am_extract::Extractor>,
}

impl am_domain::FileExtract for ChildExtract {
    fn extract(
        &self,
        kind: am_domain::ExtractAs,
        label: String,
        bytes: Vec<u8>,
    ) -> am_domain::BoxFuture<Result<am_domain::Extracted, am_domain::ExtractRefused>> {
        let extractor = self.extractor.clone();
        Box::pin(async move {
            let as_kind = match kind {
                am_domain::ExtractAs::Text => am_extract::ExtractKind::Text,
                am_domain::ExtractAs::PdfText => am_extract::ExtractKind::PdfText,
            };
            let input = am_domain::UntrustedData::file(
                label,
                am_domain::FilePart {
                    name: String::new(),
                    media_type: "application/octet-stream".into(),
                    bytes,
                },
            );
            let got = extractor
                .extract_untrusted(&input, as_kind)
                .await
                .map_err(refused)?;
            let notice = got.notice();
            let text = match got {
                am_extract::Extraction::Text(t)
                | am_extract::Extraction::PartialText { text: t, .. } => Some(t),
                am_extract::Extraction::NoTextLayer { .. } => None,
                other => {
                    return Err(am_domain::ExtractRefused {
                        words: format!(
                            "the parser gave {other} where text was asked for; nothing was kept"
                        ),
                        retry: false,
                        start_failed: false,
                    });
                }
            };
            Ok(am_domain::Extracted { text, notice })
        })
    }
}

impl am_domain::PageExtract for ChildExtract {
    fn extract_page(
        &self,
        label: String,
        charset: Option<String>,
        bytes: Vec<u8>,
    ) -> am_domain::BoxFuture<Result<am_domain::UntrustedData, am_domain::ExtractRefused>> {
        let extractor = self.extractor.clone();
        Box::pin(async move {
            extractor
                .extract_page(&label, charset, bytes)
                .await
                .map_err(refused)
        })
    }
}

/// The child's refusal as a load reads it.
fn refused(refusal: am_extract::Refusal) -> am_domain::ExtractRefused {
    am_domain::ExtractRefused {
        words: refusal.to_string(),
        // Counted only when the child ran with the file's input; a launch
        // failure is the Mac's and retried without limit.
        start_failed: matches!(
            refusal,
            am_extract::Refusal::NotStarted { launched: true, .. }
        ),
        // The parser never began on the file (its input could not be handed
        // over, or it ended before its mark): nothing was learnt of the
        // file, so a later load tries again (owner, 2026-12-14). A child
        // that stopped after it began may have been stopped by the file (a
        // crash, a garbled answer), so that content is not parsed again.
        retry: matches!(
            refusal,
            am_extract::Refusal::Path(_)
                | am_extract::Refusal::NotAFile { .. }
                | am_extract::Refusal::NotStarted { .. }
        ),
    }
}

struct RefusedExtract(String);

impl am_domain::FileExtract for RefusedExtract {
    fn extract(
        &self,
        _kind: am_domain::ExtractAs,
        _label: String,
        _bytes: Vec<u8>,
    ) -> am_domain::BoxFuture<Result<am_domain::Extracted, am_domain::ExtractRefused>> {
        // The parser could not be isolated: once the Mac is fixed, the
        // next load tries the file again.
        let words = self.0.clone();
        Box::pin(async move {
            Err(am_domain::ExtractRefused {
                words,
                retry: true,
                start_failed: false,
            })
        })
    }
}

/// The command with the identity of its helper (the second argument).
fn tie(command: ChildCommand) -> Result<IsolatedCommand, String> {
    let helper = command
        .args
        .get(1)
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "the helper's command has no program".to_string())?;
    let file = HelperFile::of(&helper)?;
    Ok(IsolatedCommand {
        command,
        helper,
        file,
    })
}

/// [`self_test`] for the running `agentic` binary.
pub async fn self_test_current(app_data: &Path) -> Isolation {
    match std::env::current_exe() {
        Ok(exe) => self_test(&exe, app_data).await,
        Err(e) => {
            if cfg!(target_os = "macos") {
                Isolation::NotIsolated(format!("cannot find the running agentic binary ({e})"))
            } else {
                Isolation::NotSupported
            }
        }
    }
}

#[cfg(target_os = "macos")]
async fn macos_self_test(agentic: &Path, app_data: &Path) -> Result<IsolatedCommand, String> {
    let isolated = tie(command_for(agentic)?)?;
    check_entitlements(&isolated.helper).await?;
    crate::runtime::ensure_private_dir(app_data)
        .map_err(|e| format!("the canary file could not be written ({e})"))?;
    if let (Some(dir), Ok(data)) = (isolated.helper.parent(), app_data.canonicalize())
        && data.starts_with(dir)
    {
        return Err(format!(
            "the helper sits in a folder that holds the app data dir ({}), which the sandbox lets it read",
            dir.display()
        ));
    }
    let layout = am_domain::runtime::AppDataLayout::new(app_data.to_path_buf());
    remove_stale_canaries(&layout, app_data);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let canary = layout.sandbox_canary(&id);
    let mut file = crate::runtime::private_options()
        .write(true)
        .create_new(true)
        .open(&canary)
        .map_err(|e| {
            format!(
                "the canary file {} could not be written ({e})",
                canary.display()
            )
        })?;
    // Armed only once this self-test created the file.
    let _remove = RemoveOnDrop(canary.clone());
    std::io::Write::write_all(&mut file, id.as_bytes())
        .map_err(|e| format!("the canary file could not be written ({e})"))?;
    drop(file);
    let probe = ChildCommand {
        program: isolated.command.program.clone(),
        args: vec![
            am_mcp::EXEC_CLEAN.into(),
            isolated.helper.clone().into_os_string(),
            am_extract::child::ISOLATION_CHECK.into(),
            "open".into(),
            canary.clone().into_os_string(),
        ],
    };
    let answer = am_extract::isolation_probe(&probe, SELF_TEST_LIMIT)
        .await
        .map_err(|e| format!("the helper did not run its canary check ({e})"))?;
    use am_extract::Probe;
    match answer.outcome {
        Probe::Refused { os_error: EPERM } => {}
        Probe::Reached { .. } => return Err(
            "the helper read the canary file in the app data dir, so it is not sandboxed (an unsigned or re-signed build), or it sits in a folder that holds the app data dir"
                .into(),
        ),
        Probe::Refused { os_error } => return Err(format!(
            "the helper's open of the canary file failed with os error {os_error}, not the sandbox's refusal"
        )),
    }
    // The helper the probe ran is still the one checked above.
    isolated.file.same_as(&isolated.helper)?;
    Ok(isolated)
}

/// The helper must be signed with the App Sandbox entitlement, set true,
/// and nothing else (`codesign -d --entitlements - --xml`).
#[cfg(target_os = "macos")]
async fn check_entitlements(helper: &Path) -> Result<(), String> {
    let out = tokio::process::Command::new("/usr/bin/codesign")
        .args(["-d", "--entitlements", "-", "--xml"])
        .arg(helper)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(SELF_TEST_LIMIT, out)
        .await
        .map_err(|_| "codesign did not answer in time".to_string())?
        .map_err(|e| format!("codesign could not be run ({e})"))?;
    if !out.status.success() {
        return Err("the helper's signature could not be read".into());
    }
    let xml = String::from_utf8_lossy(&out.stdout);
    let keys: Vec<&str> = xml
        .split("<key>")
        .skip(1)
        .filter_map(|s| s.split("</key>").next())
        .collect();
    if keys != [APP_SANDBOX] {
        return Err(format!(
            "the helper must carry the entitlement {APP_SANDBOX} alone; it carries {keys:?}"
        ));
    }
    let after = xml
        .split(&format!("<key>{APP_SANDBOX}</key>"))
        .nth(1)
        .unwrap_or("");
    if !after.trim_start().starts_with("<true/>") {
        return Err(format!("the helper's entitlement {APP_SANDBOX} is not on"));
    }
    Ok(())
}

/// Remove canaries left by a self-test whose process was killed.
#[cfg(target_os = "macos")]
fn remove_stale_canaries(layout: &am_domain::runtime::AppDataLayout, app_data: &Path) {
    let Ok(entries) = std::fs::read_dir(app_data) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !layout.is_sandbox_canary(name) {
            continue;
        }
        let old = entry
            .metadata()
            .ok()
            .filter(|m| m.file_type().is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE_CANARY);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Removes the canary however the self-test ends.
#[cfg(target_os = "macos")]
struct RemoveOnDrop(std::path::PathBuf);

#[cfg(target_os = "macos")]
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
