//! Logs and the CLI's redacting writers (story 2.5, AD-17; owner Q3(a),
//! 2026-11-25: hand-written on what is linked, no new crate).
//!
//! - [`Logger`] is the `tracing` subscriber. Each event at info or above is
//!   one JSON line (`at`, `level`, `target`, `message`, `fields`) in
//!   `<runtime folder>/logs/agentic.log` once a project is open
//!   ([`Logger::open_file`]): the folder 0700, every file 0600, rotated
//!   past [`ROTATE_AT`] with [`KEPT_FILES`] files kept. Warnings and errors
//!   also go to stderr. Every field, the message included, passes through
//!   the redaction layer (`am_domain::redaction`) before it is encoded. With
//!   no project open there is no file (the app data dir holds no logs,
//!   AD-32).
//! - `main` installs it first ([`install_stderr`], [`install_panic_hook`]);
//!   the file opens when the process opens a project (`serve`, `run` and
//!   `gate`, through [`crate::runtime::open_project`], which calls
//!   [`open_file`]).
//! - [`Redacting`] wraps every CLI command's stdout and stderr, and
//!   [`RedactingTerminal`] the Account commands' terminal, so nothing the
//!   owner reads holds a registered secret or a key shape.
//!
//! Nothing turns redaction off: no setting, flag or environment variable.

use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use am_domain::redaction::{StreamRedactor, redact};
use am_domain::{RuntimeLayout, SecretString, Terminal, TerminalError};
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// The log file in `<runtime folder>/logs/`.
pub const LOG_FILE: &str = "agentic.log";
/// Past this many bytes the log is rolled over.
pub const ROTATE_AT: u64 = 10 * 1024 * 1024;
/// How many log files are kept: `agentic.log` and `agentic.1.log` up to
/// `agentic.4.log`.
pub const KEPT_FILES: usize = 5;

/// The target of the panic hook's event: the hook has printed its line to
/// stderr already, so the logger writes it to the file only.
const PANIC_TARGET: &str = "agentic::panic";

/// The subscriber: stderr always, the log file once a project is open.
/// Clones share both.
#[derive(Clone)]
pub struct Logger {
    inner: Arc<Inner>,
}

struct Inner {
    stderr: Mutex<Box<dyn Write + Send>>,
    file: Mutex<Option<LogFile>>,
    next_span: AtomicU64,
}

/// The open log file and the bytes it holds.
struct LogFile {
    dir: PathBuf,
    file: File,
    size: u64,
}

impl Logger {
    /// A logger that writes warnings and errors to `stderr`, and no file.
    pub fn new(stderr: Box<dyn Write + Send>) -> Logger {
        Logger {
            inner: Arc::new(Inner {
                stderr: Mutex::new(stderr),
                file: Mutex::new(None),
                next_span: AtomicU64::new(0),
            }),
        }
    }

    /// Opens `<runtime folder>/logs/agentic.log` for appending: the folder
    /// is made 0700 (or the one there is used, owner-only), the file 0600;
    /// its size so far counts towards [`ROTATE_AT`].
    ///
    /// Review round 1, N2 (CWE-59): a `logs` folder or an `agentic.log` that
    /// is a symlink is refused, never followed and never chmod'ed.
    pub fn open_file(&self, layout: &RuntimeLayout) -> io::Result<()> {
        let dir = layout.logs();
        private_dir(&dir)?;
        let file = open_private(&dir.join(LOG_FILE))?;
        let size = file.metadata()?.len();
        *lock(&self.inner.file) = Some(LogFile { dir, file, size });
        Ok(())
    }

    fn write_event(&self, event: &Event<'_>) {
        let meta = event.metadata();
        let mut seen = Fields::default();
        event.record(&mut seen);
        let level = level_name(meta.level());
        let message = seen.message.unwrap_or_default();
        if let Some(file) = lock(&self.inner.file).as_mut() {
            let mut line = format!(
                "{{\"at\":{},\"level\":{},\"target\":{},\"message\":{},\"fields\":{{",
                json(&am_store::ts(jiff::Timestamp::now())),
                json(level),
                json(meta.target()),
                json(&message)
            );
            for (n, (name, value)) in seen.fields.iter().enumerate() {
                if n > 0 {
                    line.push(',');
                }
                line.push_str(&json(name));
                line.push(':');
                line.push_str(&value.json());
            }
            line.push_str("}}\n");
            file.write_line(line.as_bytes());
        }
        if *meta.level() <= Level::WARN && meta.target() != PANIC_TARGET {
            let mut line = format!(
                "agentic: {}: {message}",
                if *meta.level() == Level::WARN {
                    "warning"
                } else {
                    "error"
                }
            );
            for (name, value) in &seen.fields {
                line.push_str(&format!(" {name}={}", value.text()));
            }
            // One line, with no control character for the terminal to act
            // on (review round 1, N3): hidden characters, line ends and tabs
            // are written as `\u{XXXX}`.
            let line = am_domain::text::escape_hidden(&redact(&line))
                .0
                .replace('\n', "\\u{000A}")
                .replace('\t', "\\u{0009}");
            let mut stderr = lock(&self.inner.stderr);
            let _ = stderr.write_all(format!("{line}\n").as_bytes());
            let _ = stderr.flush();
        }
    }
}

thread_local! {
    /// Set while this thread writes an event: an event raised meanwhile (a
    /// panic inside the logger, whose hook logs) is dropped, not deadlocked.
    static WRITING: Cell<bool> = const { Cell::new(false) };
}

/// Clears [`WRITING`], also when the write unwinds.
struct Writing;

impl Drop for Writing {
    fn drop(&mut self) {
        WRITING.with(|w| w.set(false));
    }
}

impl Subscriber for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= Level::INFO
    }
    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::INFO)
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(self.inner.next_span.fetch_add(1, Ordering::Relaxed) + 1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        if WRITING.with(|w| w.replace(true)) {
            return;
        }
        let _writing = Writing;
        self.write_event(event);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// One field's value: text (redacted) or a number or bool as written.
enum Value {
    Text(String),
    Literal(String),
}

impl Value {
    fn json(&self) -> String {
        match self {
            Value::Text(text) => json(text),
            Value::Literal(literal) => literal.clone(),
        }
    }
    fn text(&self) -> &str {
        match self {
            Value::Text(text) | Value::Literal(text) => text,
        }
    }
}

/// An event's message and fields, each text redacted as it is recorded.
#[derive(Default)]
struct Fields {
    message: Option<String>,
    fields: Vec<(String, Value)>,
}

impl Fields {
    fn text(&mut self, field: &Field, text: &str) {
        let text = redact(text);
        if field.name() == "message" {
            self.message = Some(text);
        } else {
            self.fields
                .push((field.name().to_string(), Value::Text(text)));
        }
    }
    fn literal(&mut self, field: &Field, literal: String) {
        self.fields
            .push((field.name().to_string(), Value::Literal(literal)));
    }
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.text(field, &format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.text(field, value);
    }
    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.text(field, &value.to_string());
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.literal(field, value.to_string());
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.literal(field, value.to_string());
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.literal(field, value.to_string());
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        if value.is_finite() {
            self.literal(field, value.to_string());
        } else {
            self.text(field, &value.to_string());
        }
    }
}

fn level_name(level: &Level) -> &'static str {
    match *level {
        Level::ERROR => "error",
        Level::WARN => "warn",
        Level::INFO => "info",
        Level::DEBUG => "debug",
        Level::TRACE => "trace",
    }
}

/// `text` as a JSON string, quotes included.
fn json(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl LogFile {
    fn path(&self, n: usize) -> PathBuf {
        match n {
            0 => self.dir.join(LOG_FILE),
            n => self.dir.join(format!("agentic.{n}.log")),
        }
    }

    /// Appends one line, rolling the file over first when the line would
    /// take it past [`ROTATE_AT`]. A failed write is dropped: logging never
    /// stops the app.
    ///
    /// Review round 1, N1: when another process's rotation moved the open
    /// file away (the path no longer names it), the file at the path is
    /// opened again first; a rotation that fails resets the count and keeps
    /// writing to the open file, shifting nothing more until another
    /// [`ROTATE_AT`] bytes.
    fn write_line(&mut self, line: &[u8]) {
        if !self.still_at_path() {
            match open_private(&self.path(0)) {
                Ok(file) => {
                    self.size = file.metadata().map(|m| m.len()).unwrap_or(0);
                    self.file = file;
                }
                Err(_) => return,
            }
        }
        if self.size > 0 && self.size + line.len() as u64 > ROTATE_AT && self.rotate().is_err() {
            self.size = 0;
        }
        if self.file.write_all(line).is_ok() {
            self.size += line.len() as u64;
        }
    }

    /// Whether `agentic.log` at the path is still the open file.
    fn still_at_path(&self) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            match (
                std::fs::symlink_metadata(self.path(0)),
                self.file.metadata(),
            ) {
                (Ok(at_path), Ok(open)) => {
                    at_path.dev() == open.dev() && at_path.ino() == open.ino()
                }
                _ => false,
            }
        }
        #[cfg(not(unix))]
        {
            self.path(0).exists()
        }
    }

    /// `agentic.log` becomes `agentic.1.log`, each `agentic.N.log` moves up
    /// one, the oldest is dropped, and a new `agentic.log` (0600) starts. The
    /// oldest is dropped first: when that fails, nothing is shifted.
    fn rotate(&mut self) -> io::Result<()> {
        match std::fs::remove_file(self.path(KEPT_FILES - 1)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        for n in (0..KEPT_FILES - 1).rev() {
            match std::fs::rename(self.path(n), self.path(n + 1)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        self.file = open_private(&self.path(0))?;
        self.size = 0;
        Ok(())
    }
}

/// `dir`, made 0700 when missing, or made owner-only when it is looser; a
/// symlink, or anything but a folder, is refused and left as it is.
fn private_dir(dir: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} is not a folder of its own (a symlink or a file); logs are never written through it",
                dir.display()
            ),
        )),
        Ok(_meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if _meta.permissions().mode() & 0o077 != 0 {
                    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new().mode(0o700).create(dir)
            }
            #[cfg(not(unix))]
            {
                std::fs::create_dir(dir)
            }
        }
        Err(e) => Err(e),
    }
}

/// `path` opened for appending, created 0600, made owner-only when looser.
/// A symlink there, or anything but a file, is refused and never followed
/// (review round 1, N2): it is looked at before the open, and the opened
/// file must still be what the path names after it (am-app uses no `libc`
/// item, so `O_NOFOLLOW` is not used; a same-user swap in between is
/// refused here, AD-13).
fn open_private(path: &Path) -> io::Result<File> {
    let refused = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} is not a file of its own (a symlink or something else); logs are never written through it",
                path.display()
            ),
        )
    };
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_file() => return Err(refused()),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let file = options.open(path)?;
        let opened = file.metadata()?;
        let at_path = std::fs::symlink_metadata(path)?;
        if !at_path.file_type().is_file()
            || at_path.dev() != opened.dev()
            || at_path.ino() != opened.ino()
        {
            return Err(refused());
        }
        if opened.permissions().mode() & 0o077 != 0 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        options.open(path)
    }
}

// ------------------------------------------------------------- installed

static INSTALLED: OnceLock<Logger> = OnceLock::new();

/// Installs the process's logger, writing to stderr, as the global
/// subscriber (`main` calls it first). Returns it; a second call returns
/// the same one.
pub fn install_stderr() -> Logger {
    let logger = INSTALLED
        .get_or_init(|| Logger::new(Box::new(io::stderr())))
        .clone();
    let _ = tracing::subscriber::set_global_default(logger.clone());
    logger
}

/// Opens the installed logger's file on `layout` (a project was opened);
/// nothing when no logger is installed (a test calling the CLI in
/// process).
pub fn open_file(layout: &RuntimeLayout) -> io::Result<()> {
    match INSTALLED.get() {
        Some(logger) => logger.open_file(layout),
        None => Ok(()),
    }
}

// ----------------------------------------------------------------- panic

/// The line a panic prints: `agentic: internal error: <redacted message>
/// at <file>:<line>`.
pub fn panic_line(info: &std::panic::PanicHookInfo<'_>) -> String {
    let message = info.payload_as_str().unwrap_or("(no message)");
    let at = info
        .location()
        .map(|l| format!(" at {}:{}", l.file(), l.line()))
        .unwrap_or_default();
    format!("agentic: internal error: {}{at}", redact(message))
}

/// Replaces the panic hook: the redacted [`panic_line`] goes to stderr and,
/// as an `error` event, to the current subscriber (its log file).
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let line = panic_line(info);
        let _ = writeln!(io::stderr(), "{line}");
        tracing::error!(target: PANIC_TARGET, "{line}");
    }));
}

// ------------------------------------------------------------ CLI writers

/// A line-buffered writer that passes everything through the redaction
/// layer's [`StreamRedactor`] before `inner` sees it: a complete line goes
/// out redacted, and the rest of a line is held back until its line end or
/// the end, whatever it holds (a flush passes on complete lines only), so a
/// secret split across writes and flushes is still matched whole, and what
/// is held back never depends on how much of a registered value it matches
/// (review round 1, I3). Dropping it (or [`Redacting::into_inner`]) writes
/// the rest, redacted.
pub struct Redacting<W: Write> {
    inner: Option<W>,
    stream: StreamRedactor,
    /// Bytes of a character cut by a write.
    raw: Vec<u8>,
}

impl<W: Write> Redacting<W> {
    pub fn new(inner: W) -> Redacting<W> {
        Redacting {
            inner: Some(inner),
            stream: StreamRedactor::new(),
            raw: Vec::new(),
        }
    }

    /// Writes the rest, redacted, and returns the inner writer.
    pub fn into_inner(mut self) -> W {
        self.finish();
        self.inner
            .take()
            .expect("the inner writer is there until into_inner")
    }

    /// `bytes` as text, a character cut by the write kept for the next one.
    fn decode(&mut self, bytes: &[u8]) -> String {
        self.raw.extend_from_slice(bytes);
        let mut text = String::new();
        loop {
            match std::str::from_utf8(&self.raw) {
                Ok(valid) => {
                    text.push_str(valid);
                    self.raw.clear();
                    return text;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    text.push_str(&String::from_utf8_lossy(&self.raw[..valid]));
                    match e.error_len() {
                        Some(bad) => {
                            text.push(char::REPLACEMENT_CHARACTER);
                            self.raw.drain(..valid + bad);
                        }
                        None => {
                            self.raw.drain(..valid);
                            return text;
                        }
                    }
                }
            }
        }
    }

    fn send(&mut self, text: &str) -> io::Result<()> {
        match self.inner.as_mut() {
            Some(inner) if !text.is_empty() => inner.write_all(text.as_bytes()),
            _ => Ok(()),
        }
    }

    fn finish(&mut self) {
        let mut rest = String::from_utf8_lossy(&self.raw).into_owned();
        self.raw.clear();
        let mut stream = std::mem::take(&mut self.stream);
        rest = {
            let mut out = stream.push(&rest);
            out.push_str(&stream.finish());
            out
        };
        let _ = self.send(&rest);
        if let Some(inner) = self.inner.as_mut() {
            let _ = inner.flush();
        }
    }
}

impl<W: Write> Write for Redacting<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let text = self.decode(bytes);
        let out = self.stream.push(&text);
        self.send(&out)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let out = self.stream.flush();
        self.send(&out)?;
        match self.inner.as_mut() {
            Some(inner) => inner.flush(),
            None => Ok(()),
        }
    }
}

impl<W: Write> Drop for Redacting<W> {
    fn drop(&mut self) {
        if self.inner.is_some() {
            self.finish();
        }
    }
}

/// The owner's terminal with every text it shows redacted; reads are the
/// inner terminal's.
pub struct RedactingTerminal {
    inner: Box<dyn Terminal>,
}

impl RedactingTerminal {
    pub fn new(inner: Box<dyn Terminal>) -> RedactingTerminal {
        RedactingTerminal { inner }
    }
}

impl Terminal for RedactingTerminal {
    fn interactive(&self) -> bool {
        self.inner.interactive()
    }
    fn show(&mut self, text: &str) {
        self.inner.show(&redact(text));
    }
    fn read_line(&mut self, timeout: Option<Duration>) -> Result<String, TerminalError> {
        self.inner.read_line(timeout)
    }
    fn discard_typed_ahead(&mut self) {
        self.inner.discard_typed_ahead();
    }
    fn read_secret(&mut self) -> Result<SecretString, TerminalError> {
        self.inner.read_secret()
    }
    fn interrupted(&mut self) -> bool {
        self.inner.interrupted()
    }
    fn interrupt_was_terminate(&self) -> bool {
        self.inner.interrupt_was_terminate()
    }
}
