//! The extract child for the trust tests (story 4.6, AD-30): the same body
//! as am-app's `agentic-extract` binary (`am_extract::child::run_binary`,
//! so started as `extract_child __extract`), built in this package so
//! am-e2e's tests can start it (`CARGO_BIN_EXE_extract_child`; a test
//! binary cannot be the child, because libtest writes to stdout, the
//! child's answer channel). am-app's `tests/extract_cli.rs` proves the real
//! `agentic __exec-clean <dir>/agentic-extract __extract` chain.
#![forbid(unsafe_code)]

fn main() {
    std::process::exit(am_extract::child::run_binary());
}
