//! Story 2.5 (matrix rows 21 and 26, owner Q5(a)): the `leak-scan`
//! command, the scanner of `am_testkit::leak_scan` as the owner runs it
//! with `just leak-scan` over their real folders after the review's
//! real-key step (R7):
//!
//! ```text
//! security find-generic-password -s agentic-manager -a anthropic -w \
//!   | just leak-scan --needle-stdin <folders…>
//! ```
//!
//! The needle arrives only on stdin (one trailing newline trimmed), never
//! on the command line, in the environment or in a file. The command only
//! reads; it prints one line per finding (the path relative to `~`, the
//! byte offset and the form) and a summary of counts, never a value nor
//! any piece of it; it exits 0 when clean, 1 on a finding and 2 on bad
//! usage. `--patterns-only` runs the key-shape pass alone, with no needle
//! (the fallback with no Keychain dialog, Q5(b)). The scanner and the
//! command are test tooling in am-testkit, in no `agentic` binary
//! (`xtask/tests/release_deps.rs`), and `just check` never runs the
//! recipe.
//!
//! Canary values only; this test never reads the Keychain. Written first
//! (tester, 2026-11-25): red because the `leak-scan` binary does not
//! exist.
#![forbid(unsafe_code)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A needle with no known shape (test-only).
const KEY_C: &str = "c25plainC-7f3a9e1b2c4d5e6f708192a3b4c5d6e7";
/// Key-shaped (an Anthropic key's prefix), test-only.
const KEY_A: &str = "sk-ant-api03-c25canaryA-0123456789abcdefABCDEF";

/// A folder of its own under the system's temporary folder, removed when
/// the test ends (am-testkit has no tempfile dev-dependency).
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "am-testkit-leak-scan-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Temp(path.canonicalize().unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Writes `bytes` at `rel`, making its folders.
    fn plant(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `leak-scan <args>` with `HOME` at `home` and `stdin` piped in.
fn leak_scan(home: &Path, args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_leak-scan"))
        .args(args)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the leak-scan binary runs");
    // The command may stop before reading: a closed pipe is fine.
    let _ = child.stdin.take().unwrap().write_all(stdin);
    child.wait_with_output().unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Standard base64 with padding (written here, apart from the scanner).
fn base64_std(bytes: &[u8]) -> String {
    const STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(STD[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// No piece of `key` is in `printed`: not whole, not as any 16-character
/// fragment, not as its base64 or hex.
fn assert_never_printed(printed: &str, key: &str) {
    let chars: Vec<char> = key.chars().collect();
    let mut pieces: Vec<String> = chars
        .windows(16)
        .map(|w| w.iter().collect::<String>())
        .collect();
    pieces.push(key.to_string());
    pieces.push(base64_std(key.as_bytes())[..20].to_string());
    pieces.push(hex(key.as_bytes())[..20].to_string());
    for piece in pieces {
        assert!(
            !printed.contains(&piece),
            "the command printed a piece of the needle"
        );
    }
}

/// Rows 21 and 26: the needle comes from stdin and is never printed. A
/// folder holding it (as base64) is a finding: exit 1, the file named
/// relative to `~` with its offset and form, and a summary of counts. A
/// clean folder: exit 0 and zero findings. `--patterns-only` finds a key
/// shape with no needle. Bad usage (no folder, no needle and no
/// `--patterns-only`, an empty needle, a folder that does not exist) is
/// exit 2. The justfile's `leak-scan` recipe runs this binary and `check`
/// does not run it.
#[test]
fn the_command_reads_the_needle_from_stdin_and_never_prints_it() {
    let home = Temp::new("home");
    let found = home.plant(
        "scanned/runtime/state.db",
        format!("header {} footer", base64_std(KEY_C.as_bytes())).as_bytes(),
    );
    home.plant("scanned/config/company.yaml", b"name: Example\n");
    home.plant("clean/notes.txt", b"nothing secret here\n");
    home.plant(
        "shaped/logs/agentic.log",
        format!("{{\"echo\":\"{KEY_A}\"}}\n").as_bytes(),
    );
    let scanned = home.path().join("scanned");
    let clean = home.path().join("clean");
    let shaped = home.path().join("shaped");
    let needle = format!("{KEY_C}\n");

    // A finding.
    let out = leak_scan(
        home.path(),
        &["--needle-stdin", scanned.to_str().unwrap()],
        needle.as_bytes(),
    );
    let printed = text(&out);
    assert_eq!(out.status.code(), Some(1), "a finding exits 1: {printed}");
    let rel = found
        .strip_prefix(home.path())
        .unwrap()
        .display()
        .to_string();
    assert!(
        printed.contains(&format!("~/{rel}")),
        "the file, relative to ~: {printed}"
    );
    assert!(printed.contains("base64"), "the form: {printed}");
    assert!(printed.contains("offset"), "the offset: {printed}");
    assert!(
        printed.contains("2 files"),
        "the count of files read: {printed}"
    );
    assert!(printed.contains("1 finding"), "the summary: {printed}");
    assert!(
        !printed.contains(home.path().to_str().unwrap()),
        "paths are relative to ~: {printed}"
    );
    assert_never_printed(&printed, KEY_C);

    // Clean.
    let out = leak_scan(
        home.path(),
        &["--needle-stdin", clean.to_str().unwrap()],
        needle.as_bytes(),
    );
    let printed = text(&out);
    assert_eq!(out.status.code(), Some(0), "clean exits 0: {printed}");
    assert!(printed.contains("0 findings"), "{printed}");
    assert_never_printed(&printed, KEY_C);

    // Key shapes only, no needle (and nothing read from stdin).
    let out = leak_scan(
        home.path(),
        &["--patterns-only", shaped.to_str().unwrap()],
        b"",
    );
    let printed = text(&out);
    assert_eq!(out.status.code(), Some(1), "{printed}");
    assert!(printed.contains("key-shape"), "{printed}");
    assert!(printed.contains("~/shaped/logs/agentic.log"), "{printed}");
    assert_never_printed(&printed, KEY_A);
    let out = leak_scan(
        home.path(),
        &["--patterns-only", clean.to_str().unwrap()],
        b"",
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));

    // Bad usage.
    let missing = home.path().join("no-such-folder");
    for (what, args, stdin) in [
        ("no folder", vec!["--needle-stdin"], needle.as_bytes()),
        (
            "no needle and no --patterns-only",
            vec![clean.to_str().unwrap()],
            b"".as_slice(),
        ),
        (
            "an empty needle",
            vec!["--needle-stdin", clean.to_str().unwrap()],
            b"\n".as_slice(),
        ),
        (
            "a folder that does not exist",
            vec!["--needle-stdin", missing.to_str().unwrap()],
            needle.as_bytes(),
        ),
        (
            "both modes",
            vec!["--needle-stdin", "--patterns-only", clean.to_str().unwrap()],
            needle.as_bytes(),
        ),
    ] {
        let out = leak_scan(home.path(), &args, stdin);
        let printed = text(&out);
        assert_eq!(out.status.code(), Some(2), "{what}: {printed}");
        assert_never_printed(&printed, KEY_C);
    }

    // The recipe.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let justfile = std::fs::read_to_string(root.join("justfile")).unwrap();
    let mut lines = justfile.lines().skip_while(|l| {
        !l.split_once(':')
            .is_some_and(|(head, _)| head.split_whitespace().next() == Some("leak-scan"))
    });
    assert!(
        lines.next().is_some(),
        "the justfile has a leak-scan recipe"
    );
    let body: Vec<&str> = lines
        .take_while(|l| l.starts_with(' ') || l.starts_with('\t'))
        .collect();
    assert!(
        body.iter()
            .any(|l| l.contains("-p am-testkit") && l.contains("--bin leak-scan")),
        "it runs this binary: {body:?}"
    );
    let check = justfile
        .lines()
        .find_map(|l| l.strip_prefix("check:"))
        .expect("a check recipe");
    assert!(
        !check.split_whitespace().any(|w| w == "leak-scan"),
        "just check never scans the owner's folders: {check}"
    );
}

/// Story 2.5, review round 1, I5 (manager's triage, 2026-11-26): a root
/// given as a symlink to a folder is scanned (the root itself is followed;
/// round 1 skipped it and reported "0 findings", exit 0), and a root that
/// yields no file is refused with exit 2 (alone or beside a root with
/// files, and a symlink to an empty folder too). The summary prints a file
/// count per root, on a line that names the root (relative to `~`). The
/// library scans the symlinked root too. Written first (tester,
/// 2026-11-26).
#[test]
fn a_symlinked_root_is_scanned_and_an_empty_root_is_refused() {
    use am_testkit::leak_scan::{Needle, Scanner};
    use std::os::unix::fs::symlink;

    let home = Temp::new("roots");
    home.plant(
        "real/runtime/state.db",
        format!("row {KEY_C} end").as_bytes(),
    );
    home.plant("real/config/company.yaml", b"name: Example\n");
    home.plant("other/notes.txt", b"nothing secret here\n");
    std::fs::create_dir(home.path().join("empty")).unwrap();
    let link = home.path().join("link");
    symlink(home.path().join("real"), &link).unwrap();
    let empty_link = home.path().join("empty-link");
    symlink(home.path().join("empty"), &empty_link).unwrap();
    let other = home.path().join("other");
    let empty = home.path().join("empty");
    let needle = format!("{KEY_C}\n");

    // The library.
    let report = Scanner::new(vec![Needle::new(KEY_C)])
        .scan_paths(std::slice::from_ref(&link))
        .unwrap();
    assert_eq!(
        report.files.len(),
        2,
        "both files under the link: {report:?}"
    );
    assert!(
        !report.findings.is_empty(),
        "the canary is found: {report:?}"
    );

    // The command, with a count per root.
    let out = leak_scan(
        home.path(),
        &[
            "--needle-stdin",
            link.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
        needle.as_bytes(),
    );
    let printed = text(&out);
    assert_eq!(out.status.code(), Some(1), "the canary is found: {printed}");
    assert!(
        printed
            .lines()
            .any(|l| (l.contains("~/link") || l.contains("~/real")) && l.contains("2 files")),
        "a count for the symlinked root: {printed}"
    );
    assert!(
        printed
            .lines()
            .any(|l| l.contains("~/other") && l.contains("1 file")),
        "a count for the other root: {printed}"
    );
    assert_never_printed(&printed, KEY_C);

    // A root that yields no file.
    for (what, args) in [
        (
            "an empty root",
            vec!["--needle-stdin", empty.to_str().unwrap()],
        ),
        (
            "an empty root beside one with files",
            vec![
                "--needle-stdin",
                other.to_str().unwrap(),
                empty.to_str().unwrap(),
            ],
        ),
        (
            "a symlink to an empty folder",
            vec!["--needle-stdin", empty_link.to_str().unwrap()],
        ),
        (
            "an empty root, patterns only",
            vec!["--patterns-only", empty.to_str().unwrap()],
        ),
    ] {
        let stdin = if args[0] == "--needle-stdin" {
            needle.as_bytes()
        } else {
            b"".as_slice()
        };
        let out = leak_scan(home.path(), &args, stdin);
        let printed = text(&out);
        assert_eq!(out.status.code(), Some(2), "{what}: {printed}");
        assert_never_printed(&printed, KEY_C);
    }
}

/// Story 4.49 (AD-17; DR-421): a masked key (its start and end with `*`,
/// `.` or `…` between), as a provider echoes it, is a finding of its own,
/// counted apart: by its shape with no needle, and by the needle's own
/// start and end when it has no known shape. The report prints no part of
/// it, a file name that holds one included. A clean file passes, and so
/// does one with ordinary asterisks and dots.
#[test]
fn a_masked_key_fragment_is_found_and_never_printed() {
    let home = Temp::new("masked");
    home.plant(
        "shaped/logs/agentic.log",
        "bad key sk-proj-Q7z********w9Kx\nbad key sk-ant-Q7z...w9Kx\nbad key hf_Q7z…w9Kx\n"
            .as_bytes(),
    );
    home.plant("plain/log.txt", b"bad key c25p****d6e7, or c25plai...d6e7");
    home.plant("named/sk-Q7z...w9Kx.txt", b"sk-Q7z...w9Kx");
    home.plant(
        "clean/notes.txt",
        "*** a rule ***\nwait...what… sk-... 1..........2 ****abcd\n".as_bytes(),
    );
    let at = |name: &str| home.path().join(name).to_str().unwrap().to_string();
    let needle = format!("{KEY_C}\n");
    for (folder, flag, code, summary) in [
        (
            "shaped",
            "--patterns-only",
            1,
            "key shapes: 0 findings; masked fragments: 3 findings",
        ),
        (
            "shaped",
            "--needle-stdin",
            1,
            "needle (from stdin): 0 findings; key shapes: 0 findings; masked fragments: 3 findings",
        ),
        (
            "plain",
            "--needle-stdin",
            1,
            "needle (from stdin): 0 findings; key shapes: 0 findings; masked fragments: 2 findings",
        ),
        ("named", "--patterns-only", 1, "masked fragments: 1 finding"),
        (
            "clean",
            "--needle-stdin",
            0,
            "needle (from stdin): 0 findings; key shapes: 0 findings; masked fragments: 0 findings",
        ),
    ] {
        let out = leak_scan(home.path(), &[flag, &at(folder)], needle.as_bytes());
        let printed = text(&out);
        assert_eq!(out.status.code(), Some(code), "{folder} {flag}: {printed}");
        assert!(printed.contains(summary), "{folder} {flag}: {printed}");
        for piece in ["Q7z", "w9Kx", "c25p", "d6e7", "****"] {
            assert!(!printed.contains(piece), "{folder} {flag}: {printed}");
        }
        if folder == "shaped" {
            for offset in [8, 40, 66] {
                assert!(
                    printed.contains(&format!("offset {offset}, masked fragment")),
                    "{printed}"
                );
            }
        }
    }
}

/// Story 4.49: a file is read 8 MiB at a time; a masked fragment that lies
/// across the end of one chunk is found once, at its place.
#[test]
fn a_masked_fragment_across_a_chunk_boundary_is_found_once() {
    use am_testkit::leak_scan::{Needle, Scanner};
    const CHUNK: usize = 8 * 1024 * 1024;
    let home = Temp::new("masked-chunk");
    for (n, at) in [CHUNK - 12, CHUNK - 64 * 1024 - 12].into_iter().enumerate() {
        for (m, fragment) in ["sk-proj-Q7z****w9Kx", "c25plai......d6e7"]
            .into_iter()
            .enumerate()
        {
            let mut bytes = vec![b' '; at];
            bytes.extend_from_slice(fragment.as_bytes());
            bytes.extend_from_slice(&vec![b'\n'; 1024 * 1024]);
            let file = home.plant(&format!("{n}-{m}/state.db"), &bytes);
            let report = Scanner::new(vec![Needle::new(KEY_C)])
                .scan_paths(&[file])
                .unwrap();
            let found: Vec<(u64, &str)> = report
                .findings
                .iter()
                .map(|f| (f.offset, f.form.name()))
                .collect();
            assert_eq!(found, vec![(at as u64, "masked fragment")]);
        }
    }
}

/// Story 4.49, review round 1 (medium 1, low 3): a fragment masked with a
/// run of one `x`, `X`, `-` or `_`, and one straight after an escape, are
/// found; ordinary runs of those are not.
#[test]
fn a_fragment_masked_with_a_key_character_or_after_an_escape_is_found() {
    let home = Temp::new("token-masked");
    home.plant(
        "shaped/log.txt",
        b"sk-Q7zxxxxxxxxw9Kx\nsk-Q7z--------w9Kx\nsk-Q7z____w9Kx\n\\u003csk-Q7z***w9Kx\n%3Dsk-Q7z***w9Kx\n",
    );
    home.plant(
        "plain/log.txt",
        b"c25pxxxxxxxxd6e7, c25pXXXd6e7, %3Dc25p---d6e7",
    );
    home.plant(
        "clean/notes.md",
        b"---\nname: x\n---\n| --- | --- |\n____ xxxxxxxx a---b sk-xxxxxxxx\n",
    );
    let at = |name: &str| home.path().join(name).to_str().unwrap().to_string();
    let needle = format!("{KEY_C}\n");
    for (folder, flag, code, summary) in [
        (
            "shaped",
            "--patterns-only",
            1,
            "masked fragments: 5 findings",
        ),
        (
            "shaped",
            "--needle-stdin",
            1,
            "masked fragments: 5 findings",
        ),
        ("plain", "--needle-stdin", 1, "masked fragments: 3 findings"),
        ("clean", "--needle-stdin", 0, "masked fragments: 0 findings"),
    ] {
        let out = leak_scan(home.path(), &[flag, &at(folder)], needle.as_bytes());
        let printed = text(&out);
        assert_eq!(out.status.code(), Some(code), "{folder} {flag}: {printed}");
        assert!(printed.contains(summary), "{folder} {flag}: {printed}");
        for piece in ["Q7z", "w9Kx", "c25p", "d6e7"] {
            assert!(!printed.contains(piece), "{folder} {flag}: {printed}");
        }
    }
}

/// Story 4.49, review round 1 (medium 2): a key pasted where a folder
/// belongs is not repeated, whichever folder it is and whatever the mode.
/// It has no known shape, so nothing would hide it.
#[test]
fn a_folder_that_does_not_exist_is_never_repeated() {
    const PASTED: &str = "q7zplain-canary-w9kx";
    let home = Temp::new("missing");
    home.plant("clean/notes.txt", b"nothing secret here\n");
    let clean = home.path().join("clean").to_str().unwrap().to_string();
    for args in [
        vec!["--patterns-only", PASTED],
        vec!["--needle-stdin", PASTED],
        vec!["--patterns-only", &clean, PASTED],
        vec![PASTED, "--needle-stdin", &clean],
    ] {
        let out = leak_scan(home.path(), &args, b"some-needle-value\n");
        let printed = text(&out);
        assert_eq!(out.status.code(), Some(2), "{printed}");
        assert!(!printed.contains(PASTED), "{printed}");
        assert!(printed.contains("does not exist"), "{printed}");
    }
}

/// Story 4.49: `--needle=<key>` typed by mistake is not repeated.
#[test]
fn an_unknown_option_is_never_repeated() {
    let home = Temp::new("usage");
    for typed in [format!("--needle={KEY_C}"), format!("--{KEY_C}")] {
        let out = leak_scan(home.path(), &[&typed, "x"], b"");
        let printed = text(&out);
        assert_eq!(out.status.code(), Some(2), "{printed}");
        assert_never_printed(&printed, KEY_C);
        assert!(!printed.contains("--needle="), "{printed}");
    }
}

/// Story 2.5, review round 2, R4 (manager's triage, 2026-11-26): a scan
/// that has a finding exits 1 even when another root holds no file (a
/// finding is never reported as bad usage); the empty root is still named
/// with its count of 0 files, and the finding is printed. Written first
/// (tester, 2026-11-26).
#[test]
fn a_finding_beside_an_empty_root_exits_one() {
    let home = Temp::new("finding-and-empty");
    home.plant(
        "found/runtime/state.db",
        format!("row {KEY_C} end").as_bytes(),
    );
    std::fs::create_dir(home.path().join("empty")).unwrap();
    let found = home.path().join("found");
    let empty = home.path().join("empty");

    let out = leak_scan(
        home.path(),
        &[
            "--needle-stdin",
            found.to_str().unwrap(),
            empty.to_str().unwrap(),
        ],
        format!("{KEY_C}\n").as_bytes(),
    );
    let printed = text(&out);
    assert_eq!(out.status.code(), Some(1), "a finding exits 1: {printed}");
    assert!(
        printed
            .lines()
            .any(|l| l.contains("~/empty") && l.contains("0 files")),
        "the empty root is named with its count: {printed}"
    );
    assert!(
        printed.contains("~/found/runtime/state.db"),
        "the finding is printed: {printed}"
    );
    assert_never_printed(&printed, KEY_C);
}
