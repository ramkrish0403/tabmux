use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::{
    default_socket_path, read_frame, write_frame, ClientRequest, ProtocolError, RequestEnvelope,
    ResponsePayload, ServerEvent, ServerMessage,
};
use tokio::io::AsyncWrite;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, Mutex};

pub type EventHandler = Arc<Mutex<Option<tauri::ipc::Channel<ServerEvent>>>>;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<ResponsePayload>>>>;

pub struct DaemonClient {
    out_tx: mpsc::Sender<RequestEnvelope>,
    pending: Pending,
    next_id: AtomicU64,
    event_channel: EventHandler,
}

impl DaemonClient {
    pub async fn connect_or_spawn(app: tauri::AppHandle) -> Result<Self, String> {
        let socket_path = default_socket_path();

        let stream = match UnixStream::connect(&socket_path).await {
            Ok(s) => s,
            Err(_) => {
                spawn_daemon_process()?;
                let mut connected = None;
                for _ in 0..60 {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    if let Ok(s) = UnixStream::connect(&socket_path).await {
                        connected = Some(s);
                        break;
                    }
                }
                connected.ok_or_else(|| {
                    format!(
                        "timed out connecting to tabmuxd at {}",
                        socket_path.display()
                    )
                })?
            }
        };

        let (mut reader, writer) = stream.into_split();
        let (out_tx, out_rx) = mpsc::channel::<RequestEnvelope>(256);
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let event_channel: EventHandler = Arc::new(Mutex::new(None));

        tokio::spawn(write_requests(writer, out_rx, Arc::clone(&pending)));

        // Socket reader task
        let pending_reader = Arc::clone(&pending);
        let event_reader = Arc::clone(&event_channel);
        tokio::spawn(async move {
            while let Ok(Some(msg)) = read_frame::<_, ServerMessage>(&mut reader).await {
                match msg {
                    ServerMessage::Response { id, payload } => {
                        if let Some(tx) = pending_reader.lock().await.remove(&id) {
                            let _ = tx.send(payload);
                        }
                    }
                    ServerMessage::Event { event } => {
                        let guard = event_reader.lock().await;
                        if let Some(ch) = guard.as_ref() {
                            let _ = ch.send(event);
                        }
                    }
                }
            }
            // Daemon closed the socket (e.g. external `tabmux update --restart`); exit cleanly
            // so the old GUI window does not linger disconnected.
            app.exit(0);
        });

        Ok(Self {
            out_tx,
            pending,
            next_id: AtomicU64::new(1),
            event_channel,
        })
    }

    pub async fn set_event_channel(&self, channel: tauri::ipc::Channel<ServerEvent>) {
        *self.event_channel.lock().await = Some(channel);
    }

    pub async fn request(&self, req: ClientRequest) -> Result<ResponsePayload, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        self.out_tx
            .send(RequestEnvelope { id, request: req })
            .await
            .map_err(|_| "daemon connection closed".to_string())?;
        rx.await
            .map_err(|_| "the daemon did not answer".to_string())
    }
}

async fn write_requests(
    mut writer: impl AsyncWrite + Unpin,
    mut requests: mpsc::Receiver<RequestEnvelope>,
    pending: Pending,
) {
    while let Some(req) = requests.recv().await {
        match write_frame(&mut writer, &req).await {
            Ok(()) => {}
            // Nothing was sent, so only this request fails.
            Err(ProtocolError::FrameTooLarge(_)) => drop(pending.lock().await.remove(&req.id)),
            Err(_) => break,
        }
    }
}

fn find_daemon_binary_from_exe(exe: &Path) -> Option<PathBuf> {
    let resolved = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let dir = resolved.parent()?;

    // 1. Sibling binary (packaged .app / .deb / release build)
    let sibling = dir.join("tabmuxd");
    if sibling.exists() {
        return Some(sibling);
    }
    // 2. Cargo workspace root target/{release,debug}/tabmuxd during development
    for ancestor in dir.ancestors().take(5) {
        for profile in ["release", "debug"] {
            let candidate = ancestor.join("target").join(profile).join("tabmuxd");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

pub(crate) fn find_daemon_binary() -> Result<PathBuf, String> {
    if let Ok(explicit) = std::env::var("TABMUXD_BIN") {
        let p = PathBuf::from(explicit);
        if p.exists() {
            return Ok(p);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(found) = find_daemon_binary_from_exe(&exe) {
            return Ok(found);
        }
    }

    // 3. Fallback to PATH lookup
    Ok(PathBuf::from("tabmuxd"))
}

fn spawn_daemon_process() -> Result<(), String> {
    let bin = find_daemon_binary()?;
    let mut cmd = std::process::Command::new(&bin);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Put tabmuxd in its own session so closing/restarting the GUI never kills it.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }

    cmd.spawn()
        .map_err(|e| format!("failed to launch tabmuxd ({}): {e}", bin.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tabmux_protocol::MAX_FRAME_LEN;

    #[tokio::test]
    async fn a_request_that_is_too_large_does_not_stop_later_ones() {
        let (mut daemon, gui) = tokio::io::duplex(1024);
        let (requests, queue) = mpsc::channel(2);
        let pending = Pending::default();
        let (answer, answered) = oneshot::channel();
        pending.lock().await.insert(1, answer);
        tokio::spawn(write_requests(gui, queue, Arc::clone(&pending)));

        let request = ClientRequest::OpenBrowserTab {
            workspace_id: None,
            source_tab_id: None,
            url: "x".repeat(MAX_FRAME_LEN),
            profile_id: None,
            reuse: false,
        };
        requests
            .send(RequestEnvelope { id: 1, request })
            .await
            .unwrap();
        let request = ClientRequest::Ping;
        requests
            .send(RequestEnvelope { id: 2, request })
            .await
            .unwrap();

        let next: Option<RequestEnvelope> = read_frame(&mut daemon).await.unwrap();
        assert_eq!(next.map(|req| req.id), Some(2));
        assert!(answered.await.is_err(), "nothing waits for the lost one");
    }

    #[cfg(unix)]
    #[test]
    fn find_daemon_binary_follows_symlinked_cli_executable() {
        let dir = tempfile::TempDir::new().unwrap();
        let macos_dir = dir.path().join("tabmux.app/Contents/MacOS");
        std::fs::create_dir_all(&macos_dir).unwrap();
        let cli_bin = macos_dir.join("tabmux");
        let daemon_bin = macos_dir.join("tabmuxd");
        std::fs::write(&cli_bin, b"").unwrap();
        std::fs::write(&daemon_bin, b"").unwrap();

        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let symlink_path = bin_dir.join("tabmux");
        std::os::unix::fs::symlink(&cli_bin, &symlink_path).unwrap();

        let found = find_daemon_binary_from_exe(&symlink_path).unwrap();
        assert_eq!(found, std::fs::canonicalize(&daemon_bin).unwrap());
    }
}
