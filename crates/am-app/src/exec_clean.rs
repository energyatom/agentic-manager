//! `agentic __exec-clean <program> [<args>]` (story 4.3, CI fix; owner
//! ruling 2026-12-12; AD-13, AD-26): the launcher every owner child (a stdio
//! MCP server) is started through (`am_mcp::stdio_command`), so it begins
//! with descriptors 0, 1 and 2 only.
//!
//! Rust opens its own descriptors close-on-exec, but one this process
//! inherited without that flag (from a terminal, a service manager, a test
//! runner or a make jobserver) would pass on to every child it starts. This
//! mode closes every descriptor above 2 it holds, lists them again to check
//! that none is left, and only then becomes the program (`exec`, with the
//! environment and working folder the spawn already scrubbed and set). If
//! it cannot list, close or check, it refuses in words and the program
//! never runs.
//!
//! Unsafe code is forbidden, so there is no `close_range` call: the open
//! descriptors are listed (`/proc/self/fd` on Linux, `/dev/fd` on macOS)
//! and each is closed with nix's safe `close` (no nix feature beyond the
//! Stack's `term`). There is no fallback up to the descriptor limit (that
//! needs nix's `resource` feature): a listing that cannot be read is a
//! refusal. Other platforms refuse. `main` runs this mode before the async
//! runtime starts, so nothing else opens or uses a descriptor meanwhile.

use std::ffi::OsString;

/// The mode's name, for a `main` that runs it.
pub use am_mcp::EXEC_CLEAN;

#[cfg(target_os = "linux")]
const FD_DIR: &str = "/proc/self/fd";
#[cfg(target_os = "macos")]
const FD_DIR: &str = "/dev/fd";

/// Closes every descriptor above 2 this process holds, then lists them
/// again: that listing must show exactly one number above 2, its own, 3
/// (the lowest free number once 0 to 2 are open, which std makes sure of at
/// start), and a probe opened after it must get 3 back, which proves the 3
/// was the listing's. `Err` says why, in words.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn close_inherited_descriptors() -> Result<(), String> {
    for fd in listed()?.into_iter().filter(|fd| *fd > 2) {
        // The listing's own descriptor is already closed (EBADF); any other
        // failure leaves the descriptor open, which the check below finds.
        let _ = nix::unistd::close(fd);
    }
    let left: Vec<i32> = listed()?.into_iter().filter(|fd| *fd > 2).collect();
    let probe = std::fs::File::open("/dev/null")
        .map_err(|e| format!("cannot check the descriptors are closed ({e})"))?;
    let freed = std::os::fd::AsRawFd::as_raw_fd(&probe);
    drop(probe);
    if left == [3] && freed == 3 {
        Ok(())
    } else {
        Err(format!(
            "descriptors {left:?} are still open after closing every inherited one (probe {freed})"
        ))
    }
}

/// The descriptor numbers open now (the listing's own among them); the
/// listing is closed before this returns.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn listed() -> Result<Vec<i32>, String> {
    let cannot = |e: std::io::Error| {
        format!("cannot list the open descriptors in {FD_DIR} ({e}), so they cannot all be closed")
    };
    let mut fds = Vec::new();
    for entry in std::fs::read_dir(FD_DIR).map_err(cannot)? {
        let name = entry.map_err(cannot)?.file_name();
        let fd = name
            .to_str()
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| format!("{FD_DIR} lists {name:?}, which is not a descriptor number"))?;
        fds.push(fd);
    }
    Ok(fds)
}

/// Other platforms: refuse, so no program starts with what it inherited.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn close_inherited_descriptors() -> Result<(), String> {
    Err("closing inherited descriptors is not supported on this platform yet".into())
}

/// Why the mode did not start the program: its exit code and the line to
/// print (`main` prints it through its redacting `warn`).
#[derive(Debug)]
pub struct NotStarted {
    pub code: i32,
    pub reason: String,
}

/// The mode: `args` is the program and its arguments. Returns only when the
/// program was not started (it replaces this process when it is).
pub fn run(args: Vec<OsString>) -> NotStarted {
    let Some((program, rest)) = args.split_first() else {
        return NotStarted {
            code: 2,
            reason: format!("agentic: {} needs a program to start", am_mcp::EXEC_CLEAN),
        };
    };
    if let Err(e) = close_inherited_descriptors() {
        return NotStarted {
            code: 126,
            reason: format!(
                "agentic: {e}; {} was not started",
                program.to_string_lossy()
            ),
        };
    }
    exec(program, rest)
}

#[cfg(unix)]
fn exec(program: &OsString, rest: &[OsString]) -> NotStarted {
    use std::os::unix::process::CommandExt;
    let err = std::process::Command::new(program).args(rest).exec();
    NotStarted {
        code: 127,
        reason: format!("agentic: cannot start {}: {err}", program.to_string_lossy()),
    }
}

#[cfg(not(unix))]
fn exec(program: &OsString, _rest: &[OsString]) -> NotStarted {
    NotStarted {
        code: 126,
        reason: format!(
            "agentic: starting {} this way is not supported on this platform yet",
            program.to_string_lossy()
        ),
    }
}
