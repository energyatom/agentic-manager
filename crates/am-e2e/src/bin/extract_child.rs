//! The extract child for the trust tests (story 4.6, AD-30): exactly what
//! `agentic __extract` runs, `am_extract::child::main`, built as its own
//! small binary so am-e2e's tests can start it (`CARGO_BIN_EXE_extract_child`;
//! a test binary cannot be the child, because libtest writes to stdout, the
//! child's answer channel). am-app's `tests/extract_cli.rs` proves the real
//! `agentic __exec-clean <agentic> __extract` chain.
#![forbid(unsafe_code)]

fn main() {
    std::process::exit(am_extract::child::main());
}
