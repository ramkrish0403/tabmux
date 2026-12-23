use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use tabmux_protocol::{
    default_socket_path, ClientRequest, RequestEnvelope, ResponsePayload, ServerMessage, TabKind,
    MAX_FRAME_LEN,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

const MAX_PREVIEW_BYTES: u64 = 10 * 1024 * 1024; // 10 MiB

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedPreview {
    pub raw: String,
    pub canonical_path: String,
    pub file_name: String,
    pub kind: TabKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewFileContent {
    pub canonical_path: String,
    pub file_name: String,
    pub kind: TabKind,
    pub content: String,
    pub modified_ms: u64,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_url: Option<String>,
}

pub fn classify_preview_extension(path: &Path) -> Option<TabKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "md" | "markdown" | "mdx" => Some(TabKind::Markdown),
        "html" | "htm" => Some(TabKind::Html),
        _ => None,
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

fn percent_encode_segment(input: &str) -> String {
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
        s = s.trim_end_matches(|c: char| matches!(c, ',' | ';' | ':' | '.' | ')' | ']' | '}'));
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

/// Resolve an absolute or relative `.md`/`.html` path using best-effort heuristics:
/// 1. Direct absolute path (or `~/...`)
/// 2. Relative to `base_cwd`
/// 3. Relative to ancestor directories up to the `.git` root (or 5 levels up)
/// 4. Relative to `$HOME` (covers agents printing paths like `Sync/own_projects/...`)
pub fn resolve_preview_path(raw: &str, base_cwd: &str) -> Option<ResolvedPreview> {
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

pub fn stat_preview_mtime(file_path: &str) -> Option<u64> {
    let meta = std::fs::metadata(file_path).ok()?;
    let modified = meta.modified().ok()?;
    let dur = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(dur.as_millis() as u64)
}

pub fn read_preview_file(
    file_path: &str,
    html_url: Option<String>,
) -> Result<PreviewFileContent, String> {
    let canonical = std::fs::canonicalize(file_path)
        .map_err(|e| format!("file not found ({file_path}): {e}"))?;
    let kind = classify_preview_extension(&canonical)
        .ok_or_else(|| format!("unsupported preview file type: {}", canonical.display()))?;
    let meta = std::fs::metadata(&canonical)
        .map_err(|e| format!("failed to stat {}: {e}", canonical.display()))?;
    if !meta.is_file() {
        return Err(format!("not a regular file: {}", canonical.display()));
    }
    if meta.len() > MAX_PREVIEW_BYTES {
        return Err(format!(
            "file too large to preview ({} bytes, max {} MiB)",
            meta.len(),
            MAX_PREVIEW_BYTES / (1024 * 1024)
        ));
    }

    let bytes = std::fs::read(&canonical)
        .map_err(|e| format!("failed to read {}: {e}", canonical.display()))?;
    let content = String::from_utf8_lossy(&bytes).into_owned();
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let file_name = canonical
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("preview")
        .to_string();

    Ok(PreviewFileContent {
        canonical_path: canonical.to_string_lossy().into_owned(),
        file_name,
        kind,
        content,
        modified_ms,
        size_bytes: meta.len(),
        html_url,
    })
}

/// Asks the running daemon for one thing and waits for its answer.
fn send_cli_request(sock: &Path, request: ClientRequest) -> Result<ResponsePayload, String> {
    let mut stream = UnixStream::connect(sock).map_err(|e| {
        format!(
            "tabmux is not running (could not connect to {}): {e}",
            sock.display()
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    let env = RequestEnvelope { id: 1, request };
    let payload = serde_json::to_vec(&env).map_err(|e| format!("serialize error: {e}"))?;
    let len = (payload.len() as u32).to_be_bytes();
    stream
        .write_all(&len)
        .and_then(|_| stream.write_all(&payload))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("failed to talk to tabmuxd: {e}"))?;

    let unreadable = |e: &dyn std::fmt::Display| format!("failed to read daemon response: {e}");
    loop {
        let mut len = [0u8; 4];
        stream.read_exact(&mut len).map_err(|e| unreadable(&e))?;
        let len = u32::from_be_bytes(len) as usize;
        if len > MAX_FRAME_LEN {
            return Err(unreadable(&"it is too large"));
        }
        let mut body = vec![0u8; len];
        stream.read_exact(&mut body).map_err(|e| unreadable(&e))?;
        match serde_json::from_slice(&body).map_err(|e| unreadable(&e))? {
            ServerMessage::Response { payload: ResponsePayload::Error { message }, .. } => {
                return Err(message)
            }
            ServerMessage::Response { payload, .. } => return Ok(payload),
            ServerMessage::Event { .. } => {}
        }
    }
}

/// The terminal tab this command runs in, if any.
fn calling_tab() -> Option<String> {
    std::env::var("TABMUX_TAB_ID").ok().filter(|s| !s.is_empty())
}

/// CLI entrypoint for `tabmux open <path>`.
pub fn open_file_cli(raw_path: &str) -> Result<(), String> {
    let cwd = std::env::current_dir()
        .map_err(|e| format!("failed to get current directory: {e}"))?;
    let cwd_str = cwd.to_string_lossy().into_owned();

    let resolved = resolve_preview_path(raw_path, &cwd_str).ok_or_else(|| {
        format!(
            "could not resolve a Markdown (.md) or HTML (.html) file from '{raw_path}'. \
             Web addresses start with http:// or https://"
        )
    })?;

    let request = ClientRequest::OpenPreviewTab {
        workspace_id: None,
        source_tab_id: calling_tab(),
        file_path: resolved.canonical_path.clone(),
        kind: resolved.kind,
        name: Some(resolved.file_name.clone()),
    };
    send_cli_request(&default_socket_path(), request)?;

    println!("Opened {} in tabmux", resolved.canonical_path);
    Ok(())
}

pub fn is_web_url(raw: &str) -> bool {
    let raw = raw.to_ascii_lowercase();
    raw.starts_with("http://") || raw.starts_with("https://")
}

/// CLI entrypoint for `tabmux open <url>`.
pub fn open_url_cli(url: &str) -> Result<(), String> {
    open_url(&default_socket_path(), url, calling_tab())?;
    println!("Opened {url} in tabmux");
    Ok(())
}

fn open_url(sock: &Path, url: &str, source_tab_id: Option<String>) -> Result<(), String> {
    // A daemon from before browser tabs would drop the connection instead of answering.
    match send_cli_request(sock, ClientRequest::GetState)? {
        ResponsePayload::State { state } if state.supports_browser_tabs => {}
        _ => return Err("Fully quit and reopen tabmux to use browser tabs.".into()),
    }
    let request = ClientRequest::OpenBrowserTab {
        workspace_id: None,
        source_tab_id,
        url: url.into(),
        profile_id: None,
        reuse: true,
    };
    send_cli_request(sock, request).map(|_| ())
}

/// Loopback-only, token-gated static file server for sandboxed HTML previews.
/// Only directories explicitly opened as HTML preview tabs can be accessed,
/// and all relative CSS/JS/image/HTML assets inside that folder work seamlessly.
pub struct PreviewHttpServer {
    state: Arc<Mutex<Option<RunningPreviewServer>>>,
}

struct RunningPreviewServer {
    port: u16,
    roots_by_token: Arc<Mutex<HashMap<String, PathBuf>>>,
    tokens_by_root: HashMap<PathBuf, String>,
}

impl PreviewHttpServer {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn register_html_file(&self, canonical_file: &Path) -> Result<String, String> {
        let parent = canonical_file
            .parent()
            .ok_or_else(|| "HTML file has no parent directory".to_string())?
            .to_path_buf();
        let file_name = canonical_file
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| "invalid HTML filename".to_string())?;

        let mut guard = self.state.lock().await;
        if guard.is_none() {
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(|e| format!("failed to bind local preview server: {e}"))?;
            let port = listener
                .local_addr()
                .map_err(|e| format!("failed to inspect preview server port: {e}"))?
                .port();
            let roots_by_token: Arc<Mutex<HashMap<String, PathBuf>>> =
                Arc::new(Mutex::new(HashMap::new()));
            let serve_roots = Arc::clone(&roots_by_token);

            tokio::spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let roots = Arc::clone(&serve_roots);
                    tokio::spawn(async move {
                        handle_http_connection(socket, roots).await;
                    });
                }
            });

            *guard = Some(RunningPreviewServer {
                port,
                roots_by_token,
                tokens_by_root: HashMap::new(),
            });
        }

        let server = guard.as_mut().unwrap();
        let token = if let Some(existing) = server.tokens_by_root.get(&parent) {
            existing.clone()
        } else {
            let tok = generate_random_token();
            server
                .roots_by_token
                .lock()
                .await
                .insert(tok.clone(), parent.clone());
            server.tokens_by_root.insert(parent, tok.clone());
            tok
        };

        Ok(format!(
            "http://127.0.0.1:{}/{}/{}",
            server.port,
            token,
            percent_encode_segment(file_name)
        ))
    }
}

fn generate_random_token() -> String {
    let mut buf = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    } else {
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        buf[..16].copy_from_slice(&now.to_be_bytes());
    }
    let mut s = String::with_capacity(32);
    for b in buf {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

async fn handle_http_connection(
    mut stream: tokio::net::TcpStream,
    roots: Arc<Mutex<HashMap<String, PathBuf>>>,
) {
    let mut buf = [0u8; 4096];
    let n = match stream.read(&mut buf).await {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let req = String::from_utf8_lossy(&buf[..n]);
    let first_line = match req.lines().next() {
        Some(l) => l,
        None => return,
    };
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("");
    if method != "GET" && method != "HEAD" {
        let _ = write_http_error(&mut stream, 405, "Method Not Allowed").await;
        return;
    }

    let path_only = raw_target.split('?').next().unwrap_or(raw_target);
    let trimmed = path_only.trim_start_matches('/');
    let mut segs = trimmed.splitn(2, '/');
    let token = segs.next().unwrap_or("");
    let rel_encoded = segs.next().unwrap_or("");
    if token.is_empty() || rel_encoded.is_empty() {
        let _ = write_http_error(&mut stream, 404, "Not Found").await;
        return;
    }

    let root = {
        let guard = roots.lock().await;
        guard.get(token).cloned()
    };
    let Some(root_dir) = root else {
        let _ = write_http_error(&mut stream, 403, "Forbidden").await;
        return;
    };

    let rel_decoded = percent_decode(rel_encoded);
    let candidate = root_dir.join(&rel_decoded);
    let Ok(canonical) = std::fs::canonicalize(&candidate) else {
        let _ = write_http_error(&mut stream, 404, "Not Found").await;
        return;
    };
    if !canonical.starts_with(&root_dir) || !canonical.is_file() {
        let _ = write_http_error(&mut stream, 403, "Forbidden").await;
        return;
    }

    let Ok(body) = std::fs::read(&canonical) else {
        let _ = write_http_error(&mut stream, 500, "Read Error").await;
        return;
    };
    let content_type = guess_mime(&canonical);
    let header = format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    if method == "GET" {
        let _ = stream.write_all(&body).await;
    }
    let _ = stream.flush().await;
}

async fn write_http_error(
    stream: &mut tokio::net::TcpStream,
    code: u16,
    msg: &str,
) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {code} {msg}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{msg}",
        msg.len()
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.flush().await
}

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("md" | "markdown" | "txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tabmux_protocol::StateSnapshot;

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
    fn resolves_absolute_relative_and_git_root_paths() {
        let tmp = std::env::temp_dir().join(format!("tabmux-preview-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let repo = tmp.join("repo");
        let sub = repo.join("web/src");
        let docs = repo.join("docs");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&docs).unwrap();

        let md = docs.join("plan.md");
        let html = sub.join("prototype.html");
        std::fs::write(&md, "# Plan").unwrap();
        std::fs::write(&html, "<h1>Hi</h1>").unwrap();

        let sub_str = sub.to_string_lossy().into_owned();

        // Direct relative to cwd
        let r1 = resolve_preview_path("prototype.html", &sub_str).unwrap();
        assert_eq!(r1.kind, TabKind::Html);
        assert_eq!(r1.file_name, "prototype.html");

        // Repo-relative path resolved from nested subdirectory via ancestor/.git walk
        let r2 = resolve_preview_path("docs/plan.md:10", &sub_str).unwrap();
        assert_eq!(r2.kind, TabKind::Markdown);
        assert_eq!(r2.file_name, "plan.md");

        // Absolute path
        let r3 = resolve_preview_path(&md.to_string_lossy(), "/").unwrap();
        assert_eq!(r3.canonical_path, std::fs::canonicalize(&md).unwrap().to_string_lossy());

        // Rejects non-preview extensions and missing files
        assert!(resolve_preview_path("docs/missing.md", &sub_str).is_none());
        assert!(resolve_preview_path("https://example.com/index.html", &sub_str).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn recognizes_web_addresses() {
        for url in ["http://localhost:3000", "HTTPS://x.y", "https://x.y/a.html"] {
            assert!(is_web_url(url), "{url}");
        }
        for path in ["./a.html", "file:///a.html", "x.md", "http.md", "/tmp/http://a.md"] {
            assert!(!is_web_url(path), "{path}");
        }
    }

    /// Answers one request per connection, like `tabmux open` sends them.
    fn fake_daemon(
        replies: Vec<ResponsePayload>,
    ) -> (tempfile::TempDir, PathBuf, std::thread::JoinHandle<Vec<ClientRequest>>) {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("t.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let served = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for payload in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut len = [0u8; 4];
                stream.read_exact(&mut len).unwrap();
                let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
                stream.read_exact(&mut body).unwrap();
                let request: RequestEnvelope = serde_json::from_slice(&body).unwrap();
                seen.push(request.request);
                let reply = ServerMessage::Response { id: request.id, payload };
                let body = serde_json::to_vec(&reply).unwrap();
                stream.write_all(&(body.len() as u32).to_be_bytes()).unwrap();
                stream.write_all(&body).unwrap();
            }
            listener.set_nonblocking(true).unwrap();
            assert!(listener.accept().is_err(), "nothing more may be sent");
            seen
        });
        (dir, sock, served)
    }

    fn state(supports_browser_tabs: bool) -> ResponsePayload {
        let state = StateSnapshot {
            supports_workspace_folders: true,
            supports_session_binding: true,
            supports_browser_tabs,
            active_workspace_id: None,
            workspaces: Vec::new(),
            phone: None,
            laptops: None,
        };
        ResponsePayload::State { state }
    }

    #[test]
    fn open_url_refuses_old_daemon() {
        let (_dir, sock, served) = fake_daemon(vec![state(false)]);
        let err = open_url(&sock, "http://localhost:3000", None).unwrap_err();
        assert!(err.contains("Fully quit and reopen tabmux"), "{err}");
        assert!(matches!(served.join().unwrap()[..], [ClientRequest::GetState]));
    }

    #[test]
    fn open_url_opens_beside_the_calling_terminal() {
        let (_dir, sock, served) = fake_daemon(vec![state(true), ResponsePayload::Ok]);
        open_url(&sock, "http://localhost:3000", Some("t1".into())).unwrap();
        let seen = served.join().unwrap();
        let ClientRequest::OpenBrowserTab { workspace_id, source_tab_id, url, profile_id, reuse } =
            &seen[1]
        else {
            panic!("{seen:?}");
        };
        assert_eq!(url, "http://localhost:3000");
        assert_eq!(source_tab_id.as_deref(), Some("t1"));
        assert!(*reuse && workspace_id.is_none() && profile_id.is_none());
    }

    #[test]
    fn open_reports_what_the_daemon_refused() {
        let refused = ResponsePayload::Error { message: "tab not found: t9".into() };
        let (_dir, sock, served) = fake_daemon(vec![state(true), refused]);
        let err = open_url(&sock, "http://localhost:3000", Some("t9".into())).unwrap_err();
        assert_eq!(err, "tab not found: t9");
        served.join().unwrap();
    }

    #[tokio::test]
    async fn preview_http_server_serves_registered_html_and_blocks_traversal() {
        let tmp = std::env::temp_dir().join(format!("tabmux-http-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = tmp.join("site");
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("index.html");
        let secret = tmp.join("secret.txt");
        std::fs::write(&html, "<h1>Hello Preview</h1>").unwrap();
        std::fs::write(&secret, "top-secret").unwrap();

        let server = PreviewHttpServer::new();
        let url = server
            .register_html_file(&std::fs::canonicalize(&html).unwrap())
            .await
            .unwrap();
        assert!(url.starts_with("http://127.0.0.1:"));

        // Parse host:port and path
        let without_scheme = url.strip_prefix("http://").unwrap();
        let (addr, path) = without_scheme.split_once('/').unwrap();
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(format!("GET /{path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.contains("<h1>Hello Preview</h1>"));

        // Verify path traversal outside registered dir is blocked
        let token = path.split('/').next().unwrap();
        let mut s2 = tokio::net::TcpStream::connect(addr).await.unwrap();
        s2.write_all(
            format!("GET /{token}/../secret.txt HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
        let mut resp2 = String::new();
        s2.read_to_string(&mut resp2).await.unwrap();
        assert!(
            resp2.starts_with("HTTP/1.1 403") || resp2.starts_with("HTTP/1.1 404"),
            "expected 403/404 for traversal, got: {resp2}"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
