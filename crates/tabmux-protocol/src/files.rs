//! Markdown and HTML files and images that are shown as previews: how they are found, and
//! how the folder of one is opened to its page. The window uses this for own files, and `tabmuxd`
//! for the user's other devices.
use crate::TabKind;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

const MAX_TEXT_BYTES: u64 = 10 * 1024 * 1024;
/// Images, and what else a page loads.
const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SHARES: usize = 100;
/// Files of one page that are watched for changes.
const MAX_WATCHED: usize = 200;
/// A long name on a narrow screen takes this many lines.
const MAX_WRAPPED: usize = 4;
/// Longer words are no paths. Looking at all of a very long one would take too long.
const MAX_WORD: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedPreview {
    pub raw: String,
    pub canonical_path: String,
    pub file_name: String,
    pub kind: TabKind,
}

pub fn classify_preview_extension(path: &Path) -> Option<TabKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" | "mdx" => Some(TabKind::Markdown),
        "html" | "htm" => Some(TabKind::Html),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "bmp" => Some(TabKind::Image),
        _ => None,
    }
}

/// How large a file of this kind may be.
pub fn max_preview_bytes(kind: TabKind) -> u64 {
    match kind {
        TabKind::Markdown | TabKind::Html => MAX_TEXT_BYTES,
        _ => MAX_ASSET_BYTES,
    }
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// For one part of a path, so slashes are encoded too.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Normalize a raw path candidate scraped from terminal output or CLI input.
pub fn clean_raw_path(raw: &str) -> String {
    let mut s = raw.trim();

    // Strip paired/surrounding delimiters and trailing prose punctuation.
    loop {
        let before = s;
        s = s.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '<' | '>'));
        if s.starts_with('(') && s.ends_with(')') {
            s = &s[1..s.len() - 1];
        }
        if s.starts_with('[') && s.ends_with(']') {
            s = &s[1..s.len() - 1];
        }
        s = s.trim_end_matches([',', ';', ':', '.', ')', ']', '}']);
        if s == before {
            break;
        }
    }

    // Strip file:// URI prefix
    if let Some(rest) = s.strip_prefix("file://localhost") {
        s = rest;
    } else if let Some(rest) = s.strip_prefix("file://") {
        s = rest;
    }

    // Strip URL fragment (#L10-L20, #section)
    if let Some(hash_idx) = s.find('#') {
        s = &s[..hash_idx];
    }

    // Strip trailing :line or :line:col (only numeric segments)
    while let Some(colon_idx) = s.rfind(':') {
        let suffix = &s[colon_idx + 1..];
        let is_line_range = !suffix.is_empty()
            && suffix
                .split('-')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
        if is_line_range {
            s = &s[..colon_idx];
        } else {
            break;
        }
    }

    let decoded = percent_decode(s);

    // Expand leading ~/ to user's home directory
    if let Some(rest) = decoded.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest).to_string_lossy().into_owned();
        }
    }

    decoded
}

/// The path as people write it, if it is text.
pub fn label(path: &Path) -> Option<String> {
    label_in(path, dirs::home_dir().as_deref())
}

fn label_in(path: &Path, home: Option<&Path>) -> Option<String> {
    let text = |path: &Path| path.to_str().map(str::to_string);
    // Files are found by their real path, and the home folder may be behind a link.
    let below = |home: &Path| path.strip_prefix(home).ok().map(Path::to_path_buf);
    let rest = home.and_then(|home| below(home).or_else(|| below(&home.canonicalize().ok()?)));
    match rest {
        Some(rest) if rest.as_os_str().is_empty() => Some("~".into()),
        Some(rest) => text(&rest).map(|rest| format!("~/{rest}")),
        None => text(path),
    }
}

fn try_existing_preview(raw: &str, candidate: &Path) -> Option<ResolvedPreview> {
    let kind = classify_preview_extension(candidate)?;
    let meta = std::fs::metadata(candidate).ok()?;
    if !meta.is_file() {
        return None;
    }
    let canonical = std::fs::canonicalize(candidate).ok()?;
    let file_name = canonical
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("preview")
        .to_string();
    Some(ResolvedPreview {
        raw: raw.to_string(),
        canonical_path: canonical.to_string_lossy().into_owned(),
        file_name,
        kind,
    })
}

/// Resolve an absolute or relative path of a file to preview using best-effort heuristics:
/// 1. Direct absolute path (or `~/...`)
/// 2. Relative to `base_cwd`
/// 3. Relative to ancestor directories up to the `.git` root (or 5 levels up)
/// 4. Relative to `$HOME` (covers agents printing paths like `Sync/own_projects/...`)
pub fn resolve_preview_path(raw: &str, base_cwd: &str) -> Option<ResolvedPreview> {
    // Other devices send back the paths they got, and folders can have any name.
    let literal = Path::new(raw);
    if literal.is_absolute() {
        if let Some(hit) = try_existing_preview(raw, literal) {
            return Some(hit);
        }
    }
    let cleaned = clean_raw_path(raw);
    if cleaned.is_empty() {
        return None;
    }
    let p = Path::new(&cleaned);
    // Reject web URLs immediately
    if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
        return None;
    }

    classify_preview_extension(p)?;

    if p.is_absolute() {
        return try_existing_preview(raw, p);
    }

    let base = Path::new(base_cwd);
    if base.is_dir() {
        // 1. Direct relative to tab cwd
        if let Some(hit) = try_existing_preview(raw, &base.join(p)) {
            return Some(hit);
        }

        // 2. Walk up ancestors (stopping after git root or 5 levels)
        let mut cursor = base;
        for _ in 0..5 {
            let is_git_root = cursor.join(".git").exists();
            if let Some(parent) = cursor.parent() {
                if let Some(hit) = try_existing_preview(raw, &parent.join(p)) {
                    return Some(hit);
                }
                cursor = parent;
            } else {
                break;
            }
            if is_git_root {
                break;
            }
        }
    }

    // 3. Relative to $HOME
    if let Some(home) = dirs::home_dir() {
        if let Some(hit) = try_existing_preview(raw, &home.join(p)) {
            return Some(hit);
        }
    }

    None
}

/// What looks like the name of a file that can be previewed, in the order it appears.
/// Names that a program wrapped are there as a whole too.
pub fn mentioned(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().map(unframed).collect();
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        names_in(line, &mut found);
        let Some(start) = line.split_whitespace().last() else {
            continue;
        };
        let mut joined = start.to_string();
        for next in lines.iter().skip(at + 1).take(MAX_WRAPPED - 1) {
            let Some(word) = next.split_whitespace().next() else {
                break;
            };
            joined.push_str(word);
            names_in(&joined, &mut found);
            if word != *next {
                break;
            }
        }
    }
    found
}

/// A line without its indentation, and the box that some programs draw around text.
fn unframed(line: &str) -> &str {
    line.trim_matches(|c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '|'))
}

fn names_in(text: &str, found: &mut Vec<String>) {
    let is_name = |c: char| c.is_alphanumeric() || "_@.%+-~/".contains(c);
    let mut rest = 0;
    while let Some(at) = text[rest..].find('.').map(|at| rest + at) {
        rest = at + 1;
        let letters = text[rest..].bytes().take_while(u8::is_ascii_alphanumeric);
        let end = rest + letters.count();
        if classify_preview_extension(Path::new(&format!("a{}", &text[at..end]))).is_none() {
            continue;
        }
        let after = text[end..].chars().next();
        if after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '/')) {
            continue;
        }
        let ends_word = |c: char| c.is_whitespace() || "\"'`<>()[]".contains(c);
        let Some(first) = start_of(&text[..at], ends_word) else {
            continue;
        };
        let start = first + start_of(&text[first..at], |c| !is_name(c)).unwrap_or(0);
        let mut name = &text[start..end];
        let word = &text[first..start];
        if word.ends_with("file:") {
            name = name.strip_prefix("//").unwrap_or(name);
            name = name.strip_prefix("localhost").unwrap_or(name);
        } else if word.contains("://") || name.starts_with("//") {
            continue;
        }
        if !name.starts_with('.') || name.contains('/') {
            found.push(name.into());
        }
    }
}

/// Where the last word of a text starts. Nothing if it is too long to be a path.
fn start_of(text: &str, ends_word: impl Fn(char) -> bool) -> Option<usize> {
    let mut start = text.len();
    for (at, c) in text.char_indices().rev() {
        if ends_word(c) {
            return Some(start);
        }
        if text.len() - at > MAX_WORD {
            return None;
        }
        start = at;
    }
    Some(start)
}

/// When the file was saved, in milliseconds since 1970.
pub fn modified_ms(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let since = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(since.as_millis() as u64)
}

/// Previewed files whose pages can load what is in their folder, each with a random token.
#[derive(Default)]
pub struct Shares(Mutex<Vec<Share>>);

struct Share {
    token: String,
    file: PathBuf,
    version: u64,
    /// What the page loaded, and when it had been saved.
    loaded: HashMap<PathBuf, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shared {
    /// What `Shares::read` takes, encoded for an address.
    pub target: String,
    /// Changes when the file does, or something its page loaded.
    pub version: u64,
}

#[derive(Debug)]
pub struct Content {
    pub mime: &'static str,
    pub body: Vec<u8>,
}

/// The HTTP status and a word about it.
type Refusal = (u16, &'static str);

impl Share {
    /// Remembers when a file had been saved.
    fn saw(&mut self, file: PathBuf, modified: u64) {
        let is_known = self.loaded.contains_key(&file);
        if !is_known && self.loaded.len() >= MAX_WATCHED {
            return;
        }
        let before = self.loaded.insert(file, modified);
        if before.is_some_and(|before| before != modified) {
            self.version = modified.max(self.version + 1);
        }
    }
}

impl Shares {
    /// Never held while the disk is used.
    fn all(&self) -> MutexGuard<'_, Vec<Share>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Lets the page of a file load its folder, and tells the current version. The path
    /// has to be canonical. Returns nothing if the file is gone.
    pub fn share(&self, file: &Path) -> Option<Shared> {
        let modified = modified_ms(file)?;
        let name = percent_encode(file.file_name()?.to_str()?);
        let loaded: Vec<PathBuf> = {
            let all = self.all();
            let known = all.iter().find(|s| s.file == file);
            known.map_or_else(Vec::new, |s| s.loaded.keys().cloned().collect())
        };
        // What was deleted counts as changed.
        let times = loaded.into_iter().map(|path| {
            let modified = modified_ms(&path).unwrap_or(0);
            (path, modified)
        });
        let times: Vec<_> = times.collect();

        let mut all = self.all();
        let mut share = match all.iter().position(|s| s.file == file) {
            Some(at) => all.remove(at),
            None => Share {
                token: random_token(),
                file: file.into(),
                version: modified,
                loaded: HashMap::from([(file.into(), modified)]),
            },
        };
        for (path, modified) in times {
            share.saw(path, modified);
        }
        let shared = Shared {
            target: format!("{}/{name}", share.token),
            version: share.version,
        };
        // The ones that were not asked for longest go first.
        if all.len() >= MAX_SHARES {
            all.remove(0);
        }
        all.push(share);
        Some(shared)
    }

    /// Reads what a page asks for: `token/path`. With `raw` it comes as it is on the
    /// disk. Otherwise pages get a script that tells where they are scrolled to.
    pub fn read(&self, target: &str, raw: bool) -> Result<Content, Refusal> {
        const MISSING: Refusal = (404, "Not Found");
        const FORBIDDEN: Refusal = (403, "Forbidden");
        let (token, path) = target.split_once('/').unwrap_or((target, ""));
        if path.is_empty() {
            return Err(MISSING);
        }
        let shared = {
            let all = self.all();
            let share = all.iter().find(|s| s.token == token);
            share.map(|s| s.file.clone())
        };
        let folder = shared.as_deref().and_then(Path::parent).ok_or(FORBIDDEN)?;
        let file = folder.join(percent_decode(path));
        let file = std::fs::canonicalize(file).map_err(|_| MISSING)?;
        if !file.starts_with(folder) || !file.is_file() {
            return Err(FORBIDDEN);
        }
        let is_page = classify_preview_extension(&file) == Some(TabKind::Html);
        let largest = match is_page {
            true => MAX_TEXT_BYTES,
            false => MAX_ASSET_BYTES,
        };
        if std::fs::metadata(&file).map_err(|_| MISSING)?.len() > largest {
            return Err((413, "Content Too Large"));
        }
        // Asked before reading, so that a change meanwhile is noticed.
        let modified = modified_ms(&file).unwrap_or(0);
        let mut body = std::fs::read(&file).map_err(|_| (500, "Read Error"))?;
        if is_page && !raw {
            body.extend_from_slice(b"<script>");
            body.extend_from_slice(include_bytes!("place.js").trim_ascii());
            body.extend_from_slice(b"</script>");
        }
        let mime = guess_mime(&file);
        if let Some(share) = self.all().iter_mut().find(|s| s.token == token) {
            share.saw(file, modified);
        }
        Ok(Content { mime, body })
    }

    /// Ends all of them. Whoever still shows a file has to share it again.
    pub fn clear(&self) {
        self.all().clear();
    }
}

fn random_token() -> String {
    let mut buf = [0u8; 16];
    let random = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf));
    random.expect("the system has random numbers");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

fn guess_mime(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|e| e.to_str());
    match extension.map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("bmp") => "image/bmp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("pdf") => "application/pdf",
        Some("md" | "markdown" | "mdx" | "txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A folder with files in it. Their content is their name.
    fn folder(files: &[&str]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for file in files {
            fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            fs::write(root.join(file), file).unwrap();
        }
        (dir, root)
    }

    #[test]
    fn shortens_paths_in_a_home_folder_behind_a_link() {
        let (_dir, root) = folder(&["real/site/index.html"]);
        let home = root.join("home");
        std::os::unix::fs::symlink(root.join("real"), &home).unwrap();
        let short = |path: PathBuf| label_in(&path, Some(&home)).unwrap();
        assert_eq!(short(home.join("site")), "~/site");
        assert_eq!(short(root.join("real/site")), "~/site");
        assert_eq!(short(root.join("real")), "~");
        assert_eq!(short("/etc/hosts".into()), "/etc/hosts");
    }

    /// As if the file had been saved this many seconds later.
    fn save_later(file: &Path, seconds: u64) {
        let time = fs::metadata(file).unwrap().modified().unwrap();
        let file = fs::File::options().write(true).open(file).unwrap();
        file.set_modified(time + std::time::Duration::from_secs(seconds))
            .unwrap();
    }

    fn body(shares: &Shares, target: &str) -> Result<String, u16> {
        let read = shares.read(target, true).map_err(|(status, _)| status);
        read.map(|content| String::from_utf8(content.body).unwrap())
    }

    #[test]
    fn cleans_raw_paths_with_delimiters_file_uri_and_line_numbers() {
        assert_eq!(clean_raw_path("`docs/spec.md:12-20`"), "docs/spec.md");
        assert_eq!(
            clean_raw_path("(file:///tmp/my%20doc.html#L10)"),
            "/tmp/my doc.html"
        );
        assert_eq!(clean_raw_path("\"./README.md:42:5\","), "./README.md");
        assert_eq!(clean_raw_path("docs/plan.md."), "docs/plan.md");
        assert_eq!(clean_raw_path("docs/plan.md:"), "docs/plan.md");
        assert_eq!(clean_raw_path("[index.htm]"), "index.htm");
    }

    #[test]
    fn finds_names_behind_any_kind_of_space() {
        for space in ["\u{a0}", "\u{202f}", "\u{3000}"] {
            assert_eq!(mentioned(&format!("❯{space}docs/a.md")), ["docs/a.md"]);
        }
        assert_eq!(mentioned("\u{3000}file:///a.md"), ["/a.md"]);
        assert_eq!(mentioned("\u{3000}https://a.example/a.md"), [""; 0]);
    }

    #[test]
    fn strange_output_does_not_take_long() {
        for piece in [".md", "a.md/", "a.md ", "https://a.md?", "ä.md"] {
            let started = std::time::Instant::now();
            let names = mentioned(&piece.repeat(100_000 / piece.len()));
            let bytes: usize = names.iter().map(String::len).sum();
            let took = started.elapsed().as_secs();
            assert!(
                bytes < 100_000_000 && took < 5,
                "{piece}: {bytes}, {took} s"
            );
        }
    }

    #[test]
    fn a_path_that_exists_is_taken_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["C# projects", "100%25", "a:1"] {
            let folder = dir.path().canonicalize().unwrap().join(name);
            fs::create_dir(&folder).unwrap();
            let file = folder.join("plan.md");
            fs::write(&file, "x").unwrap();
            let file = file.to_str().unwrap();
            let found = resolve_preview_path(file, "").unwrap();
            assert_eq!(found.canonical_path, file);
        }
    }

    #[test]
    fn decodes_the_end_of_a_path_too() {
        assert_eq!(percent_decode("a%20b%21"), "a b!");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%4"), "%4");
        assert_eq!(percent_decode(&percent_encode("ä b/%.md")), "ä b/%.md");
    }

    #[test]
    fn resolves_absolute_relative_and_git_root_paths() {
        let (_dir, root) = folder(&[
            "repo/.git/HEAD",
            "repo/docs/plan.md",
            "repo/web/src/prototype.html",
            "repo/shots/a.PNG",
            "outside.md",
        ]);
        let sub = root.join("repo/web/src");
        let resolve = |raw: &str| resolve_preview_path(raw, sub.to_str().unwrap());

        let near = resolve("prototype.html").unwrap();
        assert_eq!(near.kind, TabKind::Html);
        assert_eq!(near.file_name, "prototype.html");
        // Repo-relative path from a nested folder.
        let above = resolve("docs/plan.md:10").unwrap();
        assert_eq!(above.kind, TabKind::Markdown);
        assert_eq!(above.file_name, "plan.md");
        let plan = root.join("repo/docs/plan.md");
        let absolute = resolve(plan.to_str().unwrap()).unwrap();
        assert_eq!(absolute.canonical_path, plan.to_str().unwrap());

        for name in ["shots/a.PNG", "../repo/shots/a.PNG"] {
            let shot = resolve(name).unwrap();
            assert_eq!(
                (shot.kind, shot.file_name.as_str()),
                (TabKind::Image, "a.PNG")
            );
        }

        for wrong in ["docs/missing.md", "https://example.com/index.html", "docs"] {
            assert!(resolve(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn finds_files_that_were_mentioned() {
        let found = |text: &str| mentioned(text);
        assert_eq!(
            found("Wrote `/tmp/a.html`, ./docs/plan.md:12-20 and (~/n/todo.markdown#L5)."),
            ["/tmp/a.html", "./docs/plan.md", "~/n/todo.markdown"]
        );
        assert_eq!(
            found("file:///home/u/index.htm file://localhost/x.md Größe.md"),
            ["/home/u/index.htm", "/x.md", "Größe.md"]
        );
        assert_eq!(
            found("Saved shots/home@2x.png (and ./b.JPEG), not c.pngx"),
            ["shots/home@2x.png", "./b.JPEG"]
        );
        for other in [
            "https://example.com/docs/index.html",
            "http://localhost:3000/a.md",
            "src/main.rs a.md5 x.html_old y.html/z",
            ".md",
        ] {
            assert_eq!(found(other), Vec::<String>::new(), "{other}");
        }
    }

    #[test]
    fn finds_names_that_were_wrapped() {
        let text = "● Wrote docs/specs/2026-12-23-files-\n  design.md for you\n";
        let found = mentioned(text);
        let whole = "docs/specs/2026-12-23-files-design.md".to_string();
        assert!(found.contains(&whole), "{found:?}");
        let text = "│ /home/somebody/with/a/very/long/ │\n│ path/that/takes/three/lines/of-  │\n│ text.html                        │";
        let found = mentioned(text);
        let whole = "/home/somebody/with/a/very/long/path/that/takes/three/lines/of-text.html";
        assert!(found.contains(&whole.to_string()), "{found:?}");
    }

    #[test]
    fn opens_only_the_folder_of_a_file() {
        let (_dir, root) = folder(&["site/a b.html", "site/css/x.css", "secret.txt"]);
        std::os::unix::fs::symlink(root.join("secret.txt"), root.join("site/link.txt")).unwrap();
        let shares = Shares::default();
        let shared = shares.share(&root.join("site/a b.html")).unwrap();
        let (token, name) = shared.target.split_once('/').unwrap();
        assert_eq!((token.len(), name), (32, "a%20b.html"));

        assert_eq!(body(&shares, &shared.target), Ok("site/a b.html".into()));
        let css = shares.read(&format!("{token}/css/x.css"), false).unwrap();
        assert_eq!(css.mime, "text/css; charset=utf-8");
        assert_eq!(css.body, b"site/css/x.css");
        for outside in ["../secret.txt", "%2e%2e/secret.txt", "link.txt", "css"] {
            assert_eq!(
                body(&shares, &format!("{token}/{outside}")),
                Err(403),
                "{outside}"
            );
        }
        assert_eq!(body(&shares, &format!("{token}/gone.css")), Err(404));
        assert_eq!(body(&shares, token), Err(404));
        assert_eq!(body(&shares, "0123/a%20b.html"), Err(403));
        assert_eq!(body(&shares, "/a%20b.html"), Err(403));

        shares.clear();
        assert_eq!(body(&shares, &shared.target), Err(403));
    }

    #[test]
    fn a_version_changes_with_everything_the_page_loaded() {
        let (_dir, root) = folder(&["a.html", "b.html", "used.css", "unused.css"]);
        let shares = Shares::default();
        let page = root.join("a.html");
        // Styles are often newer than the page. That is no change.
        save_later(&root.join("used.css"), 50);
        let first = shares.share(&page).unwrap();
        assert_eq!(Some(first.version), modified_ms(&page));
        let (token, _) = first.target.split_once('/').unwrap();
        body(&shares, &first.target).unwrap();
        body(&shares, &format!("{token}/used.css")).unwrap();
        assert_eq!(shares.share(&page).unwrap(), first);

        save_later(&root.join("unused.css"), 100);
        assert_eq!(shares.share(&page).unwrap(), first);
        save_later(&root.join("used.css"), 100);
        let second = shares.share(&page).unwrap();
        assert!(second.version > first.version);
        assert_eq!(second.target, first.target);
        assert_eq!(shares.share(&page).unwrap(), second);
        save_later(&page, 1);
        assert!(shares.share(&page).unwrap().version > second.version);

        // Another page has nothing to do with it.
        let other = shares.share(&root.join("b.html")).unwrap();
        assert_ne!(other.target.split('/').next(), Some(token));
        fs::remove_file(&page).unwrap();
        assert_eq!(shares.share(&page), None);
    }

    #[test]
    fn notices_a_change_that_a_page_loaded_before_anybody_asked() {
        let (_dir, root) = folder(&["a.html"]);
        let shares = Shares::default();
        let page = root.join("a.html");
        let first = shares.share(&page).unwrap();
        save_later(&page, 5);
        body(&shares, &first.target).unwrap();
        assert!(shares.share(&page).unwrap().version > first.version);
    }

    #[test]
    fn adds_the_script_only_to_pages_that_are_shown() {
        let (_dir, root) = folder(&["a.html", "b.css"]);
        let shares = Shares::default();
        let target = shares.share(&root.join("a.html")).unwrap().target;
        let shown = shares.read(&target, false).unwrap();
        let shown = String::from_utf8(shown.body).unwrap();
        let script = shown.strip_prefix("a.html").unwrap();
        assert!(script.starts_with("<script>") && script.ends_with("</script>"));
        assert_eq!(body(&shares, &target), Ok("a.html".into()));
        let css = shares.read(&target.replace("a.html", "b.css"), false);
        assert_eq!(css.unwrap().body, b"b.css");
    }

    #[test]
    fn forgets_what_was_not_shown_for_long() {
        let names: Vec<String> = (0..MAX_SHARES + 1).map(|n| format!("{n}.md")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_dir, root) = folder(&names);
        let shares = Shares::default();
        let mut targets = Vec::new();
        for (n, name) in names.iter().enumerate() {
            targets.push(shares.share(&root.join(name)).unwrap().target);
            // The first one stays on the screen.
            assert_eq!(
                shares.share(&root.join("0.md")).unwrap().target,
                targets[0],
                "{n}"
            );
        }
        assert!(body(&shares, &targets[0]).is_ok());
        assert_eq!(body(&shares, &targets[1]), Err(403));
        assert!(body(&shares, targets.last().unwrap()).is_ok());
    }
}
