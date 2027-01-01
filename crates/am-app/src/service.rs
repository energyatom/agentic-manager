//! `agentic service install|uninstall|status [--project <folder>]` (epic 4
//! story 14; AD-13, AD-30, AD-32, AD-47): the server starts at login.
//!
//! - Install registers `agentic serve --project <canonical folder>
//!   --no-browser` as a per-user LaunchAgent: `~/Library/LaunchAgents/
//!   app.agentic-manager.serve.<project id>.plist`, 0644, holding the
//!   project path and no secret and no environment; run at load; restarted
//!   only after a crash (`KeepAlive` `{Crashed: true}`, so a fail-closed
//!   refusal, which exits 1, is not restarted); dataless-file
//!   materialisation on (AD-30); stdin `/dev/null`; stdout and stderr into
//!   `<runtime folder>/logs/service.log`, created 0600 before launchd opens
//!   it, with an owner-only umask. The served `agentic serve` keeps every
//!   AD-13 rule: an owner-only start, the lock, and the persisted stop flag
//!   (story 4.4); a refusal is one line in the log naming why.
//! - Uninstall unloads it and removes the plist; status says its state in
//!   words.
//! - All three run only on an interactive terminal (stdin and stdout; the
//!   one predicate, [`crate::terminal::interactive`], which the binary
//!   passes in) and only on macOS: elsewhere they answer "not supported on
//!   this platform yet" (login items there are v1.x, AD-47).
//! - launchd sits behind the [`ServiceManager`] port: the macOS adapter
//!   runs `/bin/launchctl bootstrap|bootout|print gui/<uid>/...`; tests use
//!   a fake and never touch the real LaunchAgents folder.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::shell;

use crate::runtime::{Places, Refusal};

/// The label's prefix: the app's reverse-DNS name (as the desktop app's
/// bundle identifier, `app.agentic-manager.desktop`), then `serve.`.
pub const LABEL_PREFIX: &str = "app.agentic-manager.serve.";

/// The service log's file name, in the runtime folder's `logs/`.
pub const SERVICE_LOG: &str = "service.log";

const USAGE: &str = "usage: agentic service install|uninstall|status [--project <folder>]";

const NOT_SUPPORTED: &str = "agentic: agentic service is not supported on this platform yet (it registers a macOS LaunchAgent; login items on other systems come with v1.x)";

const EXIT_OK: i32 = 0;
const EXIT_REFUSED: i32 = 1;
const EXIT_USAGE: i32 = 2;

/// The LaunchAgent label of the project with this id.
pub fn label(project_id: &str) -> String {
    format!("{LABEL_PREFIX}{project_id}")
}

/// What one LaunchAgent runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceSpec {
    pub label: String,
    /// The `agentic` binary that installed it.
    pub agentic: PathBuf,
    /// The project folder, canonical.
    pub project: PathBuf,
    /// `<runtime folder>/logs/service.log`.
    pub log: PathBuf,
}

fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn string(text: &str) -> String {
    format!("<string>{}</string>", xml(text))
}

/// The LaunchAgent's property list (XML).
pub fn plist(spec: &ServiceSpec) -> String {
    let args = [
        spec.agentic.to_string_lossy().into_owned(),
        "serve".to_string(),
        "--project".to_string(),
        spec.project.to_string_lossy().into_owned(),
        "--no-browser".to_string(),
    ];
    let log = spec.log.to_string_lossy();
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str("<plist version=\"1.0\">\n<dict>\n");
    s.push_str(&format!("\t<key>Label</key>\n\t{}\n", string(&spec.label)));
    s.push_str("\t<key>ProgramArguments</key>\n\t<array>\n");
    for a in &args {
        s.push_str(&format!("\t\t{}\n", string(a)));
    }
    s.push_str("\t</array>\n");
    s.push_str("\t<key>RunAtLoad</key>\n\t<true/>\n");
    s.push_str(
        "\t<key>KeepAlive</key>\n\t<dict>\n\t\t<key>Crashed</key>\n\t\t<true/>\n\t</dict>\n",
    );
    s.push_str("\t<key>MaterializeDatalessFiles</key>\n\t<true/>\n");
    s.push_str("\t<key>Umask</key>\n\t<integer>63</integer>\n");
    s.push_str(&format!(
        "\t<key>StandardInPath</key>\n\t{}\n",
        string("/dev/null")
    ));
    s.push_str(&format!(
        "\t<key>StandardOutPath</key>\n\t{}\n",
        string(&log)
    ));
    s.push_str(&format!(
        "\t<key>StandardErrorPath</key>\n\t{}\n",
        string(&log)
    ));
    s.push_str("</dict>\n</plist>\n");
    s
}

/// A loaded job as launchd reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    /// Its process, while it runs.
    pub pid: Option<u32>,
    /// How its last run ended, once one has.
    pub last_exit: Option<i32>,
}

/// launchd, for one user's LaunchAgents.
pub trait ServiceManager: Send + Sync {
    /// Loads (and so starts, `RunAtLoad`) the job in `plist`.
    fn load(&self, plist: &Path, label: &str) -> Result<(), String>;
    /// Unloads the job (stopping it).
    fn unload(&self, label: &str) -> Result<(), String>;
    /// The loaded job, or `None` when it is not loaded.
    fn query(&self, label: &str) -> Result<Option<Loaded>, String>;
}

/// `pid = N` and `last exit code = N` from `launchctl print`.
pub fn parse_print(text: &str) -> Loaded {
    let mut loaded = Loaded {
        pid: None,
        last_exit: None,
    };
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once(" = ") else {
            continue;
        };
        match key {
            "pid" => loaded.pid = value.trim().parse().ok(),
            "last exit code" => loaded.last_exit = value.trim().parse().ok(),
            _ => {}
        }
    }
    loaded
}

/// The launchd GUI domain `gui/<uid>` of this process: its own uid, which
/// must also own HOME (where `Library/LaunchAgents` is), or refused.
pub fn gui_domain(process_uid: Option<u32>, home_owner: Option<u32>) -> Result<String, String> {
    let uid = process_uid.ok_or("cannot read this process's user id (`/usr/bin/id -u`)")?;
    let owner = home_owner.ok_or("cannot read the owner of the home folder")?;
    if uid != owner {
        return Err(format!(
            "user {uid} does not own the home folder (its owner is user {owner}); run agentic service as the user whose login it is for"
        ));
    }
    Ok(format!("gui/{uid}"))
}

/// This platform's service manager: launchd on macOS; elsewhere one that
/// answers "not supported on this platform yet".
pub fn system_manager(home: &Path) -> Arc<dyn ServiceManager> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::Launchctl::new(home))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        Arc::new(Unsupported)
    }
}

#[cfg(not(target_os = "macos"))]
struct Unsupported;

#[cfg(not(target_os = "macos"))]
impl ServiceManager for Unsupported {
    fn load(&self, _plist: &Path, _label: &str) -> Result<(), String> {
        Err("not supported on this platform yet".into())
    }
    fn unload(&self, _label: &str) -> Result<(), String> {
        Err("not supported on this platform yet".into())
    }
    fn query(&self, _label: &str) -> Result<Option<Loaded>, String> {
        Err("not supported on this platform yet".into())
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::Path;
    use std::process::Command;

    use super::{Loaded, ServiceManager, parse_print};

    const LAUNCHCTL: &str = "/bin/launchctl";

    /// `launchctl` in the owner's GUI domain, `gui/<uid>`.
    pub(super) struct Launchctl {
        domain: Result<String, String>,
    }

    impl Launchctl {
        /// The uid is this process's (`/usr/bin/id -u`), and it must own
        /// the home folder ([`super::gui_domain`]).
        pub(super) fn new(home: &Path) -> Launchctl {
            use std::os::unix::fs::MetadataExt;
            let process = Command::new("/usr/bin/id")
                .arg("-u")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .trim()
                        .parse::<u32>()
                        .ok()
                });
            let owner = std::fs::metadata(home).ok().map(|m| m.uid());
            Launchctl {
                domain: super::gui_domain(process, owner),
            }
        }

        fn run(&self, args: &[&str]) -> Result<std::process::Output, String> {
            Command::new(LAUNCHCTL)
                .args(args)
                .output()
                .map_err(|e| format!("cannot run {LAUNCHCTL}: {e}"))
        }
    }

    fn said(out: &std::process::Output) -> String {
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        let text = text.trim();
        if text.is_empty() {
            format!("launchctl exited with {}", out.status)
        } else {
            text.to_string()
        }
    }

    impl ServiceManager for Launchctl {
        fn load(&self, plist: &Path, _label: &str) -> Result<(), String> {
            let domain = self.domain.clone()?;
            let path = plist.to_string_lossy();
            let out = self.run(&["bootstrap", &domain, &path])?;
            if out.status.success() {
                Ok(())
            } else {
                Err(said(&out))
            }
        }

        fn unload(&self, label: &str) -> Result<(), String> {
            let domain = self.domain.clone()?;
            let out = self.run(&["bootout", &format!("{domain}/{label}")])?;
            if out.status.success() {
                Ok(())
            } else {
                Err(said(&out))
            }
        }

        fn query(&self, label: &str) -> Result<Option<Loaded>, String> {
            let domain = self.domain.clone()?;
            let out = self.run(&["print", &format!("{domain}/{label}")])?;
            if out.status.success() {
                Ok(Some(parse_print(&String::from_utf8_lossy(&out.stdout))))
            } else {
                // `launchctl print` of a job that is not loaded fails
                // ("Could not find service").
                Ok(None)
            }
        }
    }
}

/// What the command is given.
pub struct ServiceContext {
    pub places: Places,
    /// `~/Library/LaunchAgents`.
    pub launch_agents: PathBuf,
    /// The `agentic` binary the service runs (the running one).
    pub agentic: PathBuf,
    pub manager: Arc<dyn ServiceManager>,
    /// stdin and stdout are both an interactive terminal.
    pub interactive: bool,
}

/// `agentic service install|uninstall|status [--project <folder>]`; the
/// exit code (0 done, 1 refused, 2 usage).
pub fn service(
    args: &[String],
    ctx: ServiceContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    // `agentic` hands both writers through the redaction layer (AD-17).
    let Some((sub, rest)) = args.split_first() else {
        let _ = writeln!(err, "{USAGE}");
        return EXIT_USAGE;
    };
    if !matches!(sub.as_str(), "install" | "uninstall" | "status") {
        let _ = writeln!(err, "{USAGE}");
        return EXIT_USAGE;
    }
    let project = match crate::run::parse(rest) {
        Ok((positional, project)) if positional.is_empty() => project,
        Ok(_) => return crate::run::usage(err, USAGE, "only --project is taken"),
        Err(why) => return crate::run::usage(err, USAGE, &why),
    };
    if !cfg!(target_os = "macos") {
        let _ = writeln!(err, "{NOT_SUPPORTED}");
        return EXIT_REFUSED;
    }
    if !ctx.interactive {
        let _ = writeln!(
            err,
            "agentic: agentic service {sub} runs only on an interactive terminal (stdin and stdout); nothing was changed"
        );
        return EXIT_REFUSED;
    }
    let found = match Found::of(&ctx, &project) {
        Ok(f) => f,
        Err(why) => {
            let _ = writeln!(err, "agentic: {why}; nothing was changed");
            return EXIT_REFUSED;
        }
    };
    match sub.as_str() {
        "install" => install(&ctx, &found, out, err),
        "uninstall" => uninstall(&ctx, &found, out, err),
        _ => status(&ctx, &found, out, err),
    }
}

/// The project as the command sees it.
struct Found {
    root: PathBuf,
    label: String,
    plist: PathBuf,
}

impl Found {
    fn of(ctx: &ServiceContext, project: &Path) -> Result<Found, Refusal> {
        let root = project.canonicalize().map_err(|e| {
            Refusal(format!(
                "the project folder {} cannot be found ({e})",
                project.display()
            ))
        })?;
        if root.to_str().is_none() {
            return Err(Refusal(format!(
                "the project folder {} has a name that is not UTF-8, which a LaunchAgent cannot hold",
                root.display()
            )));
        }
        let head = am_config::read_company(&root).map_err(|e| Refusal(e.to_string()))?;
        let Some(id) = head.project_id else {
            return Err(Refusal(format!(
                "{} has no project_id in company.yaml yet; open the project once with {}",
                shell::shown_path(&root),
                shell::agentic("serve", "--project", &root, "")
            )));
        };
        let label = label(&id.to_string());
        let plist = ctx.launch_agents.join(format!("{label}.plist"));
        Ok(Found { root, label, plist })
    }
}

fn install(ctx: &ServiceContext, found: &Found, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if found.plist.exists() {
        let _ = writeln!(
            err,
            "agentic: the service for {} is already installed ({}); run `agentic service status` to see it, or `agentic service uninstall` first; nothing was changed",
            found.root.display(),
            found.plist.display()
        );
        return EXIT_REFUSED;
    }
    let layout = match crate::runtime::find_runtime(&ctx.places, &found.root) {
        Ok(l) => l,
        Err(why) => {
            let _ = writeln!(err, "agentic: {why}; nothing was installed");
            return EXIT_REFUSED;
        }
    };
    let log = layout.logs().join(SERVICE_LOG);
    if let Err(why) = owner_only_log(&layout.logs(), &log) {
        let _ = writeln!(err, "agentic: {why}; nothing was installed");
        return EXIT_REFUSED;
    }
    let spec = ServiceSpec {
        label: found.label.clone(),
        agentic: ctx.agentic.clone(),
        project: found.root.clone(),
        log: log.clone(),
    };
    if let Err(why) = write_plist(&ctx.launch_agents, &found.plist, &plist(&spec)) {
        let _ = writeln!(err, "agentic: {why}; nothing was installed");
        return EXIT_REFUSED;
    }
    if let Err(why) = ctx.manager.load(&found.plist, &found.label) {
        let _ = std::fs::remove_file(&found.plist);
        let _ = writeln!(
            err,
            "agentic: launchd did not load {} ({why}); the plist was removed and nothing was installed",
            found.plist.display()
        );
        return EXIT_REFUSED;
    }
    let _ = writeln!(
        out,
        "agentic: installed {}: it runs {} now and at each login",
        found.label,
        shell::agentic("serve", "--project", &found.root, " --no-browser")
    );
    let _ = writeln!(out, "agentic: its file is {}", found.plist.display());
    let _ = writeln!(
        out,
        "agentic: its log is {} (a start it refuses says why there)",
        log.display()
    );
    let _ = writeln!(
        out,
        "agentic: open the app with `agentic open`; remove the service with {}",
        shell::agentic("service uninstall", "--project", &found.root, "")
    );
    EXIT_OK
}

fn uninstall(ctx: &ServiceContext, found: &Found, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let loaded = match ctx.manager.query(&found.label) {
        Ok(l) => l,
        Err(why) => {
            let _ = writeln!(
                err,
                "agentic: cannot ask launchd about {} ({why}); nothing was removed",
                found.label
            );
            return EXIT_REFUSED;
        }
    };
    let file = found.plist.exists();
    if loaded.is_none() && !file {
        let _ = writeln!(
            out,
            "agentic: the service for {} is not installed; nothing was removed",
            found.root.display()
        );
        return EXIT_OK;
    }
    if loaded.is_some()
        && let Err(why) = ctx.manager.unload(&found.label)
    {
        let _ = writeln!(
            err,
            "agentic: launchd did not unload {} ({why}); nothing was removed",
            found.label
        );
        return EXIT_REFUSED;
    }
    if file && let Err(e) = std::fs::remove_file(&found.plist) {
        let _ = writeln!(
            err,
            "agentic: the service was unloaded but {} could not be removed ({e}); {}",
            shell::shown_path(&found.plist),
            shell::remove(&found.plist)
        );
        return EXIT_REFUSED;
    }
    let _ = writeln!(
        out,
        "agentic: uninstalled {}: unloaded{}; it no longer starts at login",
        found.label,
        if file {
            format!(" and {} removed", found.plist.display())
        } else {
            String::new()
        }
    );
    EXIT_OK
}

fn status(ctx: &ServiceContext, found: &Found, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let loaded = match ctx.manager.query(&found.label) {
        Ok(l) => l,
        Err(why) => {
            let _ = writeln!(
                err,
                "agentic: cannot ask launchd about {} ({why})",
                found.label
            );
            return EXIT_REFUSED;
        }
    };
    let log = crate::runtime::find_runtime(&ctx.places, &found.root)
        .map(|l| l.logs().join(SERVICE_LOG).display().to_string())
        .unwrap_or_else(|_| "the runtime folder's logs/service.log".to_string());
    let file = found.plist.exists();
    let line = match (file, loaded) {
        (false, None) => format!(
            "the service for {} is not installed (run {})",
            shell::shown_path(&found.root),
            shell::agentic("service install", "--project", &found.root, "")
        ),
        (true, None) => format!(
            "the service for {} is installed but not loaded: it starts at your next login (its file is {})",
            found.root.display(),
            found.plist.display()
        ),
        (true, Some(Loaded { pid: Some(pid), .. })) => format!(
            "the service for {} is installed and running (pid {pid}); it starts at each login; open the app with `agentic open`",
            found.root.display()
        ),
        (
            true,
            Some(Loaded {
                pid: None,
                last_exit,
            }),
        ) => format!(
            "the service for {} is installed and loaded but not running ({}); see {log}",
            found.root.display(),
            match last_exit {
                Some(code) => format!("last exit code {code}"),
                None => "it has not run yet".to_string(),
            }
        ),
        (false, Some(_)) => format!(
            "the service {} is loaded but its file {} is missing; run {}",
            found.label,
            shell::shown_path(&found.plist),
            shell::agentic("service uninstall", "--project", &found.root, "")
        ),
    };
    let _ = writeln!(out, "agentic: {line}");
    EXIT_OK
}

/// `logs/` 0700 and `service.log` 0600 (created empty when missing), so
/// launchd appends to an owner-only file and the next start's owner-only
/// check (AD-13) passes; a log that is a link or not owner-only is refused.
#[cfg(unix)]
fn owner_only_log(dir: &Path, log: &Path) -> Result<(), Refusal> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    crate::runtime::ensure_private_dir(dir)?;
    match std::fs::symlink_metadata(log) {
        Ok(m) if !m.file_type().is_file() => {
            return Err(Refusal(format!(
                "{} is not a plain file; {}",
                shell::shown_path(log),
                shell::remove(log)
            )));
        }
        Ok(m) if m.permissions().mode() & 0o077 != 0 => {
            return Err(Refusal(format!(
                "{} can be read by other users; {}",
                shell::shown_path(log),
                shell::owner_only(log, "600")
            )));
        }
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(Refusal(format!("cannot check {}: {e}", log.display())));
        }
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(log)
        .map(|_| ())
        .map_err(|e| Refusal(format!("cannot create {}: {e}", log.display())))
}

#[cfg(not(unix))]
fn owner_only_log(_dir: &Path, _log: &Path) -> Result<(), Refusal> {
    Err(Refusal("not supported on this platform yet".into()))
}

/// The plist, 0644, through a temporary file renamed into place;
/// `LaunchAgents` is created when missing.
#[cfg(unix)]
fn write_plist(dir: &Path, path: &Path, text: &str) -> Result<(), Refusal> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let fail = |e: std::io::Error| Refusal(format!("cannot write {}: {e}", path.display()));
    std::fs::create_dir_all(dir).map_err(fail)?;
    let tmp = dir.join(format!(
        ".{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("agentic")
    ));
    let _ = std::fs::remove_file(&tmp);
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        // The mode exactly 0644, whatever the umask.
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))?;
        std::fs::rename(&tmp, path)
    })();
    result.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })
}

#[cfg(not(unix))]
fn write_plist(_dir: &Path, _path: &Path, _text: &str) -> Result<(), Refusal> {
    Err(Refusal("not supported on this platform yet".into()))
}
