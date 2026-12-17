//! isle's global shortcuts, registered with KDE so that System Settings → Shortcuts lists
//! them under "isle" and can change them.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use tracing::{debug, warn};
use zbus::{Connection, MatchRule, MessageStream, message::Type};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    QuickAdd,
    Clipboard,
    Scan,
    Files,
    Toggle,
}

const META: i32 = 0x1000_0000;
const SHIFT: i32 = 0x0200_0000;
/// Action, the name shown for it, and its default keys (`Qt::Key` is the letter's code).
const SHORTCUTS: [(Shortcut, &str, &str, i32); 5] = [
    (
        Shortcut::QuickAdd,
        "quick-add",
        "Nuevo recordatorio",
        META | 'N' as i32,
    ),
    (
        Shortcut::Clipboard,
        "clipboard",
        "Portapapeles",
        META | SHIFT | 'V' as i32,
    ),
    (
        Shortcut::Scan,
        "scan",
        "Copiar texto o QR de la pantalla",
        META | SHIFT | 'T' as i32,
    ),
    (Shortcut::Files, "files", "Archivos", META | 'A' as i32),
    (
        Shortcut::Toggle,
        "toggle",
        "Abrir o cerrar la isla",
        META | 'S' as i32,
    ),
];
const SERVICE: &str = "org.kde.kglobalaccel";
const COMPONENT: &str = "isle";
/// `KGlobalAccel` flags.
const SET_PRESENT: u32 = 2;
const IS_DEFAULT: u32 = 8;

async fn register(conn: &Connection) -> zbus::Result<()> {
    let (path, iface) = ("/kglobalaccel", Some("org.kde.KGlobalAccel"));
    for (_, action, label, keys) in SHORTCUTS {
        let id = &[COMPONENT, action, COMPONENT, label][..];
        conn.call_method(Some(SERVICE), path, iface, "doRegister", &(id,))
            .await?;
        let mut used = Vec::new();
        // The last reply has the keys in use: the default, or what the user chose.
        for flags in [IS_DEFAULT, SET_PRESENT] {
            let args = (id, &[keys][..], flags);
            let reply = conn
                .call_method(Some(SERVICE), path, iface, "setShortcut", &args)
                .await?;
            used = reply.body().deserialize::<Vec<i32>>()?;
        }
        debug!(action, ?used, "global shortcut");
    }
    Ok(())
}

pub async fn watch_shortcut(sink: EventSink) {
    if let Err(err) = run(&sink).await {
        warn!("no global shortcuts: {err}");
    }
}

async fn run(sink: &EventSink) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let pressed = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(SERVICE)?
        .interface("org.kde.kglobalaccel.Component")?
        .member("globalShortcutPressed")?
        .arg(0, COMPONENT)?
        .build();
    let mut pressed = MessageStream::for_match_rule(pressed, &conn, None).await?;
    let dbus = zbus::fdo::DBusProxy::new(&conn).await?;
    let mut owners = dbus
        .receive_name_owner_changed_with_args(&[(0, SERVICE)])
        .await?;
    register(&conn).await?;
    loop {
        tokio::select! {
            Some(Ok(msg)) = pressed.next() => {
                let body = msg.body();
                if let Ok((_, action, _)) = body.deserialize::<(String, String, i64)>()
                    && let Some((shortcut, ..)) = SHORTCUTS.iter().find(|s| s.1 == action)
                {
                    sink(SystemEvent::Shortcut(*shortcut));
                }
            }
            // KWin restarted: it forgot us.
            Some(change) = owners.next() => {
                if change.args().is_ok_and(|a| a.new_owner().is_some()) {
                    register(&conn).await?;
                }
            }
            else => return Ok(()),
        }
    }
}
