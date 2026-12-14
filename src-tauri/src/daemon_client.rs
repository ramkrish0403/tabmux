use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tabmux_protocol::{
    default_socket_path, read_frame, write_frame, ClientRequest, RequestEnvelope, ResponsePayload,
    ServerEvent, ServerMessage,
};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, Mutex};

pub type EventHandler = Arc<Mutex<Option<tauri::ipc::Channel<ServerEvent>>>>;

pub struct DaemonClient {
    out_tx: mpsc::Sender<RequestEnvelope>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<ResponsePayload>>>>,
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

        let (mut reader, mut writer) = stream.into_split();
        let (out_tx, mut out_rx) = mpsc::channel::<RequestEnvelope>(256);
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<ResponsePayload>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let event_channel: EventHandler = Arc::new(Mutex::new(None));

        // Socket writer task
        tokio::spawn(async move {
            while let Some(req) = out_rx.recv().await {
                if write_frame(&mut writer, &req).await.is_err() {
                    break;
                }
            }
        });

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
            .map_err(|_| "daemon closed before responding".to_string())
    }
}

pub(crate) fn find_daemon_binary() -> Result<PathBuf, String> {
    if let Ok(explicit) = std::env::var("TABMUXD_BIN") {
        let p = PathBuf::from(explicit);
        if p.exists() {
            return Ok(p);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // 1. Sibling binary (packaged .app / .deb / release build)
            let sibling = dir.join("tabmuxd");
            if sibling.exists() {
                return Ok(sibling);
            }
            // 2. Cargo workspace root target/{release,debug}/tabmuxd during development
            for ancestor in dir.ancestors().take(5) {
                for profile in ["release", "debug"] {
                    let candidate = ancestor.join("target").join(profile).join("tabmuxd");
                    if candidate.exists() {
                        return Ok(candidate);
                    }
                }
            }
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
