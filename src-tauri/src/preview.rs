//! Previews of Markdown and HTML files and images, and `tabmux open`.
mod server;

pub use server::{PreviewFileContent, PreviewHttpServer};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;
use tabmux_protocol::files::{resolve_preview_path, ResolvedPreview};
use tabmux_protocol::{
    default_socket_path, ClientRequest, RequestEnvelope, ResponsePayload, ServerMessage,
    StateSnapshot, TabKind, MAX_FRAME_LEN,
};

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
            "could not find a Markdown file, an HTML file or an image at '{raw_path}'. \
             Web addresses start with http:// or https://"
        )
    })?;

    println!("Opened {} in tabmux", open_file(&default_socket_path(), resolved, calling_tab())?);
    Ok(())
}

/// Returns the path of the file.
fn open_file(
    sock: &Path,
    file: ResolvedPreview,
    source_tab_id: Option<String>,
) -> Result<String, String> {
    if file.kind == TabKind::Image && !daemon_state(sock)?.supports_images {
        return Err("Fully quit and reopen tabmux to open images.".into());
    }
    let request = ClientRequest::OpenPreviewTab {
        workspace_id: None,
        source_tab_id,
        file_path: file.canonical_path.clone(),
        kind: file.kind,
        name: Some(file.file_name),
    };
    send_cli_request(sock, request)?;
    Ok(file.canonical_path)
}

/// Older daemons drop the connection when they get something they do not know, so this
/// tells first what they can do.
fn daemon_state(sock: &Path) -> Result<StateSnapshot, String> {
    match send_cli_request(sock, ClientRequest::GetState)? {
        ResponsePayload::State { state } => Ok(state),
        _ => Err("unexpected daemon response".into()),
    }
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
    if !daemon_state(sock)?.supports_browser_tabs {
        return Err("Fully quit and reopen tabmux to use browser tabs.".into());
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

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
        let state = StateSnapshot { supports_browser_tabs, ..StateSnapshot::default() };
        ResponsePayload::State { state }
    }

    #[test]
    fn open_file_asks_first_whether_images_are_known() {
        let file = |name: &str, kind: TabKind| ResolvedPreview {
            raw: name.into(),
            canonical_path: format!("/x/{name}"),
            file_name: name.into(),
            kind,
        };
        // Texts opened before there were images, so nobody has to be asked.
        let (_dir, sock, served) = fake_daemon(vec![ResponsePayload::Ok]);
        open_file(&sock, file("a.md", TabKind::Markdown), None).unwrap();
        assert!(matches!(served.join().unwrap()[..], [ClientRequest::OpenPreviewTab { .. }]));

        let (_dir, sock, served) = fake_daemon(vec![state(true)]);
        let err = open_file(&sock, file("a.png", TabKind::Image), None).unwrap_err();
        assert!(err.contains("Fully quit and reopen tabmux"), "{err}");
        assert!(matches!(served.join().unwrap()[..], [ClientRequest::GetState]));

        let new = StateSnapshot { supports_images: true, ..StateSnapshot::default() };
        let replies = vec![ResponsePayload::State { state: new }, ResponsePayload::Ok];
        let (_dir, sock, served) = fake_daemon(replies);
        let opened = open_file(&sock, file("a.png", TabKind::Image), Some("t1".into()));
        assert_eq!(opened.unwrap(), "/x/a.png");
        let [_, ClientRequest::OpenPreviewTab { source_tab_id, kind, .. }] =
            &served.join().unwrap()[..]
        else {
            panic!("the image was not opened");
        };
        assert_eq!((source_tab_id.as_deref(), *kind), (Some("t1"), TabKind::Image));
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
}
