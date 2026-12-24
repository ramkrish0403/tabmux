//! What several of the tests need.
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener};
use std::sync::atomic::{AtomicU32, Ordering};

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
