//! The App Sandbox helper for tests (story 4.16, AD-13): a copy of an
//! extract child binary, ad hoc signed in a fresh folder of its own with
//! the same entitlements file, identifier and options `xtask sign-helpers`
//! uses on `agentic-extract`, so a test runs the sandboxed helper without
//! touching the shared build folder. An unsigned copy (the linker's own ad
//! hoc signature, no entitlements) is the control: the same code, not
//! sandboxed. macOS only; elsewhere every call is refused in words.

use std::path::{Path, PathBuf};

/// The helper's signing identifier and bundle id (its embedded Info.plist
/// holds the same); the App Sandbox names its container after it.
pub const IDENTIFIER: &str = "app.agentic-manager.agentic-extract";

/// The entitlements file `xtask sign-helpers` signs the helper with.
pub fn entitlements() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../am-app/macos/agentic-extract.entitlements")
}

/// A copy of a helper binary named `agentic-extract`, alone in a fresh
/// temporary folder (the App Sandbox lets a helper read its own folder and
/// everything under it, so nothing else is put there). Removed on drop.
pub struct HelperCopy {
    pub dir: PathBuf,
    pub path: PathBuf,
}

impl Drop for HelperCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Copy `binary` into a fresh folder and, when `signed`, ad hoc sign it
/// with the helper's entitlements; otherwise it keeps the linker's
/// signature and no entitlement (the unsandboxed control).
pub fn helper_copy(binary: &Path, signed: bool) -> Result<HelperCopy, String> {
    if !cfg!(target_os = "macos") {
        return Err("the App Sandbox helper is macOS only".into());
    }
    let dir = std::env::temp_dir().join(format!(
        "am-sandbox-helper-{}-{}",
        std::process::id(),
        unique()
    ));
    std::fs::create_dir(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let dir = dir
        .canonicalize()
        .map_err(|e| format!("cannot resolve {}: {e}", dir.display()))?;
    let copy = HelperCopy {
        path: dir.join("agentic-extract"),
        dir,
    };
    let bytes =
        std::fs::read(binary).map_err(|e| format!("cannot read {}: {e}", binary.display()))?;
    std::fs::write(&copy.path, bytes)
        .map_err(|e| format!("cannot write {}: {e}", copy.path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&copy.path, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot make {} executable: {e}", copy.path.display()))?;
    }
    if signed {
        sign(&copy.path)?;
    }
    Ok(copy)
}

/// Ad hoc sign `path` as the helper: `codesign --force --sign - --options
/// runtime --identifier <IDENTIFIER> --entitlements <file> <path>`, the
/// arguments `xtask sign-helpers` gives `agentic-extract`.
pub fn sign(path: &Path) -> Result<(), String> {
    sign_with(path, &entitlements())
}

/// [`sign`] with another entitlements file (a test's wider one).
pub fn sign_with(path: &Path, entitlements: &Path) -> Result<(), String> {
    let out = std::process::Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-", "--options", "runtime"])
        .arg("--identifier")
        .arg(IDENTIFIER)
        .arg("--entitlements")
        .arg(entitlements)
        .arg(path)
        .output()
        .map_err(|e| format!("cannot run codesign: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "codesign failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// The entitlement keys `path` is signed with (`codesign -d
/// --entitlements - --xml`), sorted; empty when it has none.
pub fn entitlement_keys(path: &Path) -> Result<Vec<String>, String> {
    let out = std::process::Command::new("/usr/bin/codesign")
        .args(["-d", "--entitlements", "-", "--xml"])
        .arg(path)
        .output()
        .map_err(|e| format!("cannot run codesign: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "codesign -d failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let xml = String::from_utf8_lossy(&out.stdout);
    let mut keys: Vec<String> = xml
        .split("<key>")
        .skip(1)
        .filter_map(|s| s.split("</key>").next())
        .map(str::to_string)
        .collect();
    keys.sort();
    Ok(keys)
}

fn unique() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = u128::from(N.fetch_add(1, Ordering::Relaxed));
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    t.wrapping_mul(1000).wrapping_add(n)
}
