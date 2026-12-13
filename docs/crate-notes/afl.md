# afl 0.19.2 (fuzz/ only)

Pinned `=0.19.2` in `fuzz/Cargo.toml` alone (Apache-2.0; its only
dependency is `home`, build-time, MIT OR Apache-2.0). `fuzz/` is its own
crate outside the workspace, never built by `just check` and never shipped
(owner, 2026-12-13).

- Each target calls the function `afl::fuzz(true, |data| ...)`, not the
  `fuzz!` macro, so that `#![forbid(unsafe_code)]` holds in the targets.
- It links only under `cargo afl build` (cargo-afl 0.19.2, installed in the
  nightly CI job, never on a developer Mac). `cargo check` works anywhere.
- `fuzz/Cargo.lock` was seeded from the workspace's lock (the workspace
  pins serde 1.0.229, which is yanked, so a fresh lock cannot resolve).
  When am-extract's dependencies change, copy the workspace lock into
  `fuzz/` again and run `cargo metadata` there to prune it.
- Why not libfuzzer-sys: its licence is "(MIT OR Apache-2.0) AND NCSA", and
  NCSA is not on the allow-list (AGENTS.md); adding it needs the owner.
