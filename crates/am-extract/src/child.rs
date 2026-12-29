//! `agentic-extract __extract` (AD-30, AD-13): the child side, the whole
//! of the `agentic-extract` binary (am-app `src/bin/agentic-extract.rs`). It reads one request
//! from stdin (a JSON header line, then exactly `len` raw input bytes),
//! parses under the request's caps, and writes one JSON answer line to
//! stdout: `{"ok": <Output>}` or `{"refused": <Refusal>}`. In this mode it
//! opens no file, no socket and no other descriptor of its own, reads no environment and
//! writes nothing else. A panic inside a parser is caught and answered as
//! a refusal; anything worse ends the process, which the parent words as
//! a refusal.
//!
//! The hard heap limit (DR-345): the binary's [`Heap`] holds
//! [`CHILD_HEAP_LIMIT`] from its first allocation ([`crate::child_heap`]);
//! [`main`]'s first act is to set it again and check that this `Heap` is
//! the process's allocator, before it reads anything. If either fails it
//! exits with [`HEAP_NOT_SET`] and no answer: the child never parses
//! without the limit.
//!
//! The isolation check (story 4.16, AD-13): the same binary started as
//! `agentic-extract __isolation-check open <path> | tcp <addr> | udp <addr>`
//! tries that one thing and prints one line of fixed words, `reached <n>`
//! (bytes read, at most 64, never shown; or bytes sent) or `refused <os
//! error>`, then exits 0. It reads no stdin, parses nothing and never
//! prints what it read. The sandbox self-test starts it on a canary file
//! in the app data dir and passes only when the open is refused with EPERM;
//! the trust tests also start it on sockets. [`crate::isolation_probe`] is
//! the parent side.

use std::io::{BufRead, Read, Write};

use serde::{Deserialize, Serialize};

use crate::{CHILD_HEAP_LIMIT, ExtractCaps, ExtractKind, Heap, Output, Refusal, parse_as};

/// The request header the parent writes before the input bytes.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Header {
    pub(crate) v: u32,
    pub(crate) kind: ExtractKind,
    pub(crate) caps: ExtractCaps,
    pub(crate) len: u64,
    /// The charset a web page's response header named.
    #[serde(default)]
    pub(crate) charset: Option<String>,
}

/// The one answer line.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Answer {
    #[serde(rename = "ok")]
    Ok(Output),
    #[serde(rename = "refused")]
    Refused(Refusal),
}

/// The request and answer format; 2 since DR-351 added the text marks, 3
/// since the part-unread mark (owner, 2026-12-14), 4 since web pages (story
/// 12.1), so a helper from another build is refused, never half understood.
/// Public for the trust test that drives the real child (PR 184).
pub const VERSION: u32 = 4;
/// The longest header line the child reads.
const MAX_HEADER: u64 = 64 * 1024;

/// The one argument the `agentic-extract` binary accepts.
pub const MODE: &str = "__extract";

/// The exit code of a binary started with any other command line.
pub const WRONG_COMMAND_LINE: i32 = 2;

/// The whole of the `agentic-extract` binary (and of am-e2e's test build
/// of it): exactly `<binary> __extract` runs [`main`]; any other command
/// line says so on stderr and returns [`WRONG_COMMAND_LINE`] without
/// reading stdin or answering.
pub fn run_binary(heap: &'static Heap) -> i32 {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [mode] if mode == MODE => main(heap),
        [mode, what, arg] if mode == ISOLATION_CHECK => {
            if arm(heap).is_err() {
                return HEAP_NOT_SET;
            }
            isolation_check(what, arg)
        }
        _ => wrong_command_line(),
    }
}

fn wrong_command_line() -> i32 {
    eprintln!("agentic-extract: started by agentic only (agentic-extract __extract)");
    WRONG_COMMAND_LINE
}

/// The helper's second mode (story 4.16): `__isolation-check <what> <arg>`.
pub const ISOLATION_CHECK: &str = "__isolation-check";

/// The most a file probe reads; the count is all it reports.
const PROBE_READ: usize = 64;
/// How long a TCP probe waits for its connection.
const PROBE_CONNECT: std::time::Duration = std::time::Duration::from_secs(5);

/// Try the one thing `what` names and print one line of fixed words.
fn isolation_check(what: &std::ffi::OsStr, arg: &std::ffi::OsStr) -> i32 {
    let addr = || {
        arg.to_str()
            .and_then(|a| a.parse::<std::net::SocketAddr>().ok())
    };
    let line = match what.to_str() {
        Some("open") => probe_open(std::path::Path::new(arg)),
        Some("tcp") => match addr() {
            Some(a) => probe_tcp(a),
            None => return wrong_command_line(),
        },
        Some("udp") => match addr() {
            Some(a) => probe_udp(a),
            None => return wrong_command_line(),
        },
        _ => return wrong_command_line(),
    };
    let mut out = std::io::stdout().lock();
    match writeln!(out, "{line}").and_then(|_| out.flush()) {
        Ok(()) => 0,
        Err(_) => NOT_SENT,
    }
}

/// `refused <os error>`, or `refused 0` for an error without one.
fn refused(e: &std::io::Error) -> String {
    format!("refused {}", e.raw_os_error().unwrap_or(0))
}

fn probe_open(path: &std::path::Path) -> String {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return refused(&e),
    };
    let mut buf = [0u8; PROBE_READ];
    match file.read(&mut buf) {
        Ok(n) => format!("reached {n}"),
        Err(e) => refused(&e),
    }
}

fn probe_tcp(addr: std::net::SocketAddr) -> String {
    match std::net::TcpStream::connect_timeout(&addr, PROBE_CONNECT) {
        Ok(_) => "reached 0".into(),
        Err(e) => refused(&e),
    }
}

fn probe_udp(addr: std::net::SocketAddr) -> String {
    let local: std::net::SocketAddr = if addr.is_ipv4() {
        ([127, 0, 0, 1], 0).into()
    } else {
        (std::net::Ipv6Addr::LOCALHOST, 0).into()
    };
    let socket = match std::net::UdpSocket::bind(local) {
        Ok(s) => s,
        Err(e) => return refused(&e),
    };
    match socket.send_to(b"x", addr) {
        Ok(n) => format!("reached {n}"),
        Err(e) => refused(&e),
    }
}

/// The exit code of a child whose heap limit could not be set.
pub const HEAP_NOT_SET: i32 = 5;
/// Exit code when the answer could not be written as JSON.
pub const ANSWER_NOT_WRITTEN: i32 = 3;
/// Exit code when the mark or the answer could not be sent.
pub const NOT_SENT: i32 = 4;
/// Every code the helper's own `run_binary` returns (a panic that escaped
/// would be Rust's 101; an abort or a kill is a signal, not a code).
pub const EXIT_CODES: [i32; 6] = [
    0,
    WRONG_COMMAND_LINE,
    ANSWER_NOT_WRITTEN,
    NOT_SENT,
    HEAP_NOT_SET,
    101,
];
/// The launcher's (`agentic __exec-clean`) own codes when it could not
/// become the helper: 126 (its descriptors could not be closed), 127 (the
/// exec failed). None is in [`EXIT_CODES`], so either one ending a child
/// before its mark is a launch failure, never the file's.
pub const LAUNCHER_CODES: [i32; 2] = [126, 127];

/// The one byte the child writes on stdout once it has read its whole
/// input and begins on the file, before its answer (PR 184, question 2):
/// a child that ends without it began on nothing, so its end is not the
/// file's.
pub const BEGAN: u8 = 0x06;

/// Set `heap` to the child's limit (a no-op when it already holds it),
/// then check that it is the allocator
/// this process runs on: an allocation must move its count.
pub(crate) fn arm(heap: &Heap) -> Result<(), ()> {
    let limit = usize::try_from(CHILD_HEAP_LIMIT).map_err(|_| ())?;
    heap.set_limit(limit)?;
    if heap.limit() != limit {
        return Err(());
    }
    const PROBE: usize = 64 * 1024;
    let before = heap.allocated();
    let probe: Vec<u8> = std::hint::black_box(Vec::with_capacity(PROBE));
    let during = heap.allocated();
    drop(std::hint::black_box(probe));
    if during >= before.saturating_add(PROBE) {
        Ok(())
    } else {
        Err(())
    }
}

/// Run the child over this process's stdin and stdout, under the hard heap
/// limit set on `heap`, the binary's `#[global_allocator]`; returns the
/// exit code (0 when an answer was written).
pub fn main(heap: &'static Heap) -> i32 {
    if arm(heap).is_err() {
        return HEAP_NOT_SET;
    }
    // A parser panic is answered as a refusal below; keep its message off
    // stderr too (it could quote the input).
    std::panic::set_hook(Box::new(|_| {}));
    let stdin = std::io::stdin();
    let mut caps = None;
    let answer = serve(&mut stdin.lock(), &mut caps, &mut || {
        let mut out = std::io::stdout().lock();
        // A mark that cannot be sent: stop before the parse, so a crash
        // can never follow an unsent mark (it would read as a start
        // failure and be retried).
        if out.write_all(&[BEGAN]).and_then(|_| out.flush()).is_err() {
            std::process::exit(NOT_SENT);
        }
    });
    let mut out = std::io::stdout().lock();
    let mut line = match serde_json::to_string(&answer) {
        Ok(l) => l,
        Err(_) => return ANSWER_NOT_WRITTEN,
    };
    // An answer past the parent's read limit (text heavy with escaped
    // control characters, say) is refused here, in words.
    if let Some(caps) = caps
        && line.len() as u64 > crate::answer_cap(&caps)
    {
        line = match serde_json::to_string(&Answer::Refused(Refusal::ExpandedTooLarge {
            cap: caps.max_expanded_bytes,
        })) {
            Ok(l) => l,
            Err(_) => return ANSWER_NOT_WRITTEN,
        };
    }
    match out
        .write_all(line.as_bytes())
        .and_then(|_| out.write_all(b"\n"))
        .and_then(|_| out.flush())
    {
        Ok(()) => 0,
        Err(_) => NOT_SENT,
    }
}

fn bad(reason: &str) -> Answer {
    Answer::Refused(Refusal::ChildFailed {
        reason: reason.into(),
    })
}

/// Read one request from `input` and answer it.
/// `began` is called once the whole input is read, just before the parse.
pub(crate) fn serve(
    input: &mut dyn BufRead,
    caps: &mut Option<ExtractCaps>,
    began: &mut dyn FnMut(),
) -> Answer {
    let mut line = Vec::new();
    if input.take(MAX_HEADER).read_until(b'\n', &mut line).is_err() || !line.ends_with(b"\n") {
        return bad("the request header was missing or too long");
    }
    let header: Header = match serde_json::from_slice(&line) {
        Ok(h) => h,
        Err(_) => return bad("the request header was not understood"),
    };
    if header.v != VERSION {
        return bad("the request was for another version of the parser");
    }
    *caps = Some(header.caps);
    if header.len > header.caps.max_input_bytes {
        return Answer::Refused(Refusal::TooLarge {
            bytes: header.len,
            cap: header.caps.max_input_bytes,
        });
    }
    let mut bytes = Vec::new();
    if input.take(header.len).read_to_end(&mut bytes).is_err() || bytes.len() as u64 != header.len {
        return bad("the input ended early");
    }
    began();
    let charset = header.charset.as_deref();
    match std::panic::catch_unwind(|| parse_as(header.kind, charset, &header.caps, &bytes)) {
        Ok(Ok(output)) => Answer::Ok(output),
        Ok(Err(refusal)) => Answer::Refused(refusal),
        Err(_) => Answer::Refused(Refusal::Unreadable {
            reason: "the parser failed on this file".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Heap` that is not the process's allocator is caught: the child
    /// would otherwise parse with no limit at all. (Unit tests run on the
    /// system allocator; the trust tests prove the armed limit.)
    /// PR 184 final review (finding 2): every exit code the helper itself
    /// returns differs from the launcher's own 126 and 127 (exec failed),
    /// so the parent can tell a launch failure from the helper's end.
    #[test]
    fn the_helper_never_exits_with_the_launchers_codes() {
        for code in EXIT_CODES {
            assert!(!LAUNCHER_CODES.contains(&code), "{code}");
        }
    }

    /// PR 184 final review: the mark is given only once the whole input
    /// is read: never for a short input or a bad header.
    #[test]
    fn the_mark_comes_only_after_the_whole_input() {
        let header = |len: usize| {
            let h = serde_json::json!({
                "v": VERSION, "kind": ExtractKind::Text,
                "caps": ExtractCaps::default(), "len": len,
            });
            format!("{h}\n").into_bytes()
        };
        let run = |input: Vec<u8>| {
            let mut marked = 0;
            let answer = serve(&mut input.as_slice(), &mut None, &mut || marked += 1);
            (marked, answer)
        };
        let mut whole = header(5);
        whole.extend_from_slice(b"hello");
        let (marked, answer) = run(whole);
        assert_eq!(marked, 1);
        assert!(matches!(answer, Answer::Ok(_)), "{answer:?}");
        let mut short = header(10);
        short.extend_from_slice(b"hello");
        assert_eq!(run(short).0, 0);
        assert_eq!(run(b"not a header\n".to_vec()).0, 0);
    }

    #[test]
    fn a_heap_that_is_not_the_allocator_fails_closed() {
        static NOT_THE_ALLOCATOR: Heap = crate::unlimited_heap();
        assert_eq!(arm(&NOT_THE_ALLOCATOR), Err(()));
        assert_eq!(NOT_THE_ALLOCATOR.limit(), CHILD_HEAP_LIMIT as usize);
    }
}
