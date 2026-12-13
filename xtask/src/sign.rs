//! `sign-helpers` (story 4.16, AD-13, AD-47): sign the extract helper,
//! `<target>/<debug|release>/agentic-extract`, in place with
//! `crates/am-app/macos/agentic-extract.entitlements` (the App Sandbox
//! entitlement alone: no inherit, because the parent is not sandboxed, and
//! no network), identifier [`IDENTIFIER`] (the bundle id its embedded
//! Info.plist holds, `crates/am-app/build.rs`) and the hardened runtime.
//! Ad hoc (`-`) by default; `--identity <name>` signs with that identity
//! and a secure timestamp (a Developer ID in a release; placing the helper
//! in the bundle's `Contents/MacOS/` is epic 11's). After signing it reads
//! the entitlements back and fails unless they are exactly the one key.
//! Off macOS it fails: not supported on this platform yet.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::Failure;

/// The helper's signing identifier; the App Sandbox names its container
/// after it.
pub const IDENTIFIER: &str = "app.agentic-manager.agentic-extract";
/// The one entitlement the helper carries.
pub const APP_SANDBOX: &str = "com.apple.security.app-sandbox";
/// The entitlements file, from the repository root.
pub const ENTITLEMENTS: &str = "crates/am-app/macos/agentic-extract.entitlements";
/// The helper binary's name in the target folder.
pub const HELPER: &str = "agentic-extract";

/// The `codesign` arguments that sign `binary`.
pub fn codesign_args(binary: &Path, entitlements: &Path, identity: Option<&str>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "--force".into(),
        "--sign".into(),
        identity.unwrap_or("-").into(),
        "--options".into(),
        "runtime".into(),
    ];
    if identity.is_some() {
        args.push("--timestamp".into());
    }
    args.extend([
        "--identifier".into(),
        IDENTIFIER.into(),
        "--entitlements".into(),
        entitlements.as_os_str().to_owned(),
        binary.as_os_str().to_owned(),
    ]);
    args
}

/// The entitlement keys in `codesign -d --entitlements - --xml` output.
pub fn keys(xml: &str) -> Vec<String> {
    let mut keys: Vec<String> = xml
        .split("<key>")
        .skip(1)
        .filter_map(|s| s.split("</key>").next())
        .map(str::to_string)
        .collect();
    keys.sort();
    keys
}

/// `Ok` when `xml` grants exactly the App Sandbox entitlement, set true.
pub fn check_entitlements(xml: &str) -> Result<(), String> {
    let keys = keys(xml);
    if keys != [APP_SANDBOX] {
        return Err(format!(
            "the helper must carry exactly {APP_SANDBOX}; it carries {keys:?}"
        ));
    }
    let after = xml
        .split(&format!("<key>{APP_SANDBOX}</key>"))
        .nth(1)
        .unwrap_or("");
    if !after.trim_start().starts_with("<true/>") {
        return Err(format!("{APP_SANDBOX} is not set to true"));
    }
    Ok(())
}

/// The target folder: `CARGO_TARGET_DIR` (read against `cwd`, the folder
/// cargo was run in, when relative, as cargo reads it), else
/// `<root>/target`.
pub fn target_dir(root: &Path, cwd: &Path, env: Option<OsString>) -> PathBuf {
    match env.map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        Some(p) => cwd.join(p),
        None => root.join("target"),
    }
}

/// `Ok` when `codesign -dv`'s report (it writes it on stderr) names the
/// helper's identifier and the hardened runtime.
pub fn check_details(report: &str) -> Result<(), String> {
    if !report
        .lines()
        .any(|l| l.trim() == format!("Identifier={IDENTIFIER}"))
    {
        return Err(format!("the helper is not signed as {IDENTIFIER}"));
    }
    let runtime = report
        .lines()
        .any(|l| l.contains("flags=") && l.contains("(") && l.contains("runtime"));
    if !runtime {
        return Err("the helper is not signed with the hardened runtime".into());
    }
    Ok(())
}

/// Sign the helper in `target/<profile>` and check what it carries.
pub fn run(
    root: &Path,
    target: &Path,
    release: bool,
    identity: Option<&str>,
) -> Result<String, Failure> {
    if !cfg!(target_os = "macos") {
        return Err(Failure::Findings(vec![
            "sign-helpers: the App Sandbox helper is macOS only; not supported on this platform yet"
                .into(),
        ]));
    }
    let binary = target
        .join(if release { "release" } else { "debug" })
        .join(HELPER);
    if !binary.is_file() {
        return Err(Failure::Setup(format!(
            "{} is not built (cargo build -p am-app --bin {HELPER})",
            binary.display()
        )));
    }
    let entitlements = root.join(ENTITLEMENTS);
    let out = std::process::Command::new("/usr/bin/codesign")
        .args(codesign_args(&binary, &entitlements, identity))
        .output()
        .map_err(|e| Failure::Setup(format!("cannot run codesign: {e}")))?;
    if !out.status.success() {
        return Err(Failure::Findings(vec![format!(
            "codesign could not sign {}: {}",
            binary.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        )]));
    }
    let shown = std::process::Command::new("/usr/bin/codesign")
        .args(["-d", "--entitlements", "-", "--xml"])
        .arg(&binary)
        .output()
        .map_err(|e| Failure::Setup(format!("cannot run codesign: {e}")))?;
    if !shown.status.success() {
        return Err(Failure::Findings(vec![format!(
            "codesign could not read {}'s entitlements",
            binary.display()
        )]));
    }
    check_entitlements(&String::from_utf8_lossy(&shown.stdout))
        .map_err(|e| Failure::Findings(vec![e]))?;
    let details = std::process::Command::new("/usr/bin/codesign")
        .arg("-dv")
        .arg(&binary)
        .output()
        .map_err(|e| Failure::Setup(format!("cannot run codesign: {e}")))?;
    check_details(&String::from_utf8_lossy(&details.stderr))
        .map_err(|e| Failure::Findings(vec![e]))?;
    Ok(format!(
        "{} signed ({}) with {APP_SANDBOX} alone",
        binary.display(),
        identity.unwrap_or("ad hoc")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ad_hoc_arguments_carry_the_entitlements_identifier_and_runtime() {
        let args = codesign_args(Path::new("/t/agentic-extract"), Path::new("/e.plist"), None);
        let args: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "--force",
                "--sign",
                "-",
                "--options",
                "runtime",
                "--identifier",
                IDENTIFIER,
                "--entitlements",
                "/e.plist",
                "/t/agentic-extract"
            ]
        );
    }

    #[test]
    fn an_identity_adds_a_secure_timestamp() {
        let args = codesign_args(Path::new("/b"), Path::new("/e"), Some("Developer ID"));
        assert_eq!(args[2], "Developer ID");
        assert!(args.iter().any(|a| a == "--timestamp"));
    }

    #[test]
    fn only_the_app_sandbox_entitlement_set_true_passes() {
        let one = "<dict><key>com.apple.security.app-sandbox</key><true/></dict>";
        assert!(check_entitlements(one).is_ok());
        let off = "<dict><key>com.apple.security.app-sandbox</key><false/></dict>";
        assert!(check_entitlements(off).is_err());
        let more = "<dict><key>com.apple.security.app-sandbox</key><true/><key>com.apple.security.network.client</key><true/></dict>";
        assert!(check_entitlements(more).is_err());
        assert!(check_entitlements("").is_err());
    }

    #[test]
    fn the_entitlements_file_holds_the_app_sandbox_alone() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let file = std::fs::read_to_string(root.join(ENTITLEMENTS)).unwrap();
        assert!(check_entitlements(&file).is_ok(), "{file}");
    }

    #[test]
    fn the_target_folder_follows_cargo_target_dir() {
        let root = Path::new("/repo");
        let cwd = Path::new("/repo/crates");
        assert_eq!(target_dir(root, cwd, None), Path::new("/repo/target"));
        assert_eq!(target_dir(root, cwd, Some("/t".into())), Path::new("/t"));
        assert_eq!(
            target_dir(root, cwd, Some("target".into())),
            Path::new("/repo/crates/target")
        );
    }

    #[test]
    fn the_details_must_name_the_identifier_and_the_runtime() {
        let good = format!(
            "Executable=/t/agentic-extract\nIdentifier={IDENTIFIER}\nFormat=Mach-O thin (arm64)\nCodeDirectory v=20500 size=1 flags=0x10002(adhoc,runtime) hashes=1+7 location=embedded\n"
        );
        assert!(check_details(&good).is_ok());
        assert!(check_details(&good.replace("adhoc,runtime", "adhoc")).is_err());
        assert!(check_details(&good.replace(IDENTIFIER, "other")).is_err());
    }
}
