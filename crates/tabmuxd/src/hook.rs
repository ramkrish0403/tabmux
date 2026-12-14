//! Short-lived hook client. Never start a daemon or forward the harness payload.
use serde::Deserialize;
use std::io::Read;
use std::time::Duration;
use tabmux_protocol::{
    default_socket_path, read_frame, write_frame, ClientRequest, RequestEnvelope, ServerMessage,
};
use uuid::Uuid;

#[derive(Deserialize, Default)]
#[serde(default)]
struct Event {
    hook_event_name: String,
    session_id: String,
    agent_id: Option<String>,
    #[serde(rename = "hookEventName")]
    agy_event: String,
    #[serde(rename = "conversationId")]
    conversation: String,
    #[serde(rename = "rootConversationId")]
    root: String,
}

fn session(tool: &str, input: impl Read) -> Option<String> {
    let event: Event =
        serde_json::from_reader(std::io::BufReader::new(input.take(4 * 1024 * 1024))).ok()?;
    let id = match tool {
        "claude" | "codex"
            if event.hook_event_name == "SessionStart" && event.agent_id.is_none() =>
        {
            event.session_id
        }
        "agy"
            if matches!(event.agy_event.as_str(), "SessionStart" | "PreInvocation")
                && event.root == event.conversation =>
        {
            event.conversation
        }
        "pi" if event.hook_event_name == "session_start" => event.session_id,
        _ => return None,
    };
    Uuid::parse_str(&id).ok().map(|id| id.to_string())
}

pub fn report(tool: &str) {
    let Ok(tab_id) = std::env::var("TABMUX_TAB_ID") else {
        return;
    };
    let Some(session_id) = session(tool, std::io::stdin().lock()) else {
        return;
    };
    let request = ClientRequest::ReportSession {
        tab_id,
        tool: tool.to_owned(),
        session_id,
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    // Keep the peer alive until the daemon verifies its ancestry and persists the ID.
    runtime.block_on(async {
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            let mut socket = tokio::net::UnixStream::connect(default_socket_path())
                .await
                .ok()?;
            write_frame(&mut socket, &RequestEnvelope { id: 1, request })
                .await
                .ok()?;
            while let Some(msg) = read_frame::<_, ServerMessage>(&mut socket).await.ok()? {
                if matches!(msg, ServerMessage::Response { id: 1, .. }) {
                    break;
                }
            }
            Some(())
        })
        .await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn filters_nested_and_unrelated_events() {
        let id = Uuid::new_v4().to_string();
        let parse = |tool, event| session(tool, &serde_json::to_vec(&event).unwrap()[..]);
        for tool in ["codex", "claude"] {
            let mut event =
                json!({"hook_event_name":"SessionStart","session_id":id,"source":"resume"});
            assert_eq!(parse(tool, event.clone()).as_ref(), Some(&id));
            event["agent_id"] = json!("nested");
            assert_eq!(parse(tool, event), None);
        }
        for name in ["SessionStart", "PreInvocation"] {
            let mut event =
                json!({"hookEventName":name,"conversationId":id,"rootConversationId":id});
            assert_eq!(parse("agy", event.clone()).as_ref(), Some(&id));
            event["rootConversationId"] = json!("other");
            assert_eq!(parse("agy", event), None);
        }
        assert_eq!(
            parse(
                "pi",
                json!({"hook_event_name":"session_start","session_id":id})
            )
            .as_ref(),
            Some(&id)
        );
        assert_eq!(
            parse(
                "claude",
                json!({"hook_event_name":"SessionEnd","session_id":id})
            ),
            None
        );
        assert_eq!(
            parse(
                "codex",
                json!({"hook_event_name":"SessionStart","session_id":"--last"})
            ),
            None
        );
    }
}
