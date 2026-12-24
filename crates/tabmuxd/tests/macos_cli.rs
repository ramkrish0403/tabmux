//! The `tabmux` command in the terminals of the macOS app.
#![cfg(target_os = "macos")]

use std::os::unix::fs::PermissionsExt;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tabmux_protocol::{
    read_frame, write_frame, ClientRequest, RequestEnvelope, ResponsePayload, ServerMessage,
};
use tokio::{net::UnixStream, process::Command};

async fn ask(stream: &mut UnixStream, request: ClientRequest) -> ResponsePayload {
    let envelope = RequestEnvelope { id: 1, request };
    write_frame(stream, &envelope).await.unwrap();
    loop {
        let message: ServerMessage = read_frame(stream).await.unwrap().expect("an answer");
        if let ServerMessage::Response { payload, .. } = message {
            return payload;
        }
    }
}

#[tokio::test]
async fn terminals_of_the_app_know_the_command() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let programs = root.join("tabmux.app/Contents/MacOS");
    std::fs::create_dir_all(&programs).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_tabmuxd"), programs.join("tabmuxd")).unwrap();
    let command = programs.join("tabmux");
    std::fs::write(&command, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Without any settings zsh asks new users what they want.
    std::fs::write(root.join(".zshrc"), "").unwrap();

    let socket = root.join("t.sock");
    let mut daemon = Command::new(programs.join("tabmuxd"))
        .env_clear()
        .env("HOME", &root)
        .env("SHELL", "/bin/zsh")
        // What an app gets that was opened from the Finder.
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("TABMUX_SOCKET", &socket)
        .env("TABMUX_DATA_DIR", root.join("data"))
        .env("TABMUX_CONFIG_DIR", root.join("cfg"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let end = Instant::now() + Duration::from_secs(10);
    let mut stream = loop {
        if let Ok(stream) = UnixStream::connect(&socket).await {
            break stream;
        }
        assert!(Instant::now() < end, "timed out: the daemon");
        tokio::time::sleep(Duration::from_millis(30)).await;
    };
    let ResponsePayload::State { state } = ask(&mut stream, ClientRequest::GetState).await else {
        panic!("no state");
    };
    let found = root.join("found");
    let line = format!(
        "command -v tabmux > {0}.new; mv {0}.new {0}\n",
        found.display()
    );
    let request = ClientRequest::WriteInput {
        tab_id: state.workspaces[0].tabs[0].id.clone(),
        data: line.into_bytes(),
    };
    ask(&mut stream, request).await;
    while !found.exists() {
        assert!(Instant::now() < end, "timed out: the terminal");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let found = std::fs::read_to_string(&found).unwrap();
    ask(&mut stream, ClientRequest::Shutdown).await;
    let _ = daemon.wait().await;
    assert_eq!(found.trim(), command.to_str().unwrap());
}
