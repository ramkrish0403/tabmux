//! Reads previewed files, and serves images and HTML pages with everything they load to
//! the window.
//! It only listens on this computer, and only opens folders of files that are previewed.
//! Pages of another laptop come through here too, because the window cannot load them
//! itself.
use serde::Serialize;
use std::sync::{Arc, MutexGuard};
use std::time::Duration;
use tabmux_protocol::files::{classify_preview_extension, max_preview_bytes, Shares};
use tabmux_protocol::{FileDto, TabKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::time::timeout;

const MAX_REQUEST: usize = 16 * 1024;
/// Images of a page, and what the server says about them.
const MAX_ANSWER: usize = 65 * 1024 * 1024;
const DIAL: Duration = Duration::from_secs(5);
/// For each piece, so that large files on slow connections arrive too.
const SILENCE: Duration = Duration::from_secs(10);
const MAX_FAR_PAGES: usize = 100;

#[derive(Debug, Clone, Serialize)]
pub struct PreviewFileContent {
    pub canonical_path: String,
    pub file_name: String,
    pub kind: TabKind,
    /// Empty for images.
    pub content: String,
    /// Changes when the file does, or something its page loaded.
    pub version: u64,
    pub size_bytes: u64,
    /// Where the page or image can be loaded, and what is in the same folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Default)]
pub struct PreviewHttpServer {
    /// Once it runs.
    port: Mutex<Option<u16>>,
    pages: Arc<Pages>,
}

#[derive(Default)]
struct Pages {
    own: Shares,
    far: std::sync::Mutex<Vec<FarPage>>,
}

struct FarPage {
    token: String,
    /// The address of its folder there.
    folder: String,
}

impl PreviewHttpServer {
    /// A file of this computer.
    pub async fn read_own(&self, file_path: &str) -> Result<PreviewFileContent, String> {
        let path = std::fs::canonicalize(file_path)
            .map_err(|e| format!("file not found ({file_path}): {e}"))?;
        let kind = classify_preview_extension(&path)
            .ok_or_else(|| format!("unsupported preview file type: {}", path.display()))?;
        let unreadable = |e| format!("failed to read {}: {e}", path.display());
        let meta = std::fs::metadata(&path).map_err(unreadable)?;
        if !meta.is_file() {
            return Err(format!("not a regular file: {}", path.display()));
        }
        let largest = max_preview_bytes(kind);
        if meta.len() > largest {
            return Err(format!(
                "file too large to preview ({} bytes, max {} MiB)",
                meta.len(),
                largest / (1024 * 1024)
            ));
        }
        // Asked before reading, so that a change meanwhile is noticed.
        let shared = self.pages.own.share(&path);
        let shared = shared.ok_or_else(|| format!("file not found: {}", path.display()))?;
        let content = match kind {
            TabKind::Image => Vec::new(),
            _ => std::fs::read(&path).map_err(unreadable)?,
        };
        let content = String::from_utf8_lossy(&content).into_owned();
        let url = match loads_more(kind, &content) {
            true => Some(self.address(&shared.target).await?),
            false => None,
        };
        let name = path.file_name().and_then(|s| s.to_str());
        Ok(PreviewFileContent {
            canonical_path: path.to_string_lossy().into_owned(),
            file_name: name.unwrap_or("preview").into(),
            kind,
            content,
            version: shared.version,
            size_bytes: meta.len(),
            url,
        })
    }

    /// The version `read_own` would return, or nothing if the file is gone.
    pub fn own_version(&self, file_path: &str) -> Option<u64> {
        let path = std::fs::canonicalize(file_path).ok()?;
        Some(self.pages.own.share(&path)?.version)
    }

    /// A file of another laptop.
    pub async fn read_far(&self, file: FileDto) -> Result<PreviewFileContent, String> {
        let mut content = String::new();
        if file.kind != TabKind::Image {
            let answer = fetch(&format!("{}?raw", file.url)).await?;
            if answer.status != "200 OK" {
                return Err(format!("the other laptop says: {}", answer.status));
            }
            content = String::from_utf8_lossy(&answer.body).into_owned();
        }
        let url = match loads_more(file.kind, &content) {
            true => {
                let (folder, name) = file.url.rsplit_once('/').ok_or("not an address")?;
                Some(self.address(&self.pages.lead_to(folder, name)).await?)
            }
            false => None,
        };
        Ok(PreviewFileContent {
            canonical_path: file.path,
            file_name: file.name,
            kind: file.kind,
            content,
            version: file.version,
            size_bytes: file.size_bytes,
            url,
        })
    }

    /// Starts the server if it does not run yet.
    async fn address(&self, target: &str) -> Result<String, String> {
        let mut port = self.port.lock().await;
        let port = match *port {
            Some(port) => port,
            None => {
                let failed = |e| format!("failed to start the local preview server: {e}");
                let listener = TcpListener::bind("127.0.0.1:0").await.map_err(failed)?;
                let new = listener.local_addr().map_err(failed)?.port();
                tokio::spawn(serve(listener, Arc::clone(&self.pages)));
                *port.insert(new)
            }
        };
        Ok(format!("http://127.0.0.1:{port}/{target}"))
    }
}

/// Whether the window needs an address for a file. Few texts have images.
fn loads_more(kind: TabKind, content: &str) -> bool {
    kind != TabKind::Markdown || content.contains("![")
}

impl Pages {
    fn far(&self) -> MutexGuard<'_, Vec<FarPage>> {
        self.far.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Opens the folder of a page on another laptop, and returns the way to it.
    fn lead_to(&self, folder: &str, name: &str) -> String {
        let mut far = self.far();
        let page = match far.iter().position(|page| page.folder == folder) {
            Some(at) => far.remove(at),
            None => FarPage {
                token: uuid::Uuid::new_v4().simple().to_string(),
                folder: folder.into(),
            },
        };
        let target = format!("{}/{name}", page.token);
        if far.len() >= MAX_FAR_PAGES {
            far.remove(0);
        }
        far.push(page);
        target
    }

    async fn answer(self: Arc<Self>, target: &str) -> Answer {
        let (token, path) = target.split_once('/').unwrap_or((target, ""));
        let folder = {
            let far = self.far();
            let page = far.iter().find(|page| page.token == token);
            page.map(|page| page.folder.clone())
        };
        if let Some(folder) = folder {
            let answer = fetch(&format!("{folder}/{path}")).await;
            return answer.unwrap_or_else(|e| Answer::refusal("502 Bad Gateway", &e));
        }
        let target = target.to_string();
        let read = tokio::task::spawn_blocking(move || self.own.read(&target, false));
        match read.await {
            Ok(Ok(content)) => Answer {
                status: "200 OK".into(),
                mime: content.mime.into(),
                body: content.body,
            },
            Ok(Err((status, reason))) => Answer::refusal(&format!("{status} {reason}"), reason),
            Err(e) => Answer::refusal("500 Read Error", &e.to_string()),
        }
    }
}

#[derive(Debug)]
struct Answer {
    /// With the reason, as in "200 OK".
    status: String,
    mime: String,
    body: Vec<u8>,
}

impl Answer {
    fn refusal(status: &str, reason: &str) -> Self {
        Self {
            status: status.into(),
            mime: "text/plain; charset=utf-8".into(),
            body: reason.into(),
        }
    }
}

async fn serve(listener: TcpListener, pages: Arc<Pages>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                tokio::spawn(serve_one(stream, Arc::clone(&pages)));
            }
            // Too many open files, for example.
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

async fn serve_one(mut stream: TcpStream, pages: Arc<Pages>) {
    let mut head = Vec::new();
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let mut buf = [0u8; 2048];
        match timeout(SILENCE, stream.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 && head.len() < MAX_REQUEST => head.extend_from_slice(&buf[..n]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut words = head.split(' ');
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let target = target.split('?').next().unwrap_or("");
    let answer = match (method, target.strip_prefix('/')) {
        ("GET" | "HEAD", Some(target)) => pages.answer(target).await,
        _ => Answer::refusal("405 Method Not Allowed", "This can only be read."),
    };
    let head = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
         Content-Security-Policy: sandbox allow-scripts\r\nReferrer-Policy: no-referrer\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        answer.status,
        answer.mime,
        answer.body.len()
    );
    let send = async {
        stream.write_all(head.as_bytes()).await?;
        if method == "GET" {
            stream.write_all(&answer.body).await?;
        }
        stream.flush().await
    };
    let _ = send.await;
}

/// Loads something from `tabmuxd` on another laptop.
async fn fetch(url: &str) -> Result<Answer, String> {
    let silent = |_| "the other laptop does not answer".to_string();
    let address = url.strip_prefix("http://").ok_or("not an address")?;
    let (host, path) = address.split_once('/').ok_or("not an address")?;
    let connect = timeout(DIAL, TcpStream::connect(host)).await;
    let mut stream = connect.map_err(silent)?.map_err(|e| e.to_string())?;
    let request = format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    let sent = stream.write_all(request.as_bytes()).await;
    sent.map_err(|e| e.to_string())?;
    let mut all = Vec::new();
    loop {
        let read = timeout(SILENCE, stream.read_buf(&mut all)).await;
        if read.map_err(silent)?.map_err(|e| e.to_string())? == 0 {
            break;
        }
        if all.len() > MAX_ANSWER {
            return Err("the other laptop sent too much".into());
        }
    }
    parse(all).ok_or_else(|| "the connection to the other laptop broke".into())
}

/// None if something is missing.
fn parse(mut all: Vec<u8>) -> Option<Answer> {
    let end = all.windows(4).position(|w| w == b"\r\n\r\n")?;
    let body = all.split_off(end + 4);
    let head = String::from_utf8(all).ok()?;
    let mut lines = head.lines();
    let status = lines.next()?.strip_prefix("HTTP/1.1 ")?.to_string();
    let headers: Vec<_> = lines.filter_map(|line| line.split_once(':')).collect();
    let header = |name: &str| {
        let mut found = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
        found.next().map(|(_, value)| value.trim())
    };
    let length: usize = header("content-length")?.parse().ok()?;
    let mime = header("content-type")?.to_string();
    (body.len() == length).then_some(Answer { status, mime, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("site")).unwrap();
        std::fs::write(dir.path().join("secret.txt"), "top-secret").unwrap();
        std::fs::write(dir.path().join("site/a.css"), "body{}").unwrap();
        let page = dir.path().join("site/index.html");
        std::fs::write(&page, "<h1>Hello</h1>").unwrap();
        (dir, page.to_str().unwrap().into())
    }

    async fn ask(url: &str, method: &str) -> String {
        let (host, path) = url.strip_prefix("http://").unwrap().split_once('/').unwrap();
        let mut stream = TcpStream::connect(host).await.unwrap();
        let request = format!("{method} /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        // The system may cut a request anywhere.
        let (first, second) = request.split_at(9);
        stream.write_all(first.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        stream.write_all(second.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    #[tokio::test]
    async fn serves_the_folder_of_a_page_and_nothing_else() {
        let (_dir, page) = site();
        let server = PreviewHttpServer::default();
        let read = server.read_own(&page).await.unwrap();
        assert_eq!((read.content.as_str(), read.kind), ("<h1>Hello</h1>", TabKind::Html));
        let url = read.url.unwrap();
        assert!(url.starts_with("http://127.0.0.1:"));

        let answer = ask(&url, "GET").await;
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
        assert!(answer.contains("\r\nContent-Security-Policy: sandbox allow-scripts\r\n"));
        // The page tells where it is scrolled to.
        assert!(answer.contains("<h1>Hello</h1><script>"));
        assert!(!answer.contains("Access-Control"));
        let head = ask(&url, "HEAD").await;
        assert!(head.ends_with("\r\n\r\n"), "{head}");
        let css = ask(&url.replace("index.html", "a.css?x"), "GET").await;
        assert!(css.ends_with("\r\n\r\nbody{}"), "{css}");
        for (path, status) in [("../secret.txt", "403"), ("gone.css", "404")] {
            let answer = ask(&url.replace("index.html", path), "GET").await;
            assert!(answer.starts_with(&format!("HTTP/1.1 {status}")), "{answer}");
        }
        assert!(ask(&url, "POST").await.starts_with("HTTP/1.1 405"));
    }

    #[tokio::test]
    async fn starts_the_server_only_for_what_loads_more() {
        let (dir, page) = site();
        let server = PreviewHttpServer::default();
        let text = dir.path().join("a.md");
        std::fs::write(&text, "# A").unwrap();
        let read = server.read_own(text.to_str().unwrap()).await.unwrap();
        assert_eq!((read.content.as_str(), read.url), ("# A", None));
        assert_eq!(server.own_version(text.to_str().unwrap()), Some(read.version));
        assert_eq!(*server.port.lock().await, None);
        server.read_own(&page).await.unwrap();
        assert!(server.port.lock().await.is_some());
        for (file, problem) in [("gone.md", "not found"), ("secret.txt", "unsupported")] {
            let file = dir.path().join(file);
            let e = server.read_own(file.to_str().unwrap()).await.unwrap_err();
            assert!(e.contains(problem), "{e}");
            assert_eq!(server.own_version(dir.path().join("gone.md").to_str().unwrap()), None);
        }
    }

    #[tokio::test]
    async fn images_have_an_address_and_no_content() {
        let (dir, _) = site();
        let image = dir.path().join("site/chart 1.png");
        std::fs::write(&image, "PNG").unwrap();
        let text = dir.path().join("site/a.md");
        std::fs::write(&text, "![](chart%201.png)").unwrap();
        let there = PreviewHttpServer::default();
        let read = there.read_own(image.to_str().unwrap()).await.unwrap();
        assert_eq!((read.kind, read.content.as_str(), read.size_bytes), (TabKind::Image, "", 3));
        let url = read.url.unwrap();
        let answer = ask(&url, "GET").await;
        assert!(answer.contains("Content-Type: image/png\r\n") && answer.ends_with("\r\n\r\nPNG"));

        // Texts can show images that are beside them.
        let read = there.read_own(text.to_str().unwrap()).await.unwrap();
        let beside = read.url.unwrap().replace("a.md", "chart%201.png");
        assert!(ask(&beside, "GET").await.ends_with("\r\n\r\nPNG"));

        let file = FileDto {
            path: "/there/chart 1.png".into(),
            name: "chart 1.png".into(),
            kind: TabKind::Image,
            size_bytes: 3,
            version: 7,
            url: url.clone(),
        };
        let here = PreviewHttpServer::default();
        let read = here.read_far(file).await.unwrap();
        assert_eq!((read.kind, read.content.as_str(), read.size_bytes), (TabKind::Image, "", 3));
        let shown = read.url.unwrap();
        assert_ne!(shown, url);
        assert!(ask(&shown, "GET").await.ends_with("\r\n\r\nPNG"));
    }

    /// Two servers of this kind, where one stands in for the other laptop.
    #[tokio::test]
    async fn passes_on_pages_of_another_laptop() {
        let (_dir, page) = site();
        let there = PreviewHttpServer::default();
        let url = there.read_own(&page).await.unwrap().url.unwrap();
        let file = |url: &str| FileDto {
            path: "/there/index.html".into(),
            name: "index.html".into(),
            kind: TabKind::Html,
            size_bytes: 14,
            version: 7,
            url: url.into(),
        };
        let here = PreviewHttpServer::default();
        let read = here.read_far(file(&url)).await.unwrap();
        assert_eq!((read.version, read.canonical_path.as_str()), (7, "/there/index.html"));
        let shown = read.url.unwrap();
        assert_ne!(shown.rsplit_once('/'), url.rsplit_once('/'));
        assert!(ask(&shown, "GET").await.contains("<h1>Hello</h1><script>"));
        let css = ask(&shown.replace("index.html", "a.css"), "GET").await;
        assert!(css.contains("Content-Type: text/css") && css.ends_with("body{}"), "{css}");
        let gone = ask(&shown.replace("index.html", "gone"), "GET").await;
        assert!(gone.starts_with("HTTP/1.1 404"), "{gone}");
        // The address stays, so that the window does not load it for nothing.
        let again = here.read_far(file(&url)).await.unwrap().url;
        assert_eq!(again.as_deref(), Some(shown.as_str()));

        let e = here.read_far(file(&url.replace("index.html", "gone.html"))).await;
        assert!(e.unwrap_err().contains("404"));
        assert!(here.read_far(file("http://127.0.0.1:1/x/a.html")).await.is_err());
    }

    #[test]
    fn notices_files_that_did_not_arrive_completely() {
        let answer = |body: &str| {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: a/b\r\ncontent-length: 4\r\n\r\n";
            parse(format!("{head}{body}").into())
        };
        assert_eq!(answer("abcd").unwrap().body, b"abcd");
        assert!(answer("abc").is_none());
        assert!(parse(b"HTTP/1.1 200 OK\r\nContent-Type: a/b\r\n\r\n".to_vec()).is_none());
    }
}
