//! The `tabmux` command on macOS: a link at `/usr/local/bin/tabmux` to the program in the app.

use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const DEFAULT_LINK_PATH: &str = "/usr/local/bin/tabmux";

/// Starts the program again under its real path if it was started through the link. macOS
/// looks for the app around the path a program was started with, and finds none at the link.
pub fn leave_link() {
    let real = std::env::current_exe().ok().and_then(|exe| behind_link(&exe));
    if let Some(real) = real {
        let err = Command::new(&real).args(std::env::args_os().skip(1)).exec();
        eprintln!("Failed to start {}: {err}", real.display());
    }
}

fn behind_link(exe: &Path) -> Option<PathBuf> {
    if !exe.is_symlink() {
        return None;
    }
    std::fs::canonicalize(exe).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed(PathBuf),
    AlreadyInstalled(PathBuf),
    Canceled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ExistingLink {
    Missing,
    AlreadyPointsToTarget,
    ReplaceableSymlink,
}

pub fn install_cli() -> Result<InstallOutcome, String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("Failed to locate current executable: {e}"))?;
    install_cli_at(&exe, Path::new(DEFAULT_LINK_PATH), install_with_admin_privileges)
}

fn is_transient_bundle_path(path: &Path) -> bool {
    if path.starts_with("/Volumes") {
        return true;
    }
    path.components()
        .any(|c| c.as_os_str() == OsStr::new("AppTranslocation"))
}

fn resolve_symlink_target(link_path: &Path, raw_target: &Path) -> PathBuf {
    let joined = if raw_target.is_absolute() {
        raw_target.to_path_buf()
    } else {
        link_path
            .parent()
            .unwrap_or_else(|| Path::new("/"))
            .join(raw_target)
    };
    std::fs::canonicalize(&joined).unwrap_or(joined)
}

fn inspect_existing(target_canonical: &Path, link_path: &Path) -> Result<ExistingLink, String> {
    let meta = match std::fs::symlink_metadata(link_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(ExistingLink::Missing),
        Err(err) => {
            return Err(format!(
                "Failed to inspect {}: {err}",
                link_path.display()
            ))
        }
    };

    if !meta.file_type().is_symlink() {
        return Err(format!(
            "{} already exists and is not a symlink. Remove it first to install the tabmux command.",
            link_path.display()
        ));
    }

    let raw_target = std::fs::read_link(link_path)
        .map_err(|e| format!("Failed to read symlink {}: {e}", link_path.display()))?;
    let resolved_existing = resolve_symlink_target(link_path, &raw_target);
    if resolved_existing == target_canonical {
        return Ok(ExistingLink::AlreadyPointsToTarget);
    }

    if raw_target.file_name() == Some(OsStr::new("tabmux")) {
        return Ok(ExistingLink::ReplaceableSymlink);
    }

    Err(format!(
        "{} already exists and points to {}. Remove it first to install the tabmux command.",
        link_path.display(),
        raw_target.display()
    ))
}

fn try_direct_symlink(target_canonical: &Path, link_path: &Path) -> io::Result<()> {
    let parent = link_path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "install path has no parent")
    })?;
    std::fs::create_dir_all(parent)?;

    let temp_link = parent.join(format!(".tabmux-cli-link-{}", std::process::id()));
    let _ = std::fs::remove_file(&temp_link);
    symlink(target_canonical, &temp_link)?;
    if let Err(err) = std::fs::rename(&temp_link, link_path) {
        let _ = std::fs::remove_file(&temp_link);
        return Err(err);
    }
    Ok(())
}

fn install_cli_at<F>(
    target_exe: &Path,
    link_path: &Path,
    elevate: F,
) -> Result<InstallOutcome, String>
where
    F: FnOnce(&Path, &Path) -> Result<InstallOutcome, String>,
{
    let target_canonical = std::fs::canonicalize(target_exe)
        .map_err(|e| format!("Failed to resolve {}: {e}", target_exe.display()))?;

    if is_transient_bundle_path(&target_canonical) {
        return Err(
            "Move tabmux.app to /Applications before installing the 'tabmux' command.".into(),
        );
    }

    match inspect_existing(&target_canonical, link_path)? {
        ExistingLink::AlreadyPointsToTarget => {
            return Ok(InstallOutcome::AlreadyInstalled(link_path.to_path_buf()));
        }
        ExistingLink::Missing | ExistingLink::ReplaceableSymlink => {}
    }

    match try_direct_symlink(&target_canonical, link_path) {
        Ok(()) => Ok(InstallOutcome::Installed(link_path.to_path_buf())),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            elevate(&target_canonical, link_path)
        }
        Err(err) => Err(format!(
            "Failed to install symlink at {}: {err}",
            link_path.display()
        )),
    }
}

fn sh_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn applescript_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn build_admin_applescript(target_exe: &Path, link_path: &Path) -> Result<String, String> {
    let target = target_exe
        .to_str()
        .ok_or("tabmux path must be valid UTF-8")?;
    let link = link_path
        .to_str()
        .ok_or("install path must be valid UTF-8")?;
    let parent = link_path
        .parent()
        .and_then(Path::to_str)
        .ok_or("invalid install directory")?;
    if target.contains('\0') || link.contains('\0') || parent.contains('\0') {
        return Err("path contains invalid NUL byte".into());
    }

    let shell_cmd = format!(
        "/bin/mkdir -p {} && /bin/ln -sfn {} {}",
        sh_single_quote(parent),
        sh_single_quote(target),
        sh_single_quote(link),
    );
    Ok(format!(
        "do shell script \"{}\" with administrator privileges",
        applescript_escape(&shell_cmd),
    ))
}

fn install_with_admin_privileges(
    target_exe: &Path,
    link_path: &Path,
) -> Result<InstallOutcome, String> {
    let script = build_admin_applescript(target_exe, link_path)?;
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| format!("Failed to run osascript: {e}"))?;

    if output.status.success() {
        return Ok(InstallOutcome::Installed(link_path.to_path_buf()));
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("-128") || stderr.to_ascii_lowercase().contains("user canceled") {
        return Ok(InstallOutcome::Canceled);
    }

    Err(format!(
        "Failed to install 'tabmux' command: {}",
        stderr.trim()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn installs_and_detects_already_installed_symlink() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("tabmux.app/Contents/MacOS/tabmux");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"bin").unwrap();

        let link = dir.path().join("bin/tabmux");

        let first = install_cli_at(&target, &link, |_, _| panic!("should not elevate")).unwrap();
        assert_eq!(first, InstallOutcome::Installed(link.clone()));
        assert_eq!(
            fs::canonicalize(&link).unwrap(),
            fs::canonicalize(&target).unwrap()
        );

        let second = install_cli_at(&target, &link, |_, _| panic!("should not elevate")).unwrap();
        assert_eq!(second, InstallOutcome::AlreadyInstalled(link));
    }

    #[test]
    fn replaces_stale_tabmux_symlink_but_refuses_unrelated_files() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("new/tabmux");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"new").unwrap();

        let link = dir.path().join("bin/tabmux");
        fs::create_dir_all(link.parent().unwrap()).unwrap();

        // Dangling symlink pointing to an old tabmux location should be replaced.
        symlink(dir.path().join("old/tabmux"), &link).unwrap();
        let replaced =
            install_cli_at(&target, &link, |_, _| panic!("should not elevate")).unwrap();
        assert_eq!(replaced, InstallOutcome::Installed(link.clone()));

        // Symlink pointing to an unrelated binary should not be overwritten.
        fs::remove_file(&link).unwrap();
        symlink("/usr/bin/true", &link).unwrap();
        let err = install_cli_at(&target, &link, |_, _| panic!("should not elevate")).unwrap_err();
        assert!(err.contains("already exists and points to"), "{err}");

        // Regular file should not be overwritten.
        fs::remove_file(&link).unwrap();
        fs::write(&link, b"custom script").unwrap();
        let err = install_cli_at(&target, &link, |_, _| panic!("should not elevate")).unwrap_err();
        assert!(err.contains("not a symlink"), "{err}");
    }

    #[test]
    fn finds_the_program_behind_the_link_only() {
        let dir = TempDir::new().unwrap();
        let program = dir.path().join("tabmux.app/Contents/MacOS/tabmux");
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, b"bin").unwrap();
        let link = dir.path().join("tabmux");
        symlink(&program, &link).unwrap();

        let real = behind_link(&link).unwrap();
        assert_eq!(real, fs::canonicalize(&program).unwrap());
        // Or else it would start itself again and again.
        assert_eq!(behind_link(&real), None);
        assert_eq!(behind_link(&program), None);
    }

    #[test]
    fn detects_transient_macos_bundle_paths() {
        assert!(is_transient_bundle_path(Path::new(
            "/Volumes/tabmux/tabmux.app/Contents/MacOS/tabmux"
        )));
        assert!(is_transient_bundle_path(Path::new(
            "/private/var/folders/xx/AppTranslocation/ABC/d/tabmux.app/Contents/MacOS/tabmux"
        )));
        assert!(!is_transient_bundle_path(Path::new(
            "/Applications/tabmux.app/Contents/MacOS/tabmux"
        )));
    }

    #[test]
    fn quotes_paths_safely_for_applescript_elevation() {
        let script = build_admin_applescript(
            Path::new("/Applications/Sam's \"Apps\"/tabmux.app/Contents/MacOS/tabmux"),
            Path::new("/usr/local/bin/tabmux"),
        )
        .unwrap();
        // Quoted for the shell first, then for AppleScript.
        assert_eq!(
            script,
            r#"do shell script "/bin/mkdir -p '/usr/local/bin' && /bin/ln -sfn '/Applications/Sam'\\''s \"Apps\"/tabmux.app/Contents/MacOS/tabmux' '/usr/local/bin/tabmux'" with administrator privileges"#
        );
    }
}
