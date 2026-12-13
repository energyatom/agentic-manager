//! `agentic-extract __extract` (AD-30, AD-13): the child side, the whole
//! of the `agentic-extract` binary (am-app `src/bin/agentic-extract.rs`). It reads one request
//! from stdin (a JSON header line, then exactly `len` raw input bytes),
//! parses under the request's caps, and writes one JSON answer line to
//! stdout: `{"ok": <Output>}` or `{"refused": <Refusal>}`. It opens no file,
//! no socket and no other descriptor of its own, reads no environment and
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

use std::io::{BufRead, Read, Write};

use serde::{Deserialize, Serialize};

use crate::{CHILD_HEAP_LIMIT, ExtractCaps, ExtractKind, Heap, Output, Refusal, parse};

/// The request header the parent writes before the input bytes.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Header {
    pub(crate) v: u32,
    pub(crate) kind: ExtractKind,
    pub(crate) caps: ExtractCaps,
    pub(crate) len: u64,
}

/// The one answer line.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Answer {
    #[serde(rename = "ok")]
    Ok(Output),
    #[serde(rename = "refused")]
    Refused(Refusal),
}

pub(crate) const VERSION: u32 = 1;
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
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_deref() != Some(std::ffi::OsStr::new(MODE)) || args.next().is_some() {
        eprintln!("agentic-extract: started by agentic only (agentic-extract __extract)");
        return WRONG_COMMAND_LINE;
    }
    main(heap)
}

/// The exit code of a child whose heap limit could not be set.
pub const HEAP_NOT_SET: i32 = 5;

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
    let answer = serve(&mut stdin.lock(), &mut caps);
    let mut out = std::io::stdout().lock();
    let mut line = match serde_json::to_string(&answer) {
        Ok(l) => l,
        Err(_) => return 3,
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
            Err(_) => return 3,
        };
    }
    match out
        .write_all(line.as_bytes())
        .and_then(|_| out.write_all(b"\n"))
        .and_then(|_| out.flush())
    {
        Ok(()) => 0,
        Err(_) => 4,
    }
}

fn bad(reason: &str) -> Answer {
    Answer::Refused(Refusal::ChildFailed {
        reason: reason.into(),
    })
}

/// Read one request from `input` and answer it.
pub(crate) fn serve(input: &mut dyn BufRead, caps: &mut Option<ExtractCaps>) -> Answer {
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
    match std::panic::catch_unwind(|| parse(header.kind, &header.caps, &bytes)) {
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
    #[test]
    fn a_heap_that_is_not_the_allocator_fails_closed() {
        static NOT_THE_ALLOCATOR: Heap = crate::unlimited_heap();
        assert_eq!(arm(&NOT_THE_ALLOCATOR), Err(()));
        assert_eq!(NOT_THE_ALLOCATOR.limit(), CHILD_HEAP_LIMIT as usize);
    }
}
