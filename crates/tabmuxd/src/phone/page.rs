//! The page itself. `npm run build` makes it, and `build.rs` puts it in here.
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
        Some("webmanifest") => "application/manifest+json",
        _ => "application/octet-stream",
    };
    // `serve` has checked the host. Older Safari versions do not count
    // WebSockets as 'self'. The page shows the user's other laptops too.
    let mut sockets = format!("ws://{}", request.header("host").unwrap_or_default());
    for other in &me.others {
        let port = request.port().map(|p| format!(":{p}")).unwrap_or_default();
        sockets.push_str(&format!(" ws://{}{port}", other.address()));
    }
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data:; manifest-src 'self'; connect-src 'self' {sockets}; \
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
