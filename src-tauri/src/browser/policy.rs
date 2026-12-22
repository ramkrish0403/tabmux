//! Rules for pages that do not depend on a running engine.

use std::path::{Path, PathBuf};
use tauri::Url;

/// Longest file name kept for a download, in bytes. File systems allow 255.
const MAX_FILE_NAME: usize = 200;

#[cfg_attr(target_os = "linux", allow(dead_code))]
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

/// Whether a new window a page asks for becomes a tab beside it. Windows opened by
/// scripts stay connected to their page, which "Sign in with…" needs to finish.
pub fn opens_as_tab(url: &Url, from_link: bool) -> bool {
    from_link && matches!(url.scheme(), "http" | "https")
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
/// Shown on macOS when a page cannot be opened. The engine on Linux has its own.
pub fn error_page(url: &str, reason: &str) -> String {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let (url, reason) = (escape(url), escape(reason));
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Could not open this page</title>\
         <style>:root{{color-scheme:light dark}}\
         body{{font:15px/1.5 system-ui;max-width:34em;margin:18vh auto;padding:0 2em}}\
         h1{{font-size:20px}}p{{overflow-wrap:anywhere}}</style>\
         <h1>Could not open this page</h1><p>{url}</p><p>{reason}</p>"
    )
}

/// The title of a login popup. It starts with the site, because the window has no
/// address bar and people type passwords into it.
pub fn popup_title(url: &Url, page_title: &str) -> String {
    let site = match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_string(),
        (None, _) => url.to_string(),
    };
    let words: Vec<_> = page_title.split_whitespace().collect();
    if words.is_empty() {
        site
    } else {
        format!("{site} \u{2014} {}", words.join(" "))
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

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
/// Safari's own identity. WebKit inside another app leaves out the version and
/// "Safari", which some sign-in pages refuse.
pub fn safari_user_agent(installed: Option<&str>) -> String {
    let (major, minor) = installed.and_then(version).unwrap_or(SAFARI).max(SAFARI);
    format!(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
         (KHTML, like Gecko) Version/{major}.{minor} Safari/605.1.15"
    )
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
/// Older versions cannot keep logins apart, and would mix them with the app's own data.
pub fn macos_supports_browser_tabs(product_version: &str) -> bool {
    version(product_version).is_some_and(|(major, _)| major >= 14)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_links_to_websites_become_tabs() {
        for (url, link, want) in [
            ("https://example.com/", true, true),
            ("http://localhost:3000/", true, true),
            // A script that opens a sign-in window needs its answer.
            ("https://accounts.example/", false, false),
            ("about:blank", true, false),
            ("blob:https://example.com/1", true, false),
        ] {
            let url = Url::parse(url).unwrap();
            assert_eq!(opens_as_tab(&url, link), want, "{url} {link}");
        }
    }

    #[test]
    fn error_page_shows_text_as_text() {
        let page = error_page(
            "https://a.example/?q=<b>&x=\"1\"",
            "It's <script>bad</script>",
        );
        assert!(page.contains("https://a.example/?q=&lt;b&gt;&amp;x=&quot;1&quot;"));
        assert!(page.contains("&lt;script&gt;bad"));
        assert!(!page.contains("<script") && !page.contains("<b>"));
    }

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
    fn popup_titles_start_with_the_site() {
        let title = |url: &str, page: &str| popup_title(&Url::parse(url).unwrap(), page);
        assert_eq!(
            title("https://accounts.google.com/x?y", " Sign in\n- Google "),
            "accounts.google.com \u{2014} Sign in - Google"
        );
        assert_eq!(title("http://localhost:3000/", ""), "localhost:3000");
        // The page cannot pass itself off as another site through its address.
        assert_eq!(
            title("https://google.com@evil.example/", ""),
            "evil.example"
        );
        assert_eq!(title("about:blank", ""), "about:blank");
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
