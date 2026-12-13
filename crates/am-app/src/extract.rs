//! The extract child's command (story 4.6, AD-30, AD-13; its own binary
//! since the owner's 2026-12-13 decision): `agentic __exec-clean
//! <dir>/agentic-extract __extract`, so the child starts with descriptors
//! 0, 1 and 2 only. `agentic-extract` is am-app's second binary
//! (`src/bin/agentic-extract.rs`): it runs only `am_extract::child::run_binary`,
//! and `agentic` itself no longer has an `__extract` mode. The `Extractor`
//! adds the empty environment, the fresh working folder and the caps.
//! Story 16 signs `agentic-extract` with the App Sandbox entitlement on
//! macOS. The checks below run when the command is built; story 4.7 builds
//! it for each Extractor (or re-checks before each start), so a child
//! replaced later is checked again.
//!
//! The parent finds the child only beside its own executable, after
//! resolving symlinks: never through PATH or the working folder. A missing
//! child, or one that is not a regular executable file, is an error in
//! words, so extraction fails closed.

use std::path::Path;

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

/// The command for the running `agentic` binary.
pub fn command() -> Result<am_extract::ChildCommand, String> {
    let exe = std::env::current_exe().map_err(|e| {
        format!("cannot find the running agentic binary ({e}); text extraction is off")
    })?;
    command_for(&exe)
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
