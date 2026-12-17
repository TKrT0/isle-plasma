//! Meta+N for a new reminder, registered with KDE so that System Settings → Shortcuts lists
//! it under "isle" and can change it.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use tracing::{debug, warn};
use zbus::{Connection, MatchRule, MessageStream, message::Type};

const SERVICE: &str = "org.kde.kglobalaccel";
/// Component, action, and the names shown for them.
const ACTION: [&str; 4] = ["isle", "quick-add", "isle", "Nuevo recordatorio"];
/// `Qt::META | Qt::Key_N`.
const META_N: i32 = 0x1000_004E;
/// `KGlobalAccel` flags.
const SET_PRESENT: u32 = 2;
const IS_DEFAULT: u32 = 8;

async fn register(conn: &Connection) -> zbus::Result<()> {
    let call = async |method: &str, flags: u32| {
        let (path, iface) = ("/kglobalaccel", Some("org.kde.KGlobalAccel"));
        let args = (&ACTION[..], &[META_N][..], flags);
        conn.call_method(Some(SERVICE), path, iface, method, &args)
            .await
    };
    conn.call_method(
        Some(SERVICE),
        "/kglobalaccel",
        Some("org.kde.KGlobalAccel"),
        "doRegister",
        &(&ACTION[..],),
    )
    .await?;
    call("setShortcut", IS_DEFAULT).await?;
    // The keys in use: the default, or what the user chose in Settings.
    let reply = call("setShortcut", SET_PRESENT).await?;
    let keys: Vec<i32> = reply.body().deserialize()?;
    debug!(?keys, "reminder shortcut");
    Ok(())
}

pub async fn watch_shortcut(sink: EventSink) {
    if let Err(err) = run(&sink).await {
        warn!("no global shortcut for reminders: {err}");
    }
}

async fn run(sink: &EventSink) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let pressed = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(SERVICE)?
        .interface("org.kde.kglobalaccel.Component")?
        .member("globalShortcutPressed")?
        .arg(0, ACTION[0])?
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
                    && action == ACTION[1]
                {
                    sink(SystemEvent::QuickAdd);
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
