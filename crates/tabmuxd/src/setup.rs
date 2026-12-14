//! Opt-in per-user integrations. Plan every change before writing any files.
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tabmuxd::config::shell_quote;

const SHELL: &str = include_str!("codex-shell.sh");
const PI: &str = include_str!("pi-extension.ts");
const TOOLS: [&str; 4] = ["claude", "codex", "agy", "pi"];

fn json_hook(tool: &str, old: &str, exe: &str, install: bool) -> Result<String, String> {
    let mut settings: Value = if old.is_empty() {
        json!({})
    } else {
        serde_json::from_str(old).map_err(|e| e.to_string())?
    };
    let original = settings.clone();
    let obj = settings.as_object_mut().ok_or("expected a JSON object")?;
    let handler =
        json!({"type":"command","command":format!("{} hook {tool}",shell_quote(exe)),"timeout":5});
    if tool == "agy" {
        let name = "tabmux-session";
        let entry = json!({"SessionStart":[handler], "PreInvocation":[handler]});
        if obj.get(name).is_some_and(|v| *v != entry) {
            return Err("conflicting tabmux-session entry".into());
        }
        if install {
            obj.insert(name.into(), entry);
        } else {
            obj.remove(name);
        }
    } else {
        if !install && !obj.contains_key("hooks") {
            return Ok(old.into());
        }
        let hooks = obj
            .entry("hooks")
            .or_insert(json!({}))
            .as_object_mut()
            .ok_or("expected hooks object")?;
        if !install && !hooks.contains_key("SessionStart") {
            return Ok(old.into());
        }
        let entries = hooks
            .entry("SessionStart")
            .or_insert(json!([]))
            .as_array_mut()
            .ok_or("expected SessionStart array")?;
        let group = json!({"hooks":[handler]});
        if install {
            if !entries.contains(&group) {
                entries.push(group);
            }
        } else {
            if !entries.contains(&group) {
                return Ok(old.into());
            }
            entries.retain(|v| *v != group);
            if entries.is_empty() {
                hooks.remove("SessionStart");
            }
            if hooks.is_empty() {
                obj.remove("hooks");
            }
        }
    }
    if settings == original {
        return Ok(old.into());
    }
    Ok(serde_json::to_string_pretty(&settings).unwrap() + "\n")
}

fn content(kind: &str, old: &str, exe: &str, install: bool) -> Result<String, String> {
    match kind {
        "shell" => {
            if old.contains("# >>> tabmux codex >>>") && !old.contains(SHELL) {
                return Err("modified Tabmux shell block, refusing to overwrite".into());
            }
            if install && !old.contains(SHELL) {
                let newline = if old.is_empty() || old.ends_with('\n') {
                    ""
                } else {
                    "\n"
                };
                Ok(format!("{old}{newline}{SHELL}"))
            } else if !install {
                Ok(old.replace(SHELL, ""))
            } else {
                Ok(old.into())
            }
        }
        "pi" => {
            let extension = PI.replace("__TABMUXD__", &json!(exe).to_string());
            if !old.is_empty() && old != extension {
                return Err("file already exists with different contents".into());
            }
            Ok(if install { extension } else { String::new() })
        }
        _ => json_hook(kind, old, exe, install),
    }
}

struct Change {
    path: PathBuf,
    old: Option<String>,
    new: String,
    mode: u32,
}

impl Change {
    fn apply(&self) -> io::Result<()> {
        let path = &self.path;
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        if read(path)? != self.old {
            return Err(io::Error::other("file changed during setup"));
        }
        if self.new.is_empty() {
            return fs::remove_file(path);
        }
        let tmp = parent.join(format!(".tabmux-{}", uuid::Uuid::new_v4()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = (|| {
            file.write_all(self.new.as_bytes())?;
            file.set_permissions(fs::Permissions::from_mode(self.mode))?;
            file.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => fs::read_to_string(path).map(Some),
        Ok(_) => Err(io::Error::other(
            "expected a regular file, refusing to replace a symlink or directory",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    let action = args.first().map(String::as_str).unwrap_or("status");
    if !matches!(action, "install" | "remove" | "status") {
        return Err("Usage: tabmux hooks [status|install|remove] [claude codex agy pi]".into());
    }
    let home = dirs::home_dir().ok_or("missing home directory")?;
    let base = |key: &str, default: &str| {
        env::var_os(key)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(default))
    };
    let mut targets = vec![
        (
            "claude",
            base("CLAUDE_CONFIG_DIR", ".claude").join("settings.json"),
        ),
        ("codex", base("CODEX_HOME", ".codex").join("hooks.json")),
        ("agy", home.join(".gemini/config/hooks.json")),
        (
            "pi",
            base("PI_CODING_AGENT_DIR", ".pi/agent").join("extensions/tabmux-session.ts"),
        ),
    ];
    if args.len() > 1 {
        for tool in &args[1..] {
            if !TOOLS.contains(&tool.as_str()) {
                return Err(format!("unknown agent: {tool}"));
            }
        }
        targets.retain(|(name, _)| args[1..].iter().any(|s| s == name));
    }
    let codex = targets.iter().any(|t| t.0 == "codex");
    if codex {
        let shell = env::var_os("SHELL").map(PathBuf::from).unwrap_or_default();
        match shell.file_name().and_then(|s| s.to_str()) {
            Some("bash") => targets.push(("shell", home.join(".bashrc"))),
            Some("zsh") => targets.push(("shell", base("ZDOTDIR", "").join(".zshrc"))),
            _ => eprintln!("For Codex use codex --no-daemon to keep hooks local to this tab."),
        }
    }
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_str().ok_or("invalid executable path")?;
    if action == "install" && env::var_os("APPIMAGE").is_some() {
        return Err(
            "Install hooks using a stable tabmuxd path outside the temporary AppImage mount."
                .into(),
        );
    }
    let mut changes = Vec::new();
    for (kind, path) in targets {
        let old = read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mode = fs::metadata(&path)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0o600);
        let new = content(kind, old.as_deref().unwrap_or(""), exe, action != "remove")
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let same = old.as_deref().unwrap_or("") == new;
        if action == "status" {
            println!(
                "{}  {}",
                if same { "installed" } else { "missing" },
                path.display()
            );
        } else if !same {
            changes.push(Change {
                path,
                old,
                new,
                mode,
            });
        }
    }
    for change in changes {
        change
            .apply()
            .map_err(|e| format!("{}: {e}", change.path.display()))?;
        println!("Updated {}", change.path.display());
    }
    if codex && action == "install" {
        println!("Open a new Tabmux terminal and review the Tabmux hook in Codex with /hooks.");
    }
    Ok(())
}
