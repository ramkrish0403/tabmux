use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const REPO: &str = "ramkrish0403/tabmux";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GithubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    LinuxDeb,
    LinuxRpm,
    LinuxAppImage,
    MacosDmg,
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches('v');
    let core = clean.split('-').next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote_tag: &str, current_version: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current_version)) {
        (Some(remote), Some(current)) => remote > current,
        _ => remote_tag.trim().trim_start_matches('v') != current_version.trim().trim_start_matches('v'),
    }
}

pub fn select_asset<'a>(
    assets: &'a [ReleaseAsset],
    kind: InstallKind,
    arch: &str,
) -> Option<&'a ReleaseAsset> {
    match kind {
        InstallKind::LinuxDeb => {
            let suffix = match arch {
                "aarch64" | "arm64" => "_arm64.deb",
                _ => "_amd64.deb",
            };
            assets
                .iter()
                .find(|a| a.name.ends_with(suffix))
                .or_else(|| assets.iter().find(|a| a.name.ends_with(".deb")))
        }
        InstallKind::LinuxRpm => {
            let arch_hint = match arch {
                "aarch64" | "arm64" => "aarch64.rpm",
                _ => "x86_64.rpm",
            };
            assets
                .iter()
                .find(|a| a.name.ends_with(arch_hint))
                .or_else(|| assets.iter().find(|a| a.name.ends_with(".rpm")))
        }
        InstallKind::LinuxAppImage => {
            let suffix = match arch {
                "aarch64" | "arm64" => "_aarch64.AppImage",
                _ => "_amd64.AppImage",
            };
            assets
                .iter()
                .find(|a| a.name.ends_with(suffix))
                .or_else(|| assets.iter().find(|a| a.name.ends_with(".AppImage")))
        }
        InstallKind::MacosDmg => {
            let suffix = match arch {
                "aarch64" | "arm64" => "_aarch64.dmg",
                _ => "_x64.dmg",
            };
            assets
                .iter()
                .find(|a| a.name.ends_with(suffix))
                .or_else(|| assets.iter().find(|a| a.name.ends_with(".dmg")))
        }
    }
}

fn detect_install_kind() -> Result<InstallKind, String> {
    if cfg!(target_os = "macos") {
        return Ok(InstallKind::MacosDmg);
    }
    if cfg!(target_os = "linux") {
        if std::env::var_os("APPIMAGE").is_some() {
            return Ok(InstallKind::LinuxAppImage);
        }
        if command_exists("apt") && command_exists("dpkg") {
            return Ok(InstallKind::LinuxDeb);
        }
        if command_exists("dnf") && command_exists("rpm") {
            return Ok(InstallKind::LinuxRpm);
        }
        return Ok(InstallKind::LinuxAppImage);
    }
    Err("tabmux update is only supported on Linux and macOS".into())
}

fn command_exists(bin: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {bin} >/dev/null 2>&1")])
        .status()
        .is_ok_and(|s| s.success())
}

fn fetch_latest_release() -> Result<GithubRelease, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let output = Command::new("curl")
        .args([
            "-4",
            "-fsSL",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: tabmux-updater",
            &url,
        ])
        .output()
        .map_err(|e| format!("failed to run curl: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "failed to query GitHub Releases ({url}): {}",
            stderr.trim()
        ));
    }

    serde_json::from_slice::<GithubRelease>(&output.stdout)
        .map_err(|e| format!("invalid GitHub release JSON: {e}"))
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    println!("Downloading {url}...");
    let status = Command::new("curl")
        .args(["-4", "-fL", "--progress-bar", url, "-o"])
        .arg(dest)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("failed to execute curl: {e}"))?;

    if !status.success() {
        return Err(format!("download failed with status {status}"));
    }
    Ok(())
}

pub fn run_update(check_only: bool) -> Result<(), String> {
    println!("Current version: v{CURRENT_VERSION}");
    println!("Checking GitHub Releases ({REPO})...");

    let release = fetch_latest_release()?;
    if !is_newer(&release.tag_name, CURRENT_VERSION) {
        println!("tabmux v{CURRENT_VERSION} is already up to date.");
        return Ok(());
    }

    println!("Update available: v{CURRENT_VERSION} -> {}", release.tag_name);
    if check_only {
        println!("Run `tabmux update` to install {}.", release.tag_name);
        return Ok(());
    }

    let kind = detect_install_kind()?;
    let arch = std::env::consts::ARCH;
    let asset = select_asset(&release.assets, kind, arch).ok_or_else(|| {
        format!(
            "no matching installer asset found in {} for {:?} ({arch})",
            release.tag_name, kind
        )
    })?;

    let tmp_path = std::env::temp_dir().join(&asset.name);
    download_file(&asset.browser_download_url, &tmp_path)?;

    let install_result = match kind {
        InstallKind::LinuxDeb => install_linux_deb(&tmp_path),
        InstallKind::LinuxRpm => install_linux_rpm(&tmp_path),
        InstallKind::LinuxAppImage => install_linux_appimage(&tmp_path),
        InstallKind::MacosDmg => install_macos_dmg(&tmp_path),
    };

    let _ = std::fs::remove_file(&tmp_path);
    install_result?;

    println!("\nUpdated tabmux to {}!", release.tag_name);
    println!("Tip: click Restart inside tabmux for UI updates, or close (x) and reopen to also reload tabmuxd.");
    Ok(())
}

fn run_interactive(program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("failed to run `{program}`: {e}"))?;

    if !status.success() {
        return Err(format!("`{program}` exited with status {status}"));
    }
    Ok(())
}

fn install_linux_deb(deb_path: &Path) -> Result<(), String> {
    let path_str = deb_path
        .to_str()
        .ok_or_else(|| "invalid temp .deb path".to_string())?;
    println!("Installing {} via apt...", deb_path.display());
    run_interactive("sudo", &["apt", "install", "-y", path_str])
}

fn install_linux_rpm(rpm_path: &Path) -> Result<(), String> {
    let path_str = rpm_path
        .to_str()
        .ok_or_else(|| "invalid temp .rpm path".to_string())?;
    println!("Installing {} via dnf...", rpm_path.display());
    run_interactive("sudo", &["dnf", "install", "-y", path_str])
}

fn install_linux_appimage(new_appimage: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new_appimage, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("failed to chmod AppImage: {e}"))?;
    }

    let target = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::executable_dir()
                .or_else(|| dirs::home_dir().map(|h| h.join(".local/bin")))
                .unwrap_or_else(|| PathBuf::from("."))
                .join("tabmux.AppImage")
        });

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }

    let staged = target.with_extension("AppImage.new");
    std::fs::copy(new_appimage, &staged)
        .map_err(|e| format!("failed to stage AppImage to {}: {e}", staged.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&staged, &target)
        .map_err(|e| format!("failed to replace {}: {e}", target.display()))?;
    println!("Installed AppImage to {}", target.display());
    Ok(())
}

fn install_macos_dmg(dmg_path: &Path) -> Result<(), String> {
    let mount_point = std::env::temp_dir().join("tabmux-update-mount");
    let _ = std::fs::create_dir_all(&mount_point);

    let dmg_str = dmg_path
        .to_str()
        .ok_or_else(|| "invalid dmg path".to_string())?;
    let mount_str = mount_point
        .to_str()
        .ok_or_else(|| "invalid mount point".to_string())?;

    println!("Mounting {}...", dmg_path.display());
    run_interactive(
        "hdiutil",
        &["attach", "-nobrowse", "-quiet", "-mountpoint", mount_str, dmg_str],
    )?;

    let src_app = mount_point.join("tabmux.app");
    let dest_app = PathBuf::from("/Applications/tabmux.app");
    let copy_result = (|| -> Result<(), String> {
        if !src_app.exists() {
            return Err(format!("tabmux.app not found inside {}", dmg_path.display()));
        }
        if dest_app.exists() {
            let _ = std::fs::remove_dir_all(&dest_app);
        }
        run_interactive(
            "ditto",
            &[
                src_app.to_str().unwrap_or_default(),
                dest_app.to_str().unwrap_or_default(),
            ],
        )?;
        let _ = Command::new("xattr")
            .args(["-cr", "/Applications/tabmux.app"])
            .status();
        Ok(())
    })();

    let _ = Command::new("hdiutil")
        .args(["detach", "-quiet", mount_str])
        .status();
    let _ = std::fs::remove_dir(&mount_point);
    copy_result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags_correctly() {
        assert!(is_newer("v0.1.2", "0.1.1"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.1.1", "0.1.1"));
        assert!(!is_newer("v0.1.0", "0.1.1"));
    }

    #[test]
    fn selects_correct_release_asset_per_platform() {
        let assets = vec![
            ReleaseAsset {
                name: "tabmux-0.1.2-1.x86_64.rpm".into(),
                browser_download_url: "https://example.com/rpm".into(),
            },
            ReleaseAsset {
                name: "tabmux_0.1.2_amd64.deb".into(),
                browser_download_url: "https://example.com/deb".into(),
            },
            ReleaseAsset {
                name: "tabmux_0.1.2_amd64.AppImage".into(),
                browser_download_url: "https://example.com/appimage".into(),
            },
            ReleaseAsset {
                name: "tabmux_0.1.2_aarch64.dmg".into(),
                browser_download_url: "https://example.com/arm64-dmg".into(),
            },
            ReleaseAsset {
                name: "tabmux_0.1.2_x64.dmg".into(),
                browser_download_url: "https://example.com/x64-dmg".into(),
            },
        ];

        assert_eq!(
            select_asset(&assets, InstallKind::LinuxDeb, "x86_64")
                .unwrap()
                .name,
            "tabmux_0.1.2_amd64.deb"
        );
        assert_eq!(
            select_asset(&assets, InstallKind::LinuxRpm, "x86_64")
                .unwrap()
                .name,
            "tabmux-0.1.2-1.x86_64.rpm"
        );
        assert_eq!(
            select_asset(&assets, InstallKind::LinuxAppImage, "x86_64")
                .unwrap()
                .name,
            "tabmux_0.1.2_amd64.AppImage"
        );
        assert_eq!(
            select_asset(&assets, InstallKind::MacosDmg, "aarch64")
                .unwrap()
                .name,
            "tabmux_0.1.2_aarch64.dmg"
        );
        assert_eq!(
            select_asset(&assets, InstallKind::MacosDmg, "x86_64")
                .unwrap()
                .name,
            "tabmux_0.1.2_x64.dmg"
        );
    }
}
