//! Programs in real terminals reporting what they do. See `src/status.rs`.
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tabmux_protocol::{
    read_frame, write_frame, Attention, AttentionReason, ClientRequest, RequestEnvelope,
    ResponsePayload, ServerEvent, ServerMessage, StateSnapshot,
};
use tabmuxd::manager::SessionManager;
use tokio::net::UnixStream;
use tokio::sync::broadcast;

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        Self { _tmp: tmp, root }
    }

    fn start(&self) -> SessionManager {
        let (data, cfg) = (self.root.join("data"), self.root.join("cfg"));
        SessionManager::new(data, cfg, broadcast::channel(256).0)
    }
}

fn attention(state: &StateSnapshot, tab_id: &str) -> Option<Attention> {
    let mut tabs = state.workspaces.iter().flat_map(|w| &w.tabs);
    tabs.find(|t| t.id == tab_id).unwrap().attention.clone()
}

fn wait(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Runs a program that sends a report and then keeps running.
fn run(mgr: &mut SessionManager, tab_id: &str, pairs: &str) {
    let line = format!("sh -c 'printf \"\\033]7501;{pairs}\\007\"; exec sleep 60'\n");
    mgr.write_input(tab_id, line.as_bytes()).unwrap();
}

#[test]
fn a_program_that_asks_gets_an_answer() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let tab = mgr.snapshot().workspaces[0].tabs[0].id.clone();
    let answer = fx.root.join("answer");
    let script = fx.root.join("ask.sh");
    // Reads up to the final backslash without showing it.
    std::fs::write(
        &script,
        format!(
            "stty raw -echo; printf '\\033]7501;?\\033\\\\'; head -c 80 > {}.new; stty sane; mv {0}.new {0}\n",
            answer.display()
        ),
    )
    .unwrap();
    mgr.write_input(&tab, format!("sh {}\n", script.display()).as_bytes())
        .unwrap();
    wait("the answer", || answer.exists());
    assert_eq!(std::fs::read(&answer).unwrap(), tabmuxd::status::REPLY);
    mgr.shutdown_all();
}

#[test]
fn results_wait_until_seen_and_requests_until_answered() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.create_workspace(None, None).unwrap();
    let asking = ws.tabs[0].id.clone();
    let done = mgr.create_tab(&ws.id, None, None).unwrap().id;
    let viewed = mgr.create_tab(&ws.id, None, None).unwrap().id;
    run(
        &mut mgr,
        &asking,
        "state=blocked:kind=question:msg=S2VlcCBpdD8",
    );
    run(&mut mgr, &done, "state=done");
    run(&mut mgr, &viewed, "state=done");

    wait("both marks", || {
        let state = mgr.snapshot();
        attention(&state, &asking).is_some() && attention(&state, &done).is_some()
    });
    let state = mgr.snapshot();
    let question = attention(&state, &asking).unwrap();
    assert_eq!(question.reason, AttentionReason::Question);
    assert_eq!(question.message.as_deref(), Some("Keep it?"));
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    assert!((now.as_millis() as u64).abs_diff(question.since_ms) < 60_000);
    assert_eq!(
        attention(&state, &done).unwrap().reason,
        AttentionReason::Finished
    );
    // The tab on screen has nothing to announce.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(attention(&mgr.snapshot(), &viewed), None);

    mgr.select_tab(&ws.id, &done).unwrap();
    mgr.select_tab(&ws.id, &asking).unwrap();
    mgr.select_tab(&ws.id, &viewed).unwrap();
    let state = mgr.snapshot();
    assert_eq!(attention(&state, &done), None);
    assert_eq!(attention(&state, &asking), Some(question));

    // A tab that is only selected in another workspace is not on screen.
    let other = mgr.create_workspace(None, None).unwrap();
    mgr.write_input(&viewed, b"\x03").unwrap();
    run(&mut mgr, &viewed, "state=error");
    wait("mark in the other workspace", || {
        attention(&mgr.snapshot(), &viewed).is_some()
    });
    mgr.select_workspace(&ws.id).unwrap();
    mgr.select_workspace(&other.id).unwrap();
    assert_eq!(attention(&mgr.snapshot(), &viewed), None);

    mgr.restart_tab(&asking).unwrap();
    assert_eq!(attention(&mgr.snapshot(), &asking), None);
    mgr.shutdown_all();
}

#[test]
fn a_stopped_program_no_longer_waits() {
    let fx = Fixture::new();
    let mut mgr = fx.start();
    let ws = mgr.create_workspace(None, None).unwrap();
    let tab = ws.tabs[0].id.clone();
    mgr.create_tab(&ws.id, None, None).unwrap();
    run(&mut mgr, &tab, "state=blocked");
    wait("the request", || attention(&mgr.snapshot(), &tab).is_some());
    // Still running, so it still waits.
    mgr.drop_ended_reports();
    assert!(attention(&mgr.snapshot(), &tab).is_some());
    mgr.write_input(&tab, b"\x03").unwrap();
    wait("the request to end", || {
        mgr.drop_ended_reports();
        attention(&mgr.snapshot(), &tab).is_none()
    });

    run(&mut mgr, &tab, "state=blocked");
    wait("the request", || attention(&mgr.snapshot(), &tab).is_some());
    mgr.write_input(&tab, b"\x03").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    mgr.write_input(&tab, b"exit\n").unwrap();
    wait("the shell to exit", || {
        let state = mgr.snapshot();
        let mut tabs = state.workspaces.iter().flat_map(|w| &w.tabs);
        tabs.find(|t| t.id == tab).unwrap().exited_code.is_some()
    });
    wait("the request to end", || {
        attention(&mgr.snapshot(), &tab).is_none()
    });
    mgr.shutdown_all();
}

#[tokio::test]
async fn windows_hear_about_it_without_asking() {
    let fx = Fixture::new();
    let socket = fx.root.join("t.sock");
    let daemon = tokio::spawn(tabmuxd::server::run_daemon(
        socket.clone(),
        fx.root.join("data"),
        fx.root.join("cfg"),
    ));
    let mut stream = loop {
        match UnixStream::connect(&socket).await {
            Ok(stream) => break stream,
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    let mut id = 0;
    let mut events = Vec::new();
    macro_rules! ask {
        ($request:expr) => {{
            id += 1;
            let request = $request;
            write_frame(&mut stream, &RequestEnvelope { id, request })
                .await
                .unwrap();
            loop {
                match read_frame(&mut stream).await.unwrap().unwrap() {
                    ServerMessage::Response { payload, .. } => break payload,
                    ServerMessage::Event { event } => events.push(event),
                }
            }
        }};
    }
    let ResponsePayload::State { state } = ask!(ClientRequest::GetState) else {
        panic!()
    };
    let workspace_id = state.workspaces[0].id.clone();
    let tab_id = state.workspaces[0].tabs[0].id.clone();
    ask!(ClientRequest::CreateTab {
        workspace_id,
        name: None,
        cwd: None,
        agent: None,
    });
    let mut wait_for = async |input: &str, ready: &dyn Fn(&StateSnapshot) -> bool| {
        ask!(ClientRequest::WriteInput {
            tab_id: tab_id.clone(),
            data: input.as_bytes().to_vec(),
        });
        let heard = async {
            loop {
                let message = read_frame(&mut stream).await.unwrap().unwrap();
                if let ServerMessage::Event {
                    event: ServerEvent::StateChanged { state },
                } = message
                {
                    if ready(&state) {
                        break;
                    }
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), heard)
            .await
            .expect("no state message");
    };
    let line = "sh -c 'printf \"\\033]7501;state=blocked\\007\"; exec sleep 60'\n";
    wait_for(line, &|state| attention(state, &tab_id).is_some()).await;
    // Stopped with Ctrl+C, so it says nothing more itself.
    wait_for("\x03", &|state| attention(state, &tab_id).is_none()).await;
    // Names of files in the terminal start in its folder.
    wait_for("cd /\n", &|state| state.workspaces[0].tabs[0].cwd == "/").await;
    ask!(ClientRequest::Shutdown);
    let _ = daemon.await;
}

#[test]
fn announces_what_somebody_else_saw_first() {
    let fx = Fixture::new();
    let (events, mut heard) = broadcast::channel(256);
    let (data, cfg) = (fx.root.join("data"), fx.root.join("cfg"));
    let mut mgr = SessionManager::new(data, cfg, events);
    let tab = mgr.snapshot().workspaces[0].tabs[0].id.clone();
    for (input, folder, code) in [("cd /\n", "/", None), ("exit 3\n", "/", Some(3))] {
        mgr.write_input(&tab, input.as_bytes()).unwrap();
        // Only the one who asks hears this.
        wait("the change", || {
            let state = mgr.snapshot();
            let tab = &state.workspaces[0].tabs[0];
            tab.cwd == folder && tab.exited_code == code
        });
        while heard.try_recv().is_ok() {}
        mgr.notice_agents();
        let mut announced = Vec::new();
        while let Ok(event) = heard.try_recv() {
            if let ServerEvent::StateChanged { state } = event {
                let tab = &state.workspaces[0].tabs[0];
                announced.push((tab.cwd.clone(), tab.exited_code));
            }
        }
        assert_eq!(announced, [(folder.to_string(), code)]);
        mgr.notice_agents();
        assert!(!matches!(
            heard.try_recv(),
            Ok(ServerEvent::StateChanged { .. })
        ));
    }
    mgr.shutdown_all();
}
