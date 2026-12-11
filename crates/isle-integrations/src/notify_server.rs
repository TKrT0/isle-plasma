//! Fallback `org.freedesktop.Notifications`, served only when nobody owns the name.
//! Plasma's server lives in the system tray applet: without a Plasma panel nothing owns
//! it, and KNotification apps (Spectacle, Dolphin…) queue their notifications and drop
//! them. This server only hands out ids; the `BecomeMonitor` connection in `power.rs`
//! still sees every `Notify` call and remains the single source of island events.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use tracing::{info, warn};
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;
use zbus::interface;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

#[derive(Default)]
struct Server {
    last_id: AtomicU32,
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app_name: &str,
        replaces_id: u32,
        _app_icon: &str,
        _summary: &str,
        _body: &str,
        _actions: Vec<String>,
        _hints: HashMap<String, OwnedValue>,
        _expire_timeout: i32,
    ) -> u32 {
        if replaces_id != 0 {
            return replaces_id;
        }
        self.last_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    async fn close_notification(
        &self,
        id: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        // Reason 3: closed by a call to CloseNotification.
        let _ = Self::notification_closed(&emitter, id, 3).await;
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["body", "body-markup"]
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("isle", "isle", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;
}

/// Serves the fallback while the name is free; yields it if Plasma asks for it later.
pub async fn serve_if_missing() {
    let conn = match zbus::connection::Builder::session()
        .and_then(|b| b.serve_at(PATH, Server::default()))
    {
        Ok(b) => match b.build().await {
            Ok(c) => c,
            Err(err) => return warn!("cannot serve {NAME}: {err}"),
        },
        Err(err) => return warn!("cannot serve {NAME}: {err}"),
    };
    let Ok(dbus) = DBusProxy::new(&conn).await else {
        return;
    };
    let flags = RequestNameFlags::AllowReplacement | RequestNameFlags::DoNotQueue;
    match dbus
        .request_name(NAME.try_into().expect("valid name"), flags)
        .await
    {
        Ok(RequestNameReply::PrimaryOwner) => {
            info!("no notification server on the bus: serving isle's own");
            // Keep the connection (and the name) alive for the life of the runtime.
            std::future::pending::<()>().await;
        }
        Ok(_) => {} // Plasma (or another daemon) owns it: monitor mode is enough.
        Err(err) => warn!("cannot request {NAME}: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Connection;

    /// Needs a session bus with no notification server: `dbus-run-session -- cargo test
    /// -p isle-integrations notify_server -- --ignored`.
    #[tokio::test]
    #[ignore = "needs a private session bus"]
    async fn answers_notify_when_name_is_free() {
        tokio::spawn(serve_if_missing());
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let app = Connection::session().await.unwrap();
        let notify = |replaces: u32| {
            let app = app.clone();
            async move {
                app.call_method(
                    Some(NAME),
                    PATH,
                    Some(NAME),
                    "Notify",
                    &(
                        "test",
                        replaces,
                        "",
                        "Captura",
                        "lista",
                        Vec::<String>::new(),
                        HashMap::<String, OwnedValue>::new(),
                        -1i32,
                    ),
                )
                .await
                .unwrap()
                .body()
                .deserialize::<u32>()
                .unwrap()
            }
        };
        let first = notify(0).await;
        assert_eq!(notify(0).await, first + 1);
        assert_eq!(notify(first).await, first);
    }
}
