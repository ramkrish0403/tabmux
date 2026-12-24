//! What several of the tests need.
#![allow(dead_code)] // No test program needs all of it.
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

pub const PATIENCE: Duration = Duration::from_secs(12);

/// A port that is free at both local addresses and given to nobody else here. Tests run at
/// the same time, and the system may offer one that is not in use yet to two of them. It
/// never offers ports as low as these on its own.
pub fn free_port() -> u16 {
    static GIVEN: AtomicU32 = AtomicU32::new(0);
    loop {
        // Far apart for test programs that run side by side.
        let n = std::process::id() * 97 + GIVEN.fetch_add(1, Ordering::Relaxed);
        let port = 20_000 + (n % 10_000) as u16;
        let is_free = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
            && TcpListener::bind((Ipv6Addr::LOCALHOST, port)).is_ok();
        if is_free {
            return port;
        }
    }
}

/// A window, as the daemon sees it.
pub fn connect(socket: &Path) -> UnixStream {
    let end = Instant::now() + PATIENCE;
    loop {
        if let Ok(stream) = UnixStream::connect(socket) {
            stream.set_read_timeout(Some(PATIENCE)).unwrap();
            return stream;
        }
        assert!(Instant::now() < end, "tabmuxd did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `request` is a name, or a name with what belongs to it.
pub fn ask(window: &mut UnixStream, request: Value) -> Value {
    let request = match request.as_object().and_then(|r| r.iter().next()) {
        Some((name, rest)) => {
            let mut request = rest.clone();
            request["type"] = json!(name);
            request
        }
        None => json!({"type": request}),
    };
    let request = json!({"id": 1, "request": request}).to_string();
    window
        .write_all(&(request.len() as u32).to_be_bytes())
        .unwrap();
    window.write_all(request.as_bytes()).unwrap();
    loop {
        let mut len = [0; 4];
        window.read_exact(&mut len).unwrap();
        let mut data = vec![0; u32::from_be_bytes(len) as usize];
        window.read_exact(&mut data).unwrap();
        let message: Value = serde_json::from_slice(&data).unwrap();
        if message["kind"] == "response" {
            return message["payload"].clone();
        }
    }
}
