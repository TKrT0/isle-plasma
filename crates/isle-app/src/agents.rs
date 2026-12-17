//! AI agent alerts: Claude Code, Codex and Antigravity (agy) run `isle agent-hook <agent>`
//! when they need you or finish a turn, and the island shows it. Claude Code and Codex
//! permissions can be answered from the island; without an answer the agent asks in its
//! terminal as usual. agy has no hook for its permission prompts, so its own desktop
//! notification (through the terminal) announces them. `isle hooks install|remove` adds or takes out isle's own
//! entries in each agent's config; the user's other hooks and settings are kept.

use crate::ipc::{AgentCall, NotifyRequest, Permission};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Marks isle's entries in the agents' configs.
const MARK: &str = "isle agent-hook";

/// Seconds an agent waits for a permission hook: more than the hook waits for isle.
const PERMISSION_TIMEOUT: u32 = 120;
/// Longest command sent to the island. A longer one can only be approved in the terminal.
const MAX_DETAIL_CHARS: usize = 8_000;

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
        "PermissionRequest" => match input["tool_name"].as_str() {
            Some("AskUserQuestion") => "Tiene una pregunta para ti".to_string(),
            Some("ExitPlanMode") => "Su plan está listo para revisar".to_string(),
            _ => permission_body(input),
        },
        // Only tells where the session is; what you wrote stays here.
        "UserPromptSubmit" => String::new(),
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
        add: None,
        agent: Some(AgentCall {
            session: ["session_id", "conversationId"]
                .iter()
                .find_map(|k| input[*k].as_str())
                .unwrap_or_default()
                .to_string(),
            pids: Vec::new(),
            asking: event == "PermissionRequest",
            prompted: event == "UserPromptSubmit",
            permission: (event == "PermissionRequest")
                .then(|| permission(input))
                .flatten(),
        }),
    })
}

/// What the agent wants to do, if it can be answered with a yes or no.
fn permission(input: &Value) -> Option<Permission> {
    let tool = input["tool_name"].as_str()?;
    let args = &input["tool_input"];
    let path = ["file_path", "notebook_path"]
        .iter()
        .find_map(|k| args[*k].as_str());
    let (verb, detail) = match tool {
        "AskUserQuestion" | "ExitPlanMode" => return None,
        // Codex patches: the command is the patch itself.
        "apply_patch" => (
            "Quiere aplicar este cambio",
            args["command"].as_str()?.to_string(),
        ),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            ("Quiere modificar el archivo", path?.to_string())
        }
        _ => match args["command"].as_str() {
            Some(command) => ("Quiere ejecutar", command.to_string()),
            None => ("Quiere usar", format!("{tool} {args}")),
        },
    };
    let complete = detail.chars().count() <= MAX_DETAIL_CHARS;
    Some(Permission {
        verb: verb.to_string(),
        detail: detail.chars().take(MAX_DETAIL_CHARS).collect(),
        complete,
    })
}

/// The hook's answer to the agent; `{}` leaves the decision to its terminal.
fn decision(answer: Option<bool>) -> Value {
    let decision = match answer {
        Some(true) => json!({"behavior": "allow"}),
        Some(false) => {
            json!({"behavior": "deny", "message": "El usuario lo ha denegado desde la isla."})
        }
        None => return json!({}),
    };
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}})
}

/// Parent process from `/proc/<pid>/stat`; the name in parentheses may hold anything.
fn parent_pid(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

pub fn ancestors() -> Vec<u32> {
    let parent = |pid: &u32| {
        let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        parent_pid(&String::from_utf8_lossy(&stat)).filter(|p| *p > 1)
    };
    std::iter::successors(Some(std::process::id()), parent)
        .skip(1)
        .take(32)
        .collect()
}

fn permission_body(input: &Value) -> String {
    match input["tool_name"].as_str() {
        Some(tool) => format!("Necesita tu permiso para usar {tool}"),
        None => "Necesita tu permiso".to_string(),
    }
}

/// `isle agent-hook <agent>`: reads the hook's JSON on stdin, tells the island, and always
/// exits 0. Only an explicit answer from the island decides anything; otherwise it prints
/// `{}` and the agent carries on as it would without isle.
pub fn run_hook(agent: &str) {
    use std::io::Read;
    let mut raw = String::new();
    // A `Write` carries the whole file.
    let _ = std::io::stdin().take(64 << 20).read_to_string(&mut raw);
    let mut answer = None;
    if let Some(mut req) = serde_json::from_str(&raw)
        .ok()
        .and_then(|v| alert(agent, &v))
        && let Some(call) = &mut req.agent
    {
        call.pids = ancestors();
        if call.permission.is_some() {
            answer = crate::ipc::ask(&req);
        } else {
            // isle not running: the agent asks in its terminal as usual.
            let _ = crate::ipc::send(&req);
        }
    }
    println!("{}", decision(answer));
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
        (
            home.join(".gemini/antigravity-cli/settings.json"),
            "Antigravity",
            agy_settings,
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
    if install && env_dir("CODEX_HOME", ".codex").is_dir() {
        println!(
            "Codex: revisa y acepta los hooks nuevos con /hooks; hasta entonces no los ejecuta"
        );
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
///
/// `events` pairs each event with its timeout in seconds.
fn grouped_hooks(config: &mut Value, events: &[(&str, u32)], cmd: Option<&str>) {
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
    for (event, timeout) in events {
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
            groups
                .push(json!({"hooks": [{"type": "command", "command": cmd, "timeout": timeout}]}));
        }
    }
    let map = hooks.as_object_mut().expect("object");
    map.retain(|_, v| v.as_array().is_none_or(|a| !a.is_empty()));
    if map.is_empty() {
        config.as_object_mut().expect("object").remove("hooks");
    }
}

fn claude_hooks(config: &mut Value, cmd: Option<&str>) {
    let events = [
        ("Notification", 5),
        ("PermissionRequest", PERMISSION_TIMEOUT),
        ("Stop", 5),
        ("UserPromptSubmit", 5),
    ];
    grouped_hooks(config, &events, cmd);
}

fn codex_hooks(config: &mut Value, cmd: Option<&str>) {
    let events = [("PermissionRequest", PERMISSION_TIMEOUT), ("Stop", 5)];
    grouped_hooks(config, &events, cmd);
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

/// agy announces its permission prompts itself, with a terminal notification, when this is
/// on. A value already chosen is kept; removing takes it back to agy's default.
fn agy_settings(config: &mut Value, cmd: Option<&str>) {
    if let Some(map) = config.as_object_mut() {
        if cmd.is_some() {
            map.entry("notifications").or_insert(json!(true));
        } else {
            map.remove("notifications");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_carry_the_literal_request() {
        let ask = |tool: &str, args: Value| {
            let input = json!({"hook_event_name": "PermissionRequest", "session_id": "s",
                "cwd": "/x/isle", "tool_name": tool, "tool_input": args});
            let call = alert("claude", &input).unwrap().agent.unwrap();
            assert!(call.asking);
            assert_eq!(call.session, "s");
            call.permission
        };
        let p = ask(
            "Bash",
            json!({"command": "ls  -la\nrm x", "description": "list"}),
        )
        .unwrap();
        assert_eq!((p.detail.as_str(), p.complete), ("ls  -la\nrm x", true));
        let p = ask("Write", json!({"file_path": "/a/b", "content": "…"})).unwrap();
        assert_eq!(p.detail, "/a/b");
        let p = ask("mcp__x__y", json!({"q": 1})).unwrap();
        assert_eq!(p.detail, "mcp__x__y {\"q\":1}");
        let p = ask("Bash", json!({"command": "x".repeat(MAX_DETAIL_CHARS + 1)})).unwrap();
        assert!(!p.complete);
        assert!(ask("AskUserQuestion", json!({})).is_none());
        assert!(ask("ExitPlanMode", json!({})).is_none());
    }

    #[test]
    fn what_you_write_is_not_sent() {
        let input = json!({"hook_event_name": "UserPromptSubmit", "session_id": "s",
            "cwd": "/x/isle", "prompt": "secreto"});
        let req = alert("claude", &input).unwrap();
        assert!(!serde_json::to_string(&req).unwrap().contains("secreto"));
        assert!(req.agent.unwrap().prompted);
    }

    #[test]
    fn only_an_explicit_answer_is_a_decision() {
        assert_eq!(decision(None), json!({}));
        let out = |a| decision(Some(a))["hookSpecificOutput"].clone();
        assert_eq!(out(true)["hookEventName"], "PermissionRequest");
        assert_eq!(out(true)["decision"], json!({"behavior": "allow"}));
        assert_eq!(out(false)["decision"]["behavior"], "deny");
    }

    #[test]
    fn finds_the_parent_process() {
        assert_eq!(parent_pid("12 (a) b (c) S 7 12 12 0"), Some(7));
        assert_eq!(parent_pid("garbage"), None);
        assert!(ancestors().contains(&std::os::unix::process::parent_id()));
    }

    #[test]
    fn agy_notifications_are_switched_back() {
        let mut cfg = json!({"model": "x"});
        agy_settings(&mut cfg, Some("isle"));
        assert_eq!(cfg, json!({"model": "x", "notifications": true}));
        agy_settings(&mut cfg, None);
        assert_eq!(cfg, json!({"model": "x"}));
        let mut off = json!({"notifications": false});
        agy_settings(&mut off, Some("isle"));
        assert_eq!(off, json!({"notifications": false}));
    }

    #[test]
    fn alerts_say_who_needs_you_and_skip_noise() {
        let perm = json!({"hook_event_name": "Notification", "cwd": "/home/u/isle",
            "message": "Claude needs your permission to use Bash", "tool_name": "Bash"});
        let req = alert("claude", &perm).unwrap();
        assert_eq!(req.title, "Claude Code · isle");
        assert_eq!(req.body, "Necesita tu permiso para usar Bash");
        assert!(!req.agent.unwrap().asking);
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
        let ask = &cfg["hooks"]["PermissionRequest"][0]["hooks"][0];
        assert_eq!(ask["timeout"], PERMISSION_TIMEOUT);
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
