use serde::{Deserialize, Serialize};
use std::path::Path;
use tabmux_protocol::DetectedAgent;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentResumeRule {
    /// Canonical tool / executable basename (e.g. "claude", "codex", "agy", "pi").
    pub name: String,
    /// Legacy config field. A latest-session command cannot identify a tab's chat.
    #[serde(default)]
    pub continue_args: Vec<String>,
    /// Optional flag(s) to extract an explicit session ID from argv (e.g. ["--resume", "-r"]).
    #[serde(default)]
    pub id_flags: Vec<String>,
    /// Optional subcommand whose next positional arg is a session ID (e.g. "resume" for codex).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_subcommand: Option<String>,
    /// Template args when an explicit session ID was captured; "{id}" is replaced with the ID.
    #[serde(default)]
    pub resume_id_args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_true")]
    pub restore_agent_sessions: bool,
    #[serde(default = "default_scrollback_lines")]
    pub max_persisted_scrollback_lines: usize,
    #[serde(default = "default_autosave_secs")]
    pub autosave_interval_secs: u64,
    #[serde(default = "default_agent_rules")]
    pub agent_resume_rules: Vec<AgentResumeRule>,
}

fn default_true() -> bool {
    true
}

fn default_scrollback_lines() -> usize {
    1500
}

fn default_autosave_secs() -> u64 {
    30
}

pub fn default_agent_rules() -> Vec<AgentResumeRule> {
    vec![
        AgentResumeRule {
            name: "claude".into(),
            continue_args: vec!["--continue".into()],
            id_flags: vec!["--resume".into(), "-r".into()],
            id_subcommand: None,
            resume_id_args: vec!["--resume".into(), "{id}".into()],
        },
        AgentResumeRule {
            name: "codex".into(),
            continue_args: vec!["resume".into(), "--last".into()],
            id_flags: vec![],
            id_subcommand: Some("resume".into()),
            resume_id_args: vec!["resume".into(), "{id}".into()],
        },
        AgentResumeRule {
            name: "agy".into(),
            continue_args: vec!["--continue".into()],
            id_flags: vec![
                "--conversation".into(),
                "--resume".into(),
                "-r".into(),
            ],
            id_subcommand: None,
            resume_id_args: vec!["--resume".into(), "{id}".into()],
        },
        AgentResumeRule {
            name: "pi".into(),
            continue_args: vec!["--continue".into()],
            id_flags: vec!["--session".into(), "--session-id".into()],
            id_subcommand: None,
            resume_id_args: vec!["--session".into(), "{id}".into()],
        },
    ]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            restore_agent_sessions: true,
            max_persisted_scrollback_lines: default_scrollback_lines(),
            autosave_interval_secs: default_autosave_secs(),
            agent_resume_rules: default_agent_rules(),
        }
    }
}

impl AppConfig {
    pub fn load_or_create(config_dir: &Path) -> Self {
        let path = config_dir.join("config.json");
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) {
                return cfg;
            }
        }
        let cfg = Self::default();
        if std::fs::create_dir_all(config_dir).is_ok() {
            if let Ok(pretty) = serde_json::to_string_pretty(&cfg) {
                let _ = std::fs::write(&path, pretty);
            }
        }
        cfg
    }

    pub fn build_resume_command(&self, agent: &DetectedAgent) -> Option<String> {
        if !self.restore_agent_sessions {
            return None;
        }
        let rule = self
            .agent_resume_rules
            .iter()
            .find(|r| r.name == agent.tool)?;
        let id = agent.session_id.as_deref()?;
        if id.trim().is_empty()
            || id.chars().any(char::is_control)
            || id.starts_with('-')
            || !rule.resume_id_args.iter().any(|a| a.contains("{id}"))
        {
            return None;
        }
        let args = rule.resume_id_args.iter().map(|a| a.replace("{id}", id));
        let mut parts = vec![shell_quote(&rule.name)];
        for arg in args {
            parts.push(shell_quote(&arg));
        }
        Some(parts.join(" "))
    }
}

pub fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'@')
        })
    {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_builds_exact_resume_commands() {
        let cfg = AppConfig::default();

        assert_eq!(
            cfg.build_resume_command(&DetectedAgent {
                tool: "claude".into(),
                session_id: None,
            })
            .as_deref(),
            None
        );
        assert_eq!(
            cfg.build_resume_command(&DetectedAgent {
                tool: "claude".into(),
                session_id: Some("abc-123".into()),
            })
            .as_deref(),
            Some("claude --resume abc-123")
        );
        assert_eq!(
            cfg.build_resume_command(&DetectedAgent {
                tool: "codex".into(),
                session_id: None,
            })
            .as_deref(),
            None
        );
        assert_eq!(
            cfg.build_resume_command(&DetectedAgent {
                tool: "codex".into(),
                session_id: Some("0195f1a2".into()),
            })
            .as_deref(),
            Some("codex resume 0195f1a2")
        );
        assert_eq!(
            cfg.build_resume_command(&DetectedAgent {
                tool: "agy".into(),
                session_id: None,
            })
            .as_deref(),
            None
        );
        assert_eq!(
            cfg.build_resume_command(&DetectedAgent {
                tool: "pi".into(),
                session_id: Some("sess with space".into()),
            })
            .as_deref(),
            Some("pi --session 'sess with space'")
        );
    }

    #[test]
    fn a_rule_without_an_id_placeholder_cannot_restore_a_specific_chat() {
        let mut cfg = AppConfig::default();
        cfg.agent_resume_rules[0].resume_id_args = vec!["--continue".into()];
        let agent = DetectedAgent {
            tool: "claude".into(),
            session_id: Some("abc".into()),
        };
        assert!(cfg.build_resume_command(&agent).is_none());
    }

    #[test]
    fn disabled_restore_returns_none() {
        let mut cfg = AppConfig::default();
        cfg.restore_agent_sessions = false;
        assert!(cfg
            .build_resume_command(&DetectedAgent {
                tool: "claude".into(),
                session_id: None,
            })
            .is_none());
    }
}
