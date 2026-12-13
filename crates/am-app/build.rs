//! Story 4.16 (AD-13): on macOS, embed `macos/agentic-extract-Info.plist`
//! in the `agentic-extract` binary (a `__TEXT,__info_plist` section). An
//! unbundled tool signed into the App Sandbox dies at launch without one
//! (SIGTRAP before `main`); its CFBundleIdentifier names the sandbox
//! container and matches the identifier `xtask sign-helpers` signs with.
//! Nothing else is linked differently, and `agentic` is untouched.
#![forbid(unsafe_code)]

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=macos/agentic-extract-Info.plist");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
        println!(
            "cargo:rustc-link-arg-bin=agentic-extract=-Wl,-sectcreate,__TEXT,__info_plist,{dir}/macos/agentic-extract-Info.plist"
        );
    }
}
