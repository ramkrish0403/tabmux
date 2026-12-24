//! Finds and loads new versions, for the packages with a window and the one for servers.
use serde::Deserialize;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::Command;

pub const REPO: &str = "ramkrish0403/tabmux";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpdateOptions {
    pub check_only: bool,
    pub restart: bool,
}

pub fn parse_update_args(args: &[String]) -> UpdateOptions {
    let mut opts = UpdateOptions::default();
    for arg in args {
        match arg.as_str() {
            "--check" => opts.check_only = true,
            "--restart" | "-r" => opts.restart = true,
            _ => {}
        }
    }
    opts
}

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

fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches('v');
    let core = clean.split('-').next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

fn is_newer(remote_tag: &str, current_version: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current_version)) {
        (Some(remote), Some(current)) => remote > current,
        _ => {
            remote_tag.trim().trim_start_matches('v')
                != current_version.trim().trim_start_matches('v')
        }
    }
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

    serde_json::from_slice(&output.stdout).map_err(|e| format!("invalid GitHub release JSON: {e}"))
}

/// The latest release, if it is newer and the user wants more than to know about it.
pub fn find_update(
    current_version: &str,
    opts: UpdateOptions,
) -> Result<Option<GithubRelease>, String> {
    println!("Current version: v{current_version}");
    println!("Checking GitHub Releases ({REPO})...");

    let release = fetch_latest_release()?;
    if !is_newer(&release.tag_name, current_version) {
        println!("tabmux v{current_version} is already up to date.");
        return Ok(None);
    }

    println!(
        "Update available: v{current_version} -> {}",
        release.tag_name
    );
    if opts.check_only {
        println!("Run `tabmux update` to install {}.", release.tag_name);
        return Ok(None);
    }
    Ok(Some(release))
}

pub fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    println!("Downloading {url}...");
    let status = Command::new("curl")
        .args(["-4", "-fL", "--progress-bar", url, "-o"])
        .arg(dest)
        .status()
        .map_err(|e| format!("failed to execute curl: {e}"))?;

    if !status.success() {
        return Err(format!("download failed with status {status}"));
    }
    Ok(())
}

/// Everything but a clear yes means no, and so does having nobody to ask.
pub fn prompt_yes(question: &str) -> Result<bool, String> {
    if !io::stdin().is_terminal() {
        return Ok(false);
    }
    print!("{question} [y/N] ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("failed to read input: {e}"))?;
    Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_update_cli_flags() {
        let parsed = |args: &[&str]| {
            let args: Vec<_> = args.iter().map(|a| a.to_string()).collect();
            let UpdateOptions {
                check_only,
                restart,
            } = parse_update_args(&args);
            (check_only, restart)
        };
        assert_eq!(parsed(&[]), (false, false));
        assert_eq!(parsed(&["--check"]), (true, false));
        assert_eq!(parsed(&["--restart"]), (false, true));
    }

    #[test]
    fn compares_semver_tags_correctly() {
        assert!(is_newer("v0.1.2", "0.1.1"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.1.1", "0.1.1"));
        assert!(!is_newer("v0.1.0", "0.1.1"));
    }
}
