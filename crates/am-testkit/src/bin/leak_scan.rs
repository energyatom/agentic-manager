//! `leak-scan` (story 2.5, owner Q5; matrix rows 21 and 26): the canary
//! leak scan over real folders, as the owner runs it with `just leak-scan`
//! after the review's real-key step:
//!
//! ```text
//! security find-generic-password -s agentic-manager -a anthropic -w \
//!   | just leak-scan --needle-stdin <folders…>
//! just leak-scan --patterns-only <folders…>
//! ```
//!
//! The needle arrives only on stdin (one trailing newline trimmed), never on
//! the command line, in the environment or in a file. The command only
//! reads; it prints one line per finding (the path relative to `~`, the
//! byte offset and the form) and a summary of counts, never a value nor any
//! piece of it. It prints each root (a symlink given as a root is
//! followed) with its count of files. Exit 1 on a finding (also beside an
//! empty root), 2 on bad usage, a folder that cannot be read or (with no
//! finding) a root that holds no file, and 0 when clean. Test tooling: in no `agentic` binary, and
//! `just check` never runs it.
#![forbid(unsafe_code)]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use am_testkit::leak_scan::{Form, Needle, Scanner};

const USAGE: &str = "usage: leak-scan --needle-stdin <folder>... | leak-scan --patterns-only <folder>...\n  --needle-stdin reads the value to look for from stdin (one trailing newline trimmed); it is never printed\n  --patterns-only looks for key shapes alone, with no value";

fn usage(why: &str) -> ExitCode {
    eprintln!("{USAGE}");
    eprintln!("leak-scan: {why}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let needle_stdin = args.iter().any(|a| a == "--needle-stdin");
    let patterns_only = args.iter().any(|a| a == "--patterns-only");
    // Story 4.49: what was typed is not repeated (`--needle=<key>`).
    if args
        .iter()
        .any(|a| a.starts_with('-') && *a != "--needle-stdin" && *a != "--patterns-only")
    {
        return usage(
            "an option is unknown; it is not repeated here, as it may hold a key. The value to look for is given only on stdin",
        );
    }
    if needle_stdin == patterns_only {
        return usage("give exactly one of --needle-stdin and --patterns-only");
    }
    let folders: Vec<PathBuf> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .collect();
    if folders.is_empty() {
        return usage("give one or more folders to scan");
    }
    // Story 4.49, review round 1: nor is a folder that is not there, which
    // may be a key pasted in its place.
    if folders
        .iter()
        .any(|f| std::fs::symlink_metadata(f).is_err())
    {
        return usage(
            "a folder given does not exist; it is not repeated here, as it may be a key pasted in its place",
        );
    }
    let scanner = if needle_stdin {
        let mut bytes = Vec::new();
        if std::io::stdin().read_to_end(&mut bytes).is_err() {
            return usage("stdin cannot be read");
        }
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
        }
        let Ok(value) = String::from_utf8(bytes) else {
            return usage("the value on stdin is not text");
        };
        if value.is_empty() {
            return usage("the value on stdin is empty");
        }
        Scanner::new(vec![Needle::new(&value)])
    } else {
        Scanner::patterns_only()
    };
    let report = match scanner.scan_paths(&folders) {
        Ok(report) => report,
        Err(e) => {
            eprintln!(
                "leak-scan: a file or folder cannot be read ({}); the scan is incomplete",
                e.kind()
            );
            return ExitCode::from(2);
        }
    };
    // Each root and what it holds (review round 1, I5): a root that holds
    // no file is never taken for a clean one.
    let mut empty = Vec::new();
    for (root, count) in &report.roots {
        let holds = match count {
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        };
        println!("root: {}: {holds}", shown(root, &scanner));
        if *count == 0 {
            empty.push(shown(root, &scanner));
        }
    }
    for f in &report.findings {
        println!(
            "finding: {}, offset {}, {}",
            shown(&f.path, &scanner),
            f.offset,
            f.form
        );
    }
    let of = |form: Form| report.findings.iter().filter(|f| f.form == form).count();
    let (shapes, masked) = (of(Form::KeyShape), of(Form::Masked));
    let needle = report.findings.len() - shapes - masked;
    let what = if needle_stdin {
        format!("needle (from stdin): {}; ", findings(needle))
    } else {
        String::new()
    };
    let files = match report.files.len() {
        1 => "1 file".to_string(),
        n => format!("{n} files"),
    };
    println!(
        "{files}, {:.1} MB read; {what}key shapes: {}; masked fragments: {}",
        report.bytes as f64 / 1_000_000.0,
        findings(shapes),
        findings(masked)
    );
    if !empty.is_empty() {
        eprintln!(
            "leak-scan: {} holds no file to read, so the scan cannot say it is clean; give the folders that hold the app's files",
            empty.join(", ")
        );
    }
    // A finding is the answer whatever else is wrong (review round 2, R4).
    if !report.findings.is_empty() {
        ExitCode::from(1)
    } else if !empty.is_empty() {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

fn findings(n: usize) -> String {
    if n == 1 {
        "1 finding".to_string()
    } else {
        format!("{n} findings")
    }
}

/// `path` relative to `~` when it is under HOME; a path that itself holds
/// a piece of the needle, a key shape or a masked fragment is never
/// printed.
fn shown(path: &Path, scanner: &Scanner) -> String {
    let text = home_relative(path);
    if !scanner.scan_bytes(text.as_bytes()).is_empty() {
        return "(a path that itself holds a finding; not shown)".to_string();
    }
    text
}

fn home_relative(path: &Path) -> String {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return path.display().to_string();
    };
    let paths = [Some(path.to_path_buf()), path.canonicalize().ok()];
    let homes = [Some(home.clone()), home.canonicalize().ok()];
    for p in paths.iter().flatten() {
        for h in homes.iter().flatten() {
            if let Ok(rest) = p.strip_prefix(h) {
                return format!("~/{}", rest.display());
            }
        }
    }
    path.display().to_string()
}
