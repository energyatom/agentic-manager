//! The extract child's command (story 4.6, AD-30, AD-13): `agentic
//! __exec-clean <agentic> __extract`, so the child starts with descriptors
//! 0, 1 and 2 only. The `Extractor` adds the empty environment, the fresh
//! working folder and the caps. Story 16 starts it from the App-Sandboxed
//! `agentic-extract` copy on macOS instead.

/// The mode `main` hands to `am_extract::child::main` before anything else.
pub const EXTRACT: &str = "__extract";

/// The command for `agentic`, the program at `exe`.
pub fn command_for(exe: std::path::PathBuf) -> am_extract::ChildCommand {
    am_extract::ChildCommand {
        program: exe.clone(),
        args: vec![
            am_mcp::EXEC_CLEAN.into(),
            exe.into_os_string(),
            EXTRACT.into(),
        ],
    }
}

/// The command for the running `agentic` binary.
pub fn command() -> std::io::Result<am_extract::ChildCommand> {
    Ok(command_for(std::env::current_exe()?))
}
