//! Local control socket: `isle notify "Título" "Mensaje"` from scripts, builds and agent
//! hooks shows a notification; `isle open control` opens (or closes) a tab, e.g. from a
//! KDE global shortcut.
//!
//! The socket lives at `$XDG_RUNTIME_DIR/isle.sock` (mode 0600, inside a 0700 runtime
//! dir). Each connection sends one JSON line; the listener is a calloop source, so it
//! costs nothing until a client connects.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

/// Largest request accepted from a client.
const MAX_REQUEST_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyRequest {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub app: Option<String>,
    /// Tab to open instead of notifying (`isle open`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// Reminder to save (`isle add`); empty to write it on the island.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentCall>,
}

/// Where an agent's alert comes from, and the permission it waits for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCall {
    pub session: String,
    /// The hook's ancestors, nearest first: one of them is the terminal's process.
    pub pids: Vec<u32>,
    /// The agent is asking something right now (not a reminder of it).
    #[serde(default)]
    pub asking: bool,
    /// No alert: you have just written to the agent, so its window is the active one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prompted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permission {
    pub verb: String,
    pub detail: String,
    /// `detail` was not cut.
    pub complete: bool,
}

/// How long a hook waits for an answer; its own timeout in the agent's config is longer.
const ANSWER_WAIT: Duration = Duration::from_secs(110);
pub const ALLOW: &str = "allow";
pub const DENY: &str = "deny";

pub fn socket_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("isle.sock"))
}

/// Binds the socket, replacing a stale file left by a previous run. Fails if another
/// isle is already listening.
pub fn bind() -> std::io::Result<UnixListener> {
    let path = socket_path().ok_or_else(|| std::io::Error::other("XDG_RUNTIME_DIR is not set"))?;
    if path.exists() {
        if UnixStream::connect(&path).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "another isle is already listening",
            ));
        }
        std::fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Reads one request from an accepted client. A slow or silent client is cut off after
/// a short timeout so it can never stall the event loop.
pub fn read_request(stream: &UnixStream) -> Option<NotifyRequest> {
    stream.set_nonblocking(false).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(250)))
        .ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(MAX_REQUEST_BYTES))
        .read_line(&mut line)
        .ok()?;
    let req: NotifyRequest = serde_json::from_str(line.trim()).ok()?;
    (req.open.is_some()
        || req.add.is_some()
        || !req.title.trim().is_empty()
        || !req.body.trim().is_empty())
    .then_some(req)
}

/// Asks isle and waits for the answer: `Some(true)` to allow, `Some(false)` to deny.
/// Anything else (isle closed, no answer in time) is no decision.
pub fn ask(req: &NotifyRequest) -> Option<bool> {
    read_answer(connect_and_send(req).ok()?, ANSWER_WAIT)
}

fn read_answer(stream: UnixStream, wait: Duration) -> Option<bool> {
    stream.set_read_timeout(Some(wait)).ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(64)).read_line(&mut line).ok()?;
    match line.as_str() {
        "allow\n" => Some(true),
        "deny\n" => Some(false),
        _ => None,
    }
}

/// Client side of `isle notify`.
pub fn send(req: &NotifyRequest) -> Result<(), String> {
    connect_and_send(req).map(drop)
}

fn connect_and_send(req: &NotifyRequest) -> Result<UnixStream, String> {
    let path = socket_path().ok_or("XDG_RUNTIME_DIR no está definido")?;
    let mut stream = UnixStream::connect(&path).map_err(|_| {
        format!(
            "isle no está en ejecución (no hay socket en {})",
            path.display()
        )
    })?;
    let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .map_err(|e| format!("no se pudo enviar a isle: {e}"))?;
    Ok(stream)
}

/// Parses `isle notify` arguments: `[--app APP] TITLE [BODY]`, or `--title/-t`,
/// `--body/-b`, `--app/-a` in any order.
pub fn parse_notify_args(args: &[String]) -> Result<NotifyRequest, String> {
    let mut title = None;
    let mut body = None;
    let mut app = None;
    let mut positional = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("falta el valor de {name}"))
        };
        match arg.as_str() {
            "-t" | "--title" => title = Some(value(arg)?),
            "-b" | "--body" => body = Some(value(arg)?),
            "-a" | "--app" => app = Some(value(arg)?),
            "-h" | "--help" => return Err(NOTIFY_USAGE.to_string()),
            other if other.starts_with('-') && other.len() > 1 => {
                return Err(format!("opción desconocida: {other}\n{NOTIFY_USAGE}"));
            }
            other => positional.push(other.to_string()),
        }
    }
    let mut positional = positional.into_iter();
    let title = title.or_else(|| positional.next()).unwrap_or_default();
    let body = body.or_else(|| positional.next()).unwrap_or_default();
    if title.trim().is_empty() && body.trim().is_empty() {
        return Err(NOTIFY_USAGE.to_string());
    }
    Ok(NotifyRequest {
        title,
        body,
        app,
        open: None,
        ..Default::default()
    })
}

/// Tabs accepted by `isle open`.
pub const OPEN_USAGE: &str =
    "Uso: isle open control|notifications|timer|reminders|clipboard|files|calendar|usage";

pub fn parse_open_args(args: &[String]) -> Result<NotifyRequest, String> {
    let [tab] = args else {
        return Err(OPEN_USAGE.to_string());
    };
    if tab != "files" && tab_by_name(tab).is_none() {
        return Err(OPEN_USAGE.to_string());
    }
    Ok(NotifyRequest {
        title: String::new(),
        body: String::new(),
        app: None,
        open: Some(tab.clone()),
        ..Default::default()
    })
}

pub fn tab_by_name(name: &str) -> Option<isle_core::ExpandedTab> {
    use isle_core::ExpandedTab::*;
    Some(match name {
        "control" => Control,
        "notifications" => Notifications,
        "timer" => Overview,
        "reminders" => Tasks,
        "clipboard" | "shelf" => Clipboard,
        "calendar" => Calendar,
        "usage" => Usage,
        _ => return None,
    })
}

pub const NOTIFY_USAGE: &str = "Uso: isle notify [--app APP] TÍTULO [MENSAJE]
       isle notify --title TÍTULO [--body MENSAJE] [--app APP]";

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_positional_and_flags() {
        assert_eq!(
            parse_notify_args(&args(&["Build", "listo"])).unwrap(),
            NotifyRequest {
                title: "Build".into(),
                body: "listo".into(),
                app: None,
                open: None,
                ..Default::default()
            }
        );
        assert_eq!(
            parse_notify_args(&args(&["--app", "cargo", "-b", "ok", "-t", "Tests"])).unwrap(),
            NotifyRequest {
                title: "Tests".into(),
                body: "ok".into(),
                app: Some("cargo".into()),
                open: None,
                ..Default::default()
            }
        );
        assert!(parse_notify_args(&args(&[])).is_err());
        assert!(parse_notify_args(&args(&["--title"])).is_err());
        assert_eq!(
            parse_open_args(&args(&["control"]))
                .unwrap()
                .open
                .as_deref(),
            Some("control")
        );
        assert!(parse_open_args(&args(&["nope"])).is_err());
    }

    #[test]
    fn reads_one_json_line_from_a_client() {
        let (client, server) = UnixStream::pair().unwrap();
        let mut client = client;
        client
            .write_all(b"{\"title\":\"Hola\",\"body\":\"mundo\"}\n")
            .unwrap();
        drop(client);
        let req = read_request(&server).unwrap();
        assert_eq!(req.title, "Hola");
        assert_eq!(req.body, "mundo");

        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(b"not json\n").unwrap();
        drop(client);
        assert!(read_request(&server).is_none());
    }

    #[test]
    fn only_a_whole_answer_decides() {
        let answer = |sent: &[u8]| {
            let (mut isle, hook) = UnixStream::pair().unwrap();
            isle.write_all(sent).unwrap();
            drop(isle);
            read_answer(hook, Duration::from_millis(50))
        };
        assert_eq!(answer(b"allow\n"), Some(true));
        assert_eq!(answer(b"deny\n"), Some(false));
        for none in [&b""[..], b"allow", b"\n", b"allowed\n"] {
            assert_eq!(answer(none), None);
        }
        let (_isle, hook) = UnixStream::pair().unwrap();
        assert_eq!(read_answer(hook, Duration::from_millis(50)), None);
    }
}
