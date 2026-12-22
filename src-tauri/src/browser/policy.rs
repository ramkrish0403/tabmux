//! Rules for pages that do not depend on a running engine.

use std::path::{Path, PathBuf};
use tauri::Url;

/// Longest file name kept for a download, in bytes. File systems allow 255.
const MAX_FILE_NAME: usize = 200;

/// The Safari release named to websites when the installed one is older or unknown.
const SAFARI: (u32, u32) = (26, 6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    Allow,
    OpenExternally,
    Block,
}

/// Decides what a page, or a frame inside one, may load. Everything not listed
/// is blocked, which covers the app's own `tauri:` and `ipc:` addresses.
pub fn navigation_for(url: &Url) -> Navigation {
    match url.scheme() {
        "http" | "https" | "about" | "blob" | "data" => Navigation::Allow,
        "mailto" => Navigation::OpenExternally,
        _ => Navigation::Block,
    }
}

/// Picks a file in `dir` that does not exist yet. `suggested` comes from the website.
pub fn unique_download_path(dir: &Path, suggested: &str) -> PathBuf {
    let base = suggested.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    let clean = if clean.is_empty() { "download" } else { clean };

    let (stem, extension) = match clean.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 20 => (stem, format!(".{ext}")),
        _ => (clean, String::new()),
    };
    let mut end = stem.len().min(MAX_FILE_NAME - extension.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = &stem[..end];

    (0..)
        .map(|n| match n {
            0 => dir.join(format!("{stem}{extension}")),
            n => dir.join(format!("{stem} ({n}){extension}")),
        })
        .find(|path| path.symlink_metadata().is_err())
        .expect("an endless range always has a free name")
}

fn version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

/// Safari's own identity. WebKit inside another app leaves out the version and
/// "Safari", which some sign-in pages refuse.
pub fn safari_user_agent(installed: Option<&str>) -> String {
    let (major, minor) = installed.and_then(version).unwrap_or(SAFARI).max(SAFARI);
    format!(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
         (KHTML, like Gecko) Version/{major}.{minor} Safari/605.1.15"
    )
}

/// Older versions cannot keep logins apart, and would mix them with the app's own data.
pub fn macos_supports_browser_tabs(product_version: &str) -> bool {
    version(product_version).is_some_and(|(major, _)| major >= 14)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_rules() {
        use Navigation::*;
        for (url, want) in [
            ("http://localhost:3000/", Allow),
            ("https://example.com/", Allow),
            ("about:blank", Allow),
            ("blob:https://example.com/1", Allow),
            ("data:text/html,hi", Allow),
            ("mailto:a@example.com", OpenExternally),
            ("tauri://localhost/", Block),
            ("ipc://localhost/pty_write", Block),
            ("asset://localhost/etc/passwd", Block),
            ("file:///etc/passwd", Block),
            ("javascript:alert(1)", Block),
            ("zoommtg://join", Block),
        ] {
            assert_eq!(navigation_for(&Url::parse(url).unwrap()), want, "{url}");
        }
    }

    #[test]
    fn download_names() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let name = |suggested: &str| {
            let path = unique_download_path(dir, suggested);
            assert_eq!(path.parent(), Some(dir), "{suggested}");
            path.file_name().unwrap().to_str().unwrap().to_string()
        };
        assert_eq!(name("report.pdf"), "report.pdf");
        std::fs::write(dir.join("report.pdf"), "").unwrap();
        assert_eq!(name("report.pdf"), "report (1).pdf");
        // A dangling link also counts as taken: writing through it would leave the folder.
        std::os::unix::fs::symlink("/nowhere/x", dir.join("report (1).pdf")).unwrap();
        assert_eq!(name("report.pdf"), "report (2).pdf");

        assert_eq!(name("../../.bashrc"), "bashrc");
        assert_eq!(name("/etc/passwd"), "passwd");
        assert_eq!(name("a\\b\n.txt"), "b.txt");
        for empty in ["", "..", "/", " . "] {
            assert_eq!(name(empty), "download", "{empty:?}");
        }
        let long = name(&format!("{}.pdf", "é".repeat(400)));
        assert!(long.len() <= 200 && long.ends_with("é.pdf"), "{long}");
    }

    #[test]
    fn safari_identity() {
        for old in [None, Some("18.1"), Some("26.6"), Some("junk")] {
            let ua = safari_user_agent(old);
            assert!(ua.contains(" Version/26.6 Safari/605.1.15"), "{ua}");
        }
        assert!(safari_user_agent(Some("26.10")).contains(" Version/26.10 "));
        assert!(safari_user_agent(Some("27.0")).contains(" Version/27.0 "));
    }

    #[test]
    fn macos_versions() {
        for (version, want) in [
            ("13.6", false),
            ("14.0", true),
            ("26.6", true),
            ("27.0.1\n", true),
            ("", false),
        ] {
            assert_eq!(macos_supports_browser_tabs(version), want, "{version:?}");
        }
    }
}
