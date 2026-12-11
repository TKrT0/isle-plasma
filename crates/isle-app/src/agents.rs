//! AI agent alerts: Claude Code, Codex and Antigravity (agy) run `isle agent-hook <agent>`
//! when they need you or finish a turn, and the island shows it. Alert only: the agent
//! still asks in its terminal. `isle hooks install|remove` adds or takes out isle's own
//! entries in each agent's config; the user's other hooks and settings are kept.

use crate::ipc::NotifyRequest;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Marks isle's entries in the agents' configs.
const MARK: &str = "isle agent-hook";

/// What the island says for one hook call, `None` when it should stay quiet.
pub fn alert(agent: &str, input: &Value) -> Option<NotifyRequest> {
    let app = match agent {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "agy" => "Antigravity",
        _ => return None,
    };
    let event = input["hook_event_name"]
        .as_str()
        .or(input["hookEventName"].as_str())
        .unwrap_or_default();
    let body = match event {
        "Notification" => {
            let message = input["message"].as_str().unwrap_or_default();
            // The idle reminder follows a finished turn the Stop alert already announced.
            if input["notification_type"] == "idle_prompt"
                || message.contains("waiting for your input")
            {
                return None;
            }
            if message.contains("permission") {
                permission_body(input)
            } else {
                message.to_string()
            }
        }
        "PermissionRequest" => permission_body(input),
        "Stop" => match input["terminationReason"].as_str() {
            Some("USER_CANCELED") => return None,
            Some("ERROR") => "Se detuvo por un error".to_string(),
            _ => "Terminó; te toca".to_string(),
        },
        _ => return None,
    };
    let project = input["cwd"]
        .as_str()
        .and_then(|cwd| Path::new(cwd).file_name())
        .map(|name| name.to_string_lossy().into_owned());
    Some(NotifyRequest {
        title: match project {
            Some(p) => format!("{app} · {p}"),
            None => app.to_string(),
        },
        body,
        app: Some(app.to_string()),
        open: None,
        quiet_if_terminal: true,
    })
}

fn permission_body(input: &Value) -> String {
    match input["tool_name"].as_str() {
        Some(tool) => format!("Necesita tu permiso para usar {tool}"),
        None => "Necesita tu permiso".to_string(),
    }
}

/// `isle agent-hook <agent>`: reads the hook's JSON on stdin, tells the island, and always
/// exits 0 with an empty JSON answer, so the agent carries on as it would without isle.
pub fn run_hook(agent: &str) {
    use std::io::Read;
    let mut raw = String::new();
    let _ = std::io::stdin().take(1 << 20).read_to_string(&mut raw);
    if let Some(req) = serde_json::from_str(&raw)
        .ok()
        .and_then(|v| alert(agent, &v))
    {
        // isle not running: the agent asks in its terminal as usual.
        let _ = crate::ipc::send(&req);
    }
    println!("{{}}");
}

/// `isle hooks install|remove`. Only agents that are present are touched.
pub fn run_hooks_command(args: &[String]) -> Result<(), String> {
    let install = match args.first().map(String::as_str) {
        Some("install") => true,
        Some("remove") => false,
        _ => return Err("uso: isle hooks install|remove".into()),
    };
    let home = dirs::home_dir().ok_or("sin carpeta personal")?;
    let isle = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = |agent: &str| format!("{} agent-hook {agent}", isle.display());
    let env_dir = |var: &str, default: &str| {
        std::env::var_os(var).map_or_else(|| home.join(default), PathBuf::from)
    };
    let targets = [
        (
            env_dir("CLAUDE_CONFIG_DIR", ".claude").join("settings.json"),
            "Claude Code",
            claude_hooks as fn(&mut Value, Option<&str>),
            command("claude"),
        ),
        (
            env_dir("CODEX_HOME", ".codex").join("hooks.json"),
            "Codex",
            codex_hooks,
            command("codex"),
        ),
        (
            home.join(".gemini/config/hooks.json"),
            "Antigravity",
            agy_hooks,
            command("agy"),
        ),
    ];
    for (path, name, edit, cmd) in targets {
        // The agent's own folder must exist: never create config for an agent not installed.
        if !path.parent().is_some_and(Path::is_dir) {
            continue;
        }
        let mut config: Value = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("{}: JSON inválido ({e}); no lo toco", path.display()))?,
            Err(_) => json!({}),
        };
        let before = config.clone();
        edit(&mut config, install.then_some(cmd.as_str()));
        if config != before {
            let text = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
            std::fs::write(&path, text + "\n").map_err(|e| format!("{}: {e}", path.display()))?;
            println!(
                "{name}: {} ({})",
                if install {
                    "avisos activados"
                } else {
                    "avisos quitados"
                },
                path.display()
            );
        }
    }
    Ok(())
}

/// Removes isle's handlers from a list of `{"hooks": [...]}` groups (Claude/Codex shape),
/// dropping groups left empty.
fn strip_grouped(groups: &mut Vec<Value>) {
    for group in groups.iter_mut() {
        if let Some(hooks) = group["hooks"].as_array_mut() {
            hooks.retain(|h| !h["command"].as_str().is_some_and(|c| c.contains(MARK)));
        }
    }
    groups.retain(|g| g["hooks"].as_array().is_none_or(|h| !h.is_empty()));
}

/// Claude Code (`settings.json`) and Codex (`hooks.json`) share the `hooks.<Event>` shape.
fn grouped_hooks(config: &mut Value, events: &[&str], cmd: Option<&str>) {
    if !config.is_object() {
        *config = json!({});
    }
    let hooks = config
        .as_object_mut()
        .expect("object")
        .entry("hooks")
        .or_insert_with(|| json!({}));
    if !hooks.is_object() {
        return;
    }
    for event in events {
        let list = hooks
            .as_object_mut()
            .expect("object")
            .entry(*event)
            .or_insert_with(|| json!([]));
        let Some(groups) = list.as_array_mut() else {
            continue;
        };
        strip_grouped(groups);
        if let Some(cmd) = cmd {
            groups.push(json!({"hooks": [{"type": "command", "command": cmd, "timeout": 5}]}));
        }
    }
    let map = hooks.as_object_mut().expect("object");
    map.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));
    if map.is_empty() {
        config.as_object_mut().expect("object").remove("hooks");
    }
}

fn claude_hooks(config: &mut Value, cmd: Option<&str>) {
    grouped_hooks(config, &["Notification", "Stop"], cmd);
}

fn codex_hooks(config: &mut Value, cmd: Option<&str>) {
    grouped_hooks(config, &["PermissionRequest", "Stop"], cmd);
}

/// agy's `hooks.json`: named hooks, each with flat handler lists per event.
fn agy_hooks(config: &mut Value, cmd: Option<&str>) {
    if !config.is_object() {
        *config = json!({});
    }
    let map = config.as_object_mut().expect("object");
    map.remove("isle");
    if let Some(cmd) = cmd {
        map.insert(
            "isle".into(),
            json!({"Stop": [{"type": "command", "command": cmd, "timeout": 5}]}),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_say_who_needs_you_and_skip_noise() {
        let perm = json!({"hook_event_name": "Notification", "cwd": "/home/u/isle",
            "message": "Claude needs your permission to use Bash", "tool_name": "Bash"});
        let req = alert("claude", &perm).unwrap();
        assert_eq!(req.title, "Claude Code · isle");
        assert_eq!(req.body, "Necesita tu permiso para usar Bash");
        assert!(req.quiet_if_terminal);
        let idle = json!({"hook_event_name": "Notification", "message": "Claude is waiting for your input"});
        assert!(alert("claude", &idle).is_none());
        let done = json!({"hookEventName": "Stop", "terminationReason": "NO_TOOL_CALL"});
        assert_eq!(alert("agy", &done).unwrap().body, "Terminó; te toca");
        let canceled = json!({"hookEventName": "Stop", "terminationReason": "USER_CANCELED"});
        assert!(alert("agy", &canceled).is_none());
        assert!(alert("other", &done).is_none());
    }

    #[test]
    fn install_is_idempotent_and_remove_keeps_the_users_hooks() {
        let mut cfg = json!({"theme": "dark", "hooks": {"Stop": [
            {"hooks": [{"type": "command", "command": "my-own.sh"}]}]}});
        let cmd = "/x/isle agent-hook claude";
        claude_hooks(&mut cfg, Some(cmd));
        claude_hooks(&mut cfg, Some(cmd));
        assert_eq!(cfg["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(cfg["hooks"]["Notification"].as_array().unwrap().len(), 1);
        claude_hooks(&mut cfg, None);
        assert_eq!(
            cfg,
            json!({"theme": "dark", "hooks": {"Stop": [
                {"hooks": [{"type": "command", "command": "my-own.sh"}]}]}})
        );
        let mut bare = json!({"theme": "dark"});
        claude_hooks(&mut bare, Some(cmd));
        claude_hooks(&mut bare, None);
        assert_eq!(bare, json!({"theme": "dark"}));

        let mut agy = json!({"lint": {"Stop": []}});
        agy_hooks(&mut agy, Some("/x/isle agent-hook agy"));
        assert_eq!(agy["isle"]["Stop"][0]["timeout"], 5);
        agy_hooks(&mut agy, None);
        assert_eq!(agy, json!({"lint": {"Stop": []}}));
    }
}
