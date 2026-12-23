//! Just enough of HTTP to hand out the page and to start a WebSocket.
use std::io;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const MAX_HEAD_LEN: usize = 16 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// What follows the question mark.
    pub query: String,
    headers: Vec<(String, String)>,
}

impl Request {
    /// None if the header is missing, or there more than once.
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(n, _)| n == name);
        let (_, value) = found.next()?;
        found.next().is_none().then_some(value)
    }

    pub fn has(&self, name: &str) -> bool {
        self.headers.iter().any(|(n, _)| n == name)
    }

    /// The name in the address the browser opened, without the port.
    pub fn host(&self) -> Option<&str> {
        Some(split_port(self.header("host")?).0)
    }

    /// The port in it.
    pub fn port(&self) -> Option<&str> {
        split_port(self.header("host")?).1
    }

    /// The name and port of the page that sends this.
    pub fn origin(&self) -> Option<(&str, Option<&str>)> {
        let origin = self.header("origin")?.strip_prefix("http://")?;
        Some(split_port(origin))
    }

    /// Whether the page that asks for a WebSocket came from this server too.
    pub fn is_from_own_page(&self) -> bool {
        let origin = self
            .header("origin")
            .and_then(|o| o.strip_prefix("http://"));
        origin.is_some() && origin == self.header("host")
    }

    fn parse(head: &str) -> Option<Self> {
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let (method, target) = (first.next()?, first.next()?);
        if !first.next()?.starts_with("HTTP/1.") || !target.starts_with('/') {
            return None;
        }
        let headers = lines
            .map(|line| {
                let (name, value) = line.split_once(':')?;
                Some((name.to_ascii_lowercase(), value.trim().to_string()))
            })
            .collect::<Option<Vec<_>>>()?;
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Some(Self {
            method: method.into(),
            path: path.into(),
            query: query.into(),
            headers,
        })
    }
}

fn split_port(host: &str) -> (&str, Option<&str>) {
    match host.rfind(':') {
        Some(at) if !host.ends_with(']') => (&host[..at], Some(&host[at + 1..])),
        _ => (host, None),
    }
}

pub async fn read_request(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<Request> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "not a request for this server");
    let read = async {
        let mut head = Vec::new();
        let mut buf = [0u8; 2048];
        loop {
            let n = stream.read(&mut buf).await?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            head.extend_from_slice(&buf[..n]);
            if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                // Nothing this server answers has a body.
                if head.len() != end + 4 {
                    return Err(bad());
                }
                head.truncate(end);
                return String::from_utf8(head).map_err(|_| bad());
            }
            if head.len() > MAX_HEAD_LEN {
                return Err(bad());
            }
        }
    };
    let head = tokio::time::timeout(HEAD_TIMEOUT, read).await??;
    Request::parse(&head).ok_or_else(bad)
}

pub async fn respond(
    stream: &mut (impl AsyncWrite + Unpin),
    status: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status}\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !status.starts_with("101") {
        head.push_str(&format!(
            "Content-Length: {}\r\nConnection: close\r\n",
            body.len()
        ));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(text: &str) -> io::Result<Request> {
        read_request(&mut text.as_bytes()).await
    }

    #[tokio::test]
    async fn reads_a_request() {
        let request = read(
            "GET /ws?x=1 HTTP/1.1\r\nHost: laptop:7620\r\nORIGIN:  http://laptop:7620\r\n\r\n",
        )
        .await
        .unwrap();
        assert_eq!(
            (
                request.method.as_str(),
                request.path.as_str(),
                request.query.as_str()
            ),
            ("GET", "/ws", "x=1")
        );
        assert_eq!(request.host(), Some("laptop"));
        assert!(request.is_from_own_page());
    }

    #[tokio::test]
    async fn knows_other_websites() {
        for (host, origin) in [
            ("laptop:7620", "http://evil.example"),
            ("laptop:7620", "https://laptop:7620"),
            ("laptop:7620", "http://laptop:80"),
            ("laptop:7620", "null"),
        ] {
            let text = format!("GET /ws HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\n\r\n");
            assert!(!read(&text).await.unwrap().is_from_own_page(), "{origin}");
        }
        let none = "GET /ws HTTP/1.1\r\nHost: laptop\r\n\r\n";
        assert!(!read(none).await.unwrap().is_from_own_page());
        assert_eq!(read(none).await.unwrap().origin(), None);
        let other = "GET /ws HTTP/1.1\r\nHost: a:1\r\nOrigin: http://[fd7a::1]:1\r\n\r\n";
        let other = read(other).await.unwrap();
        assert_eq!(other.origin(), Some(("[fd7a::1]", Some("1"))));
        assert_eq!(other.port(), Some("1"));
        let twice = "GET /ws HTTP/1.1\r\nHost: a\r\nHost: b\r\nOrigin: http://a\r\n\r\n";
        assert_eq!(read(twice).await.unwrap().host(), None);
    }

    #[tokio::test]
    async fn keeps_the_brackets_of_an_ipv6_host() {
        let request = read("GET / HTTP/1.1\r\nHost: [fd7a::1]:7620\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(request.host(), Some("[fd7a::1]"));
        let request = read("GET / HTTP/1.1\r\nHost: [fd7a::1]\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(request.host(), Some("[fd7a::1]"));
    }

    #[tokio::test]
    async fn refuses_what_is_no_plain_request() {
        let long = format!(
            "GET / HTTP/1.1\r\nA: {}\r\n\r\n",
            "x".repeat(MAX_HEAD_LEN + 4096)
        );
        for text in [
            "",
            "GET / HTTP/1.1\r\n",
            "GET /\r\n\r\n",
            "GET http://other/ HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.1\r\nbroken\r\n\r\n",
            "POST / HTTP/1.1\r\n\r\nbody",
            &long,
        ] {
            assert!(
                read(text).await.is_err(),
                "{:?}",
                &text[..text.len().min(40)]
            );
        }
    }
}
