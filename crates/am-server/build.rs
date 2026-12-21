//! Story 5.1: the UI is embedded from `web/dist` (assets.rs). Cargo does not
//! track a folder the embed macro lists, so a new UI build is declared here:
//! the crate is rebuilt when anything in `web/dist` changes.
#![forbid(unsafe_code)]

fn main() {
    println!("cargo:rerun-if-changed=../../web/dist");
}
