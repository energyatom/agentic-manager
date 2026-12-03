//! The raw-stream file writer (story 3.26, DR-234): the only code that
//! writes the file `agentic smoke-local`'s (and, story 3.13,
//! `agentic golden-local`'s) developer option saves.
//!
//! The bytes are a model server's response, so they are `UntrustedData`,
//! marked at rest: the file's suffix is `.raw.untrusted` and its first line
//! is a JSON header with `"untrusted": true`. The folder is owner-only
//! (0700) and each file is created owner-only (0600), never overwritten,
//! holds response bytes only (the adapter never sees a request header or
//! body here) and is never read back by any code. A write that fails is a
//! warning, kept for the command to print; the run is unaffected.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use am_domain::{ProjectId, RawStreamSink, RuntimeLayout};

/// Saves each odd reply under the project's `raw_streams()` folder.
pub struct FileRawStream {
    layout: RuntimeLayout,
    /// Story 3.13: the project this sink was made for, if any.
    project: Option<ProjectId>,
    written: Mutex<Vec<PathBuf>>,
    warnings: Mutex<Vec<String>>,
}

impl FileRawStream {
    pub fn new(layout: RuntimeLayout) -> FileRawStream {
        FileRawStream {
            layout,
            project: None,
            written: Mutex::new(Vec::new()),
            warnings: Mutex::new(Vec::new()),
        }
    }

    /// Story 3.13: a sink made for the one project `project` (golden-local's
    /// scratch project), whose runs alone hand it to their adapters.
    pub fn for_project(layout: RuntimeLayout, project: ProjectId) -> FileRawStream {
        FileRawStream {
            project: Some(project),
            ..FileRawStream::new(layout)
        }
    }

    /// The files written so far, in order.
    pub fn written(&self) -> Vec<PathBuf> {
        self.written.lock().map(|w| w.clone()).unwrap_or_default()
    }

    /// Why a save failed, one line each.
    pub fn warnings(&self) -> Vec<String> {
        self.warnings.lock().map(|w| w.clone()).unwrap_or_default()
    }

    fn save(
        &self,
        account: &str,
        run_id: &str,
        step_id: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, String> {
        let dir = self.layout.raw_streams();
        make_private_dir(&dir)?;
        let (run, step) = (clean(run_id), clean(step_id));
        let header = format!(
            "{{\"untrusted\": true, \"kind\": \"raw model response\", \"account\": \"{}\", \"run\": \"{run}\", \"step\": \"{step}\"}}\n",
            clean(account)
        );
        for n in 1..=9_999 {
            let path = dir.join(format!("{run}-{step}-{n}.raw.untrusted"));
            let mut file = match create_private(&path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("cannot write {}: {e}", path.display())),
            };
            return file
                .write_all(header.as_bytes())
                .and_then(|_| file.write_all(bytes))
                .map(|_| path.clone())
                .map_err(|e| format!("cannot write {}: {e}", path.display()));
        }
        Err(format!(
            "{} holds too many files for this step",
            dir.display()
        ))
    }
}

impl RawStreamSink for FileRawStream {
    fn odd(&self, account: &str, run_id: &str, step_id: &str, bytes: &[u8]) {
        match self.save(account, run_id, step_id, bytes) {
            Ok(path) => {
                if let Ok(mut w) = self.written.lock() {
                    w.push(path);
                }
            }
            Err(why) => {
                if let Ok(mut w) = self.warnings.lock() {
                    w.push(why);
                }
            }
        }
    }

    fn project(&self) -> Option<String> {
        self.project.map(|p| p.to_string())
    }
}

/// A file-name and JSON-safe form of an id: letters, digits, `-`, `_`, `.`.
fn clean(id: &str) -> String {
    let id: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    if id.is_empty() { "unknown".into() } else { id }
}

fn make_private_dir(dir: &std::path::Path) -> Result<(), String> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot make {} private: {e}", dir.display()))?;
    }
    Ok(())
}

fn create_private(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}
