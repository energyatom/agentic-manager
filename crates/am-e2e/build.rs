//! Story 4.16 (AD-13): on macOS, embed am-app's
//! `macos/agentic-extract-Info.plist` in `extract_child`, the test build of
//! the extract helper, exactly as am-app's build script does for
//! `agentic-extract`, so the sandbox trust tests can sign and run it.
#![forbid(unsafe_code)]

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../am-app/macos/agentic-extract-Info.plist");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
        println!(
            "cargo:rustc-link-arg-bin=extract_child=-Wl,-sectcreate,__TEXT,__info_plist,{dir}/../am-app/macos/agentic-extract-Info.plist"
        );
    }
}
