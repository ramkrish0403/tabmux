use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tabmuxd::{config::shell_quote, persistence::load_session};

const BIN: &str = env!("CARGO_BIN_EXE_tabmuxd");

fn setup(home: &Path, action: &str) -> std::process::Output {
    Command::new(BIN)
        .env_clear()
        .env("HOME", home)
        .env("SHELL", "/bin/bash")
        .args(["hooks", action])
        .output()
        .unwrap()
}

#[test]
fn setup_preserves_existing_settings_and_can_be_repeated_and_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let old = json!({"theme":"dark","hooks":{"SessionStart":[{"hooks":[{"command":"existing"}]}]}});
    let claude = home.join(".claude/settings.json");
    let codex = home.join(".codex/hooks.json");
    let agy = home.join(".gemini/config/hooks.json");
    let pi = home.join(".pi/agent/extensions/tabmux-session.ts");
    let shell = home.join(".bashrc");
    fs::write(&shell, "# previous\n").unwrap();
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    fs::write(&claude, old.to_string()).unwrap();
    fs::create_dir_all(agy.parent().unwrap()).unwrap();
    fs::write(&agy, "broken json").unwrap();
    assert!(!setup(home, "install").status.success());
    assert_eq!(fs::read_to_string(&claude).unwrap(), old.to_string());
    assert!(!codex.exists());
    fs::write(&agy, r#"{"existing":{}}"#).unwrap();
    assert!(setup(home, "install").status.success());
    let again = setup(home, "install");
    assert!(again.status.success());
    let config = |path: &Path| serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap();
    assert_eq!(
        config(&claude)["hooks"]["SessionStart"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        config(&codex)["hooks"]["SessionStart"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(config(&agy)["tabmux-session"]["PreInvocation"].is_array());
    assert!(pi.is_file());
    let bash = fs::read_to_string(&shell).unwrap();
    assert_eq!(bash.matches("function codex").count(), 1);
    assert!(setup(home, "remove").status.success());
    assert_eq!(config(&claude), old);
    assert_eq!(config(&agy), json!({"existing":{}}));
    assert_eq!(fs::read_to_string(shell).unwrap(), "# previous\n");
    assert!(!pi.exists());
    assert!(setup(home, "remove").status.success());
}

// Run the actual client and daemon against a shell fixture that behaves like
// an interactive agent. Only a hook event (never a 30s autosave) can save here.
#[test]
fn hook_tracks_switches_from_its_own_tab_only() {
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let socket = home.join("sock");
    let mut child = Command::new(BIN)
        .env_clear()
        .env("SHELL", "/bin/bash")
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("TABMUX_SOCKET", &socket)
        .env("TABMUX_DATA_DIR", &home)
        .env("TABMUX_CONFIG_DIR", &home)
        .spawn()
        .unwrap();
    struct Guard<'a>(&'a mut std::process::Child);
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _guard = Guard(&mut child);
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut conn = loop {
        if let Ok(c) = UnixStream::connect(&socket) {
            break c;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    };
    conn.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    let mut rpc = |request: Value| {
        let req = serde_json::to_vec(&json!({"id":1,"request":request})).unwrap();
        conn.write_all(&(req.len() as u32).to_be_bytes()).unwrap();
        conn.write_all(&req).unwrap();
        loop {
            let mut len = [0; 4];
            conn.read_exact(&mut len).unwrap();
            let mut data = vec![0; u32::from_be_bytes(len) as usize];
            conn.read_exact(&mut data).unwrap();
            let msg: Value = serde_json::from_slice(&data).unwrap();
            if msg["kind"] == "response" {
                break msg["payload"].clone();
            }
        }
    };
    let state = rpc(json!({"type":"get_state"}));
    let ws = &state["state"]["workspaces"][0];
    let first = &ws["tabs"][0]["id"];
    let second = rpc(json!({"type":"create_tab","workspace_id":ws["id"]}))["tab"]["id"].clone();
    let mut send = |tab: &Value, line: String| {
        let response = rpc(json!({"type":"write_input","tab_id":tab,"data":line.as_bytes()}));
        assert_eq!(response["type"], "ok");
    };
    for (tab, tool) in [(first, "codex"), (&second, "agy")] {
        let script = home.join(tool);
        fs::write(
            &script,
            format!(
                r#"while read -r event; do printf '%s' "$event" | {} hook {tool}; done
"#,
                shell_quote(BIN)
            ),
        )
        .unwrap();
        send(
            tab,
            format!("/bin/sh {}\n", shell_quote(script.to_str().unwrap())),
        );
    }
    let ids = || {
        load_session(&home).unwrap().workspaces[0]
            .tabs
            .iter()
            .map(|tab| tab.agent.as_ref().and_then(|a| a.session_id.clone()))
            .collect::<Vec<_>>()
    };
    let mut expected = vec![None, None];
    for (i, tab) in [(0, first), (1, &second), (0, first), (1, &second)] {
        let id = uuid::Uuid::new_v4().to_string();
        let event = if i == 0 {
            json!({"hook_event_name":"SessionStart","session_id":id})
        } else {
            let kind = if expected[i].is_some() {
                "PreInvocation"
            } else {
                "SessionStart"
            };
            json!({"hookEventName":kind,"conversationId":id,"rootConversationId":id})
        };
        send(tab, format!("{event}\n"));
        expected[i] = Some(id);
        while ids() != expected {
            assert!(
                Instant::now() < deadline,
                "expected {expected:?}, got {:?}",
                ids()
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    let mut unrelated = Command::new(BIN)
        .args(["hook", "codex"])
        .stdin(Stdio::piped())
        .env("TABMUX_TAB_ID", first.as_str().unwrap())
        .env("TABMUX_SOCKET", &socket)
        .spawn()
        .unwrap();
    write!(
        unrelated.stdin.take().unwrap(),
        "{}",
        json!({"hook_event_name":"SessionStart","session_id":uuid::Uuid::new_v4().to_string()})
    )
    .unwrap();
    assert!(unrelated.wait().unwrap().success());
    assert_eq!(ids(), expected);
    rpc(json!({"type":"shutdown"}));
}
