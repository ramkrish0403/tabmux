//! The page itself. `npm run build` makes it, and `build.rs` puts it in here.
use super::files;
use super::http::{respond, Request};
use super::tailscale::Me;
use std::io;
use tokio::net::TcpStream;

include!(concat!(env!("OUT_DIR"), "/page.rs"));

pub async fn send(
    stream: &mut TcpStream,
    path: &str,
    request: &Request,
    me: &Me,
) -> io::Result<()> {
    let path = if path == "/" { "/index.html" } else { path };
    let Some((_, content)) = FILES.iter().find(|(name, _)| *name == path) else {
        return super::refuse(stream, "404 Not Found", "There is nothing here.").await;
    };
    let kind = match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        Some("webmanifest") => "application/manifest+json",
        _ => "application/octet-stream",
    };
    // `serve` has checked the host. The page shows the user's other laptops too.
    let port = request.port().map(|p| format!(":{p}")).unwrap_or_default();
    let others = me.others.iter().map(|o| format!("{}{port}", o.address()));
    let own = request.header("host").unwrap_or_default().to_string();
    let hosts: Vec<String> = std::iter::once(own).chain(others).collect();
    let all = |scheme: &str, path: &str| {
        let all = hosts.iter().map(|host| format!("{scheme}{host}{path}"));
        all.collect::<Vec<_>>().join(" ")
    };
    // Older Safari versions do not count WebSockets as 'self'.
    let (sockets, files) = (all("ws://", ""), all("http://", files::PATH));
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
         font-src 'self'; img-src 'self' data: {files}; manifest-src 'self'; connect-src 'self' {sockets} {files}; \
         frame-src {files}; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    // Everything but the page itself has a name of its own for each version.
    let cache = match path.starts_with("/assets/") {
        true => "private, max-age=31536000, immutable",
        false => "no-cache",
    };
    let headers = [
        ("Content-Type", kind),
        ("Content-Security-Policy", policy.as_str()),
        ("Cache-Control", cache),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        ("Cross-Origin-Resource-Policy", "same-origin"),
    ];
    respond(stream, "200 OK", &headers, content).await
}
