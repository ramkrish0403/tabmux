//! Site icons of browser tabs. They are saved, so a tab shows its icon before its page opens.

use super::profiles::create_private_dir;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::AsyncReadExt;
use uuid::Uuid;

const MAX_ICON_BYTES: usize = 256 * 1024;

/// Runs in the page, out of reach of the page's own scripts. It answers with four
/// lines: the site, a mark for the icons the page names, the address of the one to
/// use, and its content when the page may read it. Without a change since the mark
/// in `known` it gives no answer, so a page is not asked for its icon all the time.
const FIND_ICON: &str = r#"
if (!/^https?:$/.test(location.protocol)) return "";
const score = (link) => {
  if (link.type === "image/svg+xml" || /\.svg($|[?#])/.test(link.href)) return 3000;
  const size = parseInt(link.getAttribute("sizes")) || 16;
  return size < 32 ? size : 2000 - Math.min(size, 1900);
};
const icons = [...document.querySelectorAll('link[rel~="icon" i][href]')]
  .filter((link) => !link.media || matchMedia(link.media).matches)
  .sort((a, b) => score(b) - score(a))
  .map((link) => link.href);
icons.push(new URL("/favicon.ico", location.href).href);
let mark = 0;
for (const char of icons.join(" ")) mark = (mark * 31 + char.codePointAt(0)) | 0;
if (String(mark) === known) return "";
const answer = (icon, content) => [location.origin, mark, icon, content].join("\n");
for (const icon of icons) {
  try {
    const response = await fetch(icon, { signal: AbortSignal.timeout(8000) });
    if (!response.ok) continue;
    const blob = await response.blob();
    if (blob.size === 0 || blob.size > max) continue;
    const url = await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result);
      reader.onerror = reject;
      reader.readAsDataURL(blob);
    });
    return answer(icon, url.slice(url.indexOf(",") + 1));
  } catch {
    // Other sites' icons are often off limits to the page.
    if (/^https?:/.test(icon)) return answer(icon, "");
  }
}
return answer("", "");
"#;

pub fn find_script(known: &str) -> String {
    let known = serde_json::Value::from(known);
    format!("const known = {known};\nconst max = {MAX_ICON_BYTES};{FIND_ICON}")
}

/// What the page answered.
pub struct Answer {
    pub site: String,
    pub mark: String,
    address: String,
    bytes: Option<Vec<u8>>,
}

impl Answer {
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.splitn(4, '\n');
        let (site, mark) = (lines.next()?, lines.next()?);
        let (address, content) = (lines.next()?, lines.next()?);
        Some(Self {
            site: site.into(),
            mark: mark.into(),
            address: address.into(),
            bytes: STANDARD.decode(content).ok().filter(|b| !b.is_empty()),
        })
    }

    /// The icon as an image the interface can show, or None without a usable one.
    pub async fn image(self) -> Option<String> {
        let bytes = match self.bytes {
            Some(bytes) => bytes,
            None => download(&self.address).await?,
        };
        data_url(&bytes)
    }
}

/// Gets an icon the page may not read. No logins are sent along.
async fn download(address: &str) -> Option<Vec<u8>> {
    if !address.starts_with("https://") && !address.starts_with("http://") {
        return None;
    }
    let mut curl = tokio::process::Command::new("curl")
        .args(["-q", "-sfL", "-A", "Mozilla/5.0", "--max-time", "10"])
        .args(["--proto", "=http,https", "--proto-redir", "=http,https"])
        .args(["--url", address])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    let mut content = curl.stdout.take()?.take(MAX_ICON_BYTES as u64 + 1);
    content.read_to_end(&mut bytes).await.ok()?;
    if bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    curl.wait().await.ok()?.success().then_some(bytes)
}

/// Servers often send icons under a wrong type, so only the content counts.
fn data_url(bytes: &[u8]) -> Option<String> {
    let kind = match bytes {
        _ if bytes.len() > MAX_ICON_BYTES => return None,
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0, 0, 1 | 2, 0, ..] => "x-icon",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [0xff, 0xd8, 0xff, ..] => "jpeg",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        _ => {
            let start = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_lowercase();
            let is_svg = start.contains("<svg") && !start.contains("<html");
            is_svg.then_some("svg+xml")?
        }
    };
    Some(format!(
        "data:image/{kind};base64,{}",
        STANDARD.encode(bytes)
    ))
}

/// The saved icons: one file per tab with the site and the image.
pub struct Icons {
    dir: PathBuf,
}

impl Icons {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path(&self, tab_id: &str) -> Option<PathBuf> {
        let id = Uuid::parse_str(tab_id).ok()?;
        Some(self.dir.join(id.to_string()))
    }

    fn read(&self, tab_id: &str) -> Option<(String, String)> {
        let text = std::fs::read_to_string(self.path(tab_id)?).ok()?;
        let (site, icon) = text.split_once('\n')?;
        icon.starts_with("data:image/")
            .then(|| (site.into(), icon.into()))
    }

    /// Notes what was found on a tab's page. Returns what to show from now on, or
    /// None when nothing changes. A site keeps its icon when a later look fails.
    pub fn update(&self, tab_id: &str, site: &str, icon: Option<String>) -> Option<Option<String>> {
        let saved = self.read(tab_id);
        let same_site = saved.as_ref().is_some_and(|(s, _)| s == site);
        match icon {
            Some(icon) if saved == Some((site.into(), icon.clone())) => None,
            Some(icon) => {
                if let Err(e) = self.write(tab_id, site, &icon) {
                    eprintln!("tabmux: could not save a site icon: {e}");
                }
                Some(Some(icon))
            }
            None if saved.is_none() || same_site => None,
            None => {
                let _ = std::fs::remove_file(self.path(tab_id)?);
                Some(None)
            }
        }
    }

    fn write(&self, tab_id: &str, site: &str, icon: &str) -> std::io::Result<()> {
        let Some(path) = self.path(tab_id) else {
            return Ok(());
        };
        create_private_dir(&self.dir)?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true).mode(0o600);
        write!(options.open(path)?, "{site}\n{icon}")
    }

    /// The icons of these tabs. Those of all other tabs are deleted.
    pub fn load(&self, live_ids: &[String]) -> HashMap<String, String> {
        for file in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if !live_ids.iter().any(|id| file.file_name() == id.as_str()) {
                let _ = std::fs::remove_file(file.path());
            }
        }
        let icon = |id: &String| Some((id.clone(), self.read(id)?.1));
        live_ids.iter().filter_map(icon).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    #[test]
    fn only_images_become_icons() {
        let kind =
            |bytes: &[u8]| data_url(bytes).map(|url| url.split(';').next().unwrap().to_string());
        for (bytes, expected) in [
            (PNG, "data:image/png"),
            (b"\x00\x00\x01\x00\x02".as_slice(), "data:image/x-icon"),
            (b"GIF89a..", "data:image/gif"),
            (b"\xff\xd8\xff\xe0", "data:image/jpeg"),
            (b"RIFF\x00\x00\x00\x00WEBPVP8 ", "data:image/webp"),
            (b"<svg xmlns='x'></svg>", "data:image/svg+xml"),
            (
                b"\xef\xbb\xbf\n<?xml version='1.0'?><!-- a --><svg/>",
                "data:image/svg+xml",
            ),
        ] {
            assert_eq!(kind(bytes).as_deref(), Some(expected));
        }
        for bytes in [
            b"".as_slice(),
            b"<!DOCTYPE html><html><body><svg></svg></body></html>",
            b"Not found",
        ] {
            assert_eq!(kind(bytes), None);
        }
        let mut large = PNG.to_vec();
        large.resize(MAX_ICON_BYTES + 1, 0);
        assert_eq!(kind(&large), None);
    }

    #[test]
    fn reads_what_the_page_answered() {
        let text = "https://a.example\n-17\nhttps://a.example/i.png\niVBORw0KGgpyZXN0";
        let answer = Answer::parse(text).unwrap();
        assert_eq!((&*answer.site, &*answer.mark), ("https://a.example", "-17"));
        assert_eq!(answer.address, "https://a.example/i.png");
        assert_eq!(answer.bytes.as_deref(), Some(PNG));
        // The page may not read it, so it has to be fetched.
        let answer = Answer::parse("https://a.example\n5\nhttps://cdn.example/i.png\n").unwrap();
        assert_eq!(answer.bytes, None);
        for nothing in ["", "https://a.example", "https://a.example\n5\nx"] {
            assert!(Answer::parse(nothing).is_none(), "{nothing}");
        }
    }

    #[test]
    fn an_icon_stays_until_the_tab_shows_another_site() {
        let tmp = tempfile::tempdir().unwrap();
        let icons = Icons::new(tmp.path().join("icons"));
        let (tab, other) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
        let png = || data_url(PNG);
        assert_eq!(icons.update(&tab, "https://a.example", png()), Some(png()));
        assert_eq!(
            icons.update(&tab, "https://a.example", png()),
            None,
            "nothing new"
        );
        assert_eq!(
            icons.update(&tab, "https://a.example", None),
            None,
            "a failed look"
        );
        assert_eq!(icons.update(&other, "https://a.example", None), None);
        icons.update(&other, "https://b.example", png());

        // The next window finds them, but not those of closed tabs.
        let next = Icons::new(tmp.path().join("icons"));
        assert_eq!(
            next.load(std::slice::from_ref(&tab)),
            HashMap::from([(tab.clone(), png().unwrap())])
        );
        assert_eq!(next.load(&[tab.clone(), other]).len(), 1);

        assert_eq!(next.update(&tab, "https://c.example", None), Some(None));
        assert!(next.load(&[tab]).is_empty());
    }

    #[test]
    fn only_tab_ids_become_file_names() {
        let tmp = tempfile::tempdir().unwrap();
        let icons = Icons::new(tmp.path().join("icons"));
        icons.update("../escaped", "https://a.example", data_url(PNG));
        assert!(!tmp.path().join("escaped").exists());
    }

    #[test]
    fn the_known_mark_cannot_break_out_of_the_script() {
        let script = find_script("\";alert(1)//");
        assert!(script.contains(r#"const known = "\";alert(1)//";"#));
    }
}
