//! `agentic-extract __extract`: the text extractor's child (story 4.6,
//! AD-30, AD-13), its own small binary beside `agentic` (owner,
//! 2026-12-13). It answers one request on stdin and stdout and exits;
//! nothing else (no runtime, no logger, no project) starts in it. Any
//! other command line is refused with exit code 2 and no answer, so a
//! bare start never reads stdin (`am_extract::child::run_binary`).
//! `agentic` starts it through `agentic __exec-clean`
//! (`am_app::extract::command`); story 16 signs it with the App Sandbox
//! entitlement on macOS. am-e2e's `src/bin/extract_child.rs`, the rule_14
//! tests' build of it, has the same body.
#![forbid(unsafe_code)]

fn main() {
    std::process::exit(am_extract::child::run_binary());
}
