//! `agentic-extract __extract`: the text extractor's child (story 4.6,
//! AD-30, AD-13), its own small binary beside `agentic` (owner,
//! 2026-12-13). It answers one request on stdin and stdout and exits;
//! nothing else (no runtime, no logger, no project) starts in it. Any
//! other command line is refused with exit code 2 and no answer, so a
//! bare start never reads stdin (`am_extract::child::run_binary`).
//! `agentic` starts it through `agentic __exec-clean`
//! (`am_app::extract::isolated_command`); on macOS story 4.16 signs it into
//! the App Sandbox (`xtask sign-helpers`; its Info.plist is embedded by
//! am-app's `build.rs`), and the same binary answers the sandbox
//! self-test's `__isolation-check`. am-e2e's `src/bin/extract_child.rs`, the rule_14
//! tests' build of it, has the same code.
//!
//! DR-345 (AD-30, owner 2026-12-13): this is the only binary whose
//! allocator counts. Every heap allocation is checked against
//! `am_extract::CHILD_HEAP_LIMIT` from the first one, before `main`; the
//! `agentic` server keeps the system allocator. `xtask check-forbid`
//! refuses `#[global_allocator]` in any other file but the test build.
#![forbid(unsafe_code)]

#[global_allocator]
static HEAP: am_extract::Heap = am_extract::child_heap();

fn main() {
    std::process::exit(am_extract::child::run_binary(&HEAP));
}
