//! Fallback `org.freedesktop.Notifications`, served only when nobody owns the name.
//! Plasma's server lives in the system tray applet: without a Plasma panel nothing owns
//! it, and KNotification apps (Spectacle, Dolphin…) queue their notifications and drop
//! them. While isle serves, this server is the source of notification events (it knows
//! ids and actions and can send `ActionInvoked`); the `BecomeMonitor` connection in
//! `power.rs` only reports `Notify` calls when someone else is the server.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tracing::{info, warn};
use zbus::fdo::{DBusProxy, RequestNameFlags, RequestNameReply};
use zbus::interface;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// True while isle owns `org.freedesktop.Notifications`.
pub static SERVING: AtomicBool = AtomicBool::new(false);

/// The monitor reports `Notify` calls only when isle's server is not the one receiving them.
pub fn monitor_should_report() -> bool {
    !SERVING.load(Ordering::SeqCst)
}

/// Pairs the flat `[key, label, key, label…]` action array; a trailing odd key is dropped.
pub fn pair_actions(flat: &[String]) -> Vec<(String, String)> {
    flat.as_chunks::<2>()
        .0
        .iter()
        .map(|[key, label]| (key.clone(), label.clone()))
        .collect()
}

/// Local files attached through KNotification's `x-kde-urls` hint.
pub fn parse_urls(hints: &HashMap<String, OwnedValue>) -> Vec<String> {
    hints
        .get("x-kde-urls")
        .and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|u| u.starts_with("file://"))
        .collect()
}

pub enum NotifyCmd {
    Invoke { server_id: u32, key: String },
}

/// Lets the app thread invoke an action on a notification isle's server handed out.
#[derive(Clone)]
pub struct NotifyController {
    tx: mpsc::UnboundedSender<NotifyCmd>,
}

impl NotifyController {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<NotifyCmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn invoke(&self, server_id: u32, key: String) {
        let _ = self.tx.send(NotifyCmd::Invoke { server_id, key });
    }
}

/// Live notifications: server id → (sender's unique name, `resident` hint).
type Live = Arc<Mutex<HashMap<u32, (String, bool)>>>;

struct Server {
    last_id: AtomicU32,
    sink: EventSink,
    live: Live,
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        _app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        _expire_timeout: i32,
        #[zbus(header)] header: Header<'_>,
    ) -> u32 {
        let replaces = replaces_id != 0;
        let id = if replaces {
            replaces_id
        } else {
            self.last_id.fetch_add(1, Ordering::Relaxed) + 1
        };
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let resident = hints
            .get("resident")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false);
        self.live.lock().unwrap().insert(id, (sender, resident));

        let summary = crate::power::clean_notification_text(summary);
        let body = crate::power::clean_notification_text(body);
        if summary.is_empty() && body.is_empty() {
            return id;
        }
        let app = match app_name.trim() {
            "" => "Sistema".to_string(),
            name => name.to_string(),
        };
        let desktop_entry = hints
            .get("desktop-entry")
            .and_then(|v| <&str>::try_from(v).ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string);
        (self.sink)(SystemEvent::Notification {
            app,
            summary,
            body,
            desktop_entry,
            urls: parse_urls(&hints),
            actions: pair_actions(&actions),
            server_id: Some(id),
            replaces,
        });
        id
    }

    async fn close_notification(
        &self,
        id: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        if self.live.lock().unwrap().remove(&id).is_some() {
            (self.sink)(SystemEvent::NotificationGone(id));
        }
        // Reason 3: closed by a call to CloseNotification.
        let _ = Self::notification_closed(&emitter, id, 3).await;
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["body", "body-markup", "actions"]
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

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, key: &str) -> zbus::Result<()>;
}

/// Serves the fallback while the name is free; yields it if Plasma asks for it later.
/// Runs the action commands and drops the actions of apps that leave the bus.
pub async fn serve_if_missing(sink: EventSink, mut rx: mpsc::UnboundedReceiver<NotifyCmd>) {
    let live = Live::default();
    let server = Server {
        last_id: AtomicU32::new(0),
        sink: sink.clone(),
        live: live.clone(),
    };
    let conn = match zbus::connection::Builder::session().and_then(|b| b.serve_at(PATH, server)) {
        Ok(b) => match b.build().await {
            Ok(c) => c,
            Err(err) => return warn!("cannot serve {NAME}: {err}"),
        },
        Err(err) => return warn!("cannot serve {NAME}: {err}"),
    };
    let Ok(dbus) = DBusProxy::new(&conn).await else {
        return;
    };
    let (Ok(mut lost), Ok(mut owners)) = (
        dbus.receive_name_lost().await,
        dbus.receive_name_owner_changed().await,
    ) else {
        return;
    };
    let flags = RequestNameFlags::AllowReplacement | RequestNameFlags::DoNotQueue;
    match dbus
        .request_name(NAME.try_into().expect("valid name"), flags)
        .await
    {
        Ok(RequestNameReply::PrimaryOwner) => {}
        Ok(_) => return, // Plasma (or another daemon) owns it: monitor mode is enough.
        Err(err) => return warn!("cannot request {NAME}: {err}"),
    }
    info!("no notification server on the bus: serving isle's own");
    SERVING.store(true, Ordering::SeqCst);
    let Ok(emitter) = SignalEmitter::new(&conn, PATH) else {
        SERVING.store(false, Ordering::SeqCst);
        return;
    };

    loop {
        tokio::select! {
            Some(cmd) = rx.recv() => match cmd {
                NotifyCmd::Invoke { server_id, key } => {
                    let _ = Server::action_invoked(&emitter, server_id, &key).await;
                    let resident = live
                        .lock()
                        .unwrap()
                        .get(&server_id)
                        .is_some_and(|(_, resident)| *resident);
                    if !resident {
                        live.lock().unwrap().remove(&server_id);
                        // Reason 2: dismissed by the user.
                        let _ = Server::notification_closed(&emitter, server_id, 2).await;
                        sink(SystemEvent::NotificationGone(server_id));
                    }
                }
            },
            Some(signal) = lost.next() => {
                if signal.args().is_ok_and(|a| a.name() == NAME) {
                    info!("{NAME} taken over by another server: back to monitor mode");
                    break;
                }
            }
            Some(signal) = owners.next() => {
                let Ok(args) = signal.args() else { continue };
                if args.new_owner().is_some() {
                    continue;
                }
                let name = args.name().to_string();
                let gone: Vec<u32> = {
                    let mut live = live.lock().unwrap();
                    let ids: Vec<u32> = live
                        .iter()
                        .filter(|(_, (sender, _))| *sender == name)
                        .map(|(id, _)| *id)
                        .collect();
                    for id in &ids {
                        live.remove(id);
                    }
                    ids
                };
                for id in gone {
                    sink(SystemEvent::NotificationGone(id));
                }
            }
            else => break,
        }
    }
    SERVING.store(false, Ordering::SeqCst);
    // Keep the connection alive (name yielded) so pending replies still reach apps.
    let _keep = conn;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::SystemEvent;
    use futures_util::StreamExt;
    use std::sync::{Arc, Mutex};
    use zbus::Connection;
    use zbus::zvariant::Value;

    #[test]
    fn pairs_flat_actions() {
        let flat = ["default", "Abrir", "annotate", "Anotar", "huérfana"].map(String::from);
        assert_eq!(
            pair_actions(&flat),
            vec![
                ("default".to_string(), "Abrir".to_string()),
                ("annotate".to_string(), "Anotar".to_string())
            ]
        );
    }

    #[test]
    fn parses_only_file_urls() {
        let mut hints = HashMap::new();
        hints.insert(
            "x-kde-urls".to_string(),
            OwnedValue::try_from(Value::from(vec!["file:///a.png", "https://x"])).unwrap(),
        );
        assert_eq!(parse_urls(&hints), vec!["file:///a.png".to_string()]);
        assert!(parse_urls(&HashMap::new()).is_empty());
    }

    #[test]
    fn monitor_skips_notify_only_while_serving() {
        SERVING.store(false, Ordering::SeqCst);
        assert!(monitor_should_report());
        SERVING.store(true, Ordering::SeqCst);
        assert!(!monitor_should_report());
        SERVING.store(false, Ordering::SeqCst);
    }

    type Notified = Arc<Mutex<Vec<SystemEvent>>>;

    async fn start() -> (Notified, NotifyController, Connection) {
        let seen: Notified = Arc::default();
        let seen_c = seen.clone();
        let sink: EventSink = Arc::new(move |e| seen_c.lock().unwrap().push(e));
        let (ctrl, rx) = NotifyController::new();
        tokio::spawn(serve_if_missing(sink, rx));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        (seen, ctrl, Connection::session().await.unwrap())
    }

    async fn notify(app: &Connection, replaces: u32, actions: &[&str]) -> u32 {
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
                actions.to_vec(),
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

    /// Needs a session bus with no notification server: `dbus-run-session -- cargo test
    /// -p isle-integrations notify_server -- --ignored --test-threads=1`.
    #[tokio::test]
    #[ignore = "needs a private session bus"]
    async fn replaces_id_keeps_id() {
        let (seen, _ctrl, app) = start().await;
        let first = notify(&app, 0, &[]).await;
        assert_eq!(notify(&app, 0, &[]).await, first + 1);
        assert_eq!(notify(&app, first, &[]).await, first);
        let events = seen.lock().unwrap();
        assert!(matches!(
            events.last(),
            Some(SystemEvent::Notification { replaces: true, server_id: Some(id), .. }) if *id == first
        ));
    }

    #[tokio::test]
    #[ignore = "needs a private session bus"]
    async fn invoke_emits_action_and_closed() {
        let (seen, ctrl, app) = start().await;
        let proxy = zbus::Proxy::new(&app, NAME, PATH, NAME).await.unwrap();
        let mut invoked = proxy.receive_signal("ActionInvoked").await.unwrap();
        let mut closed = proxy.receive_signal("NotificationClosed").await.unwrap();
        let id = notify(&app, 0, &["annotate", "Anotar"]).await;
        assert!(matches!(
            seen.lock().unwrap().last(),
            Some(SystemEvent::Notification { actions, server_id: Some(sid), .. })
                if *sid == id && actions == &vec![("annotate".to_string(), "Anotar".to_string())]
        ));
        ctrl.invoke(id, "annotate".to_string());
        let msg = invoked.next().await.unwrap();
        assert_eq!(
            msg.body().deserialize::<(u32, String)>().unwrap(),
            (id, "annotate".to_string())
        );
        let msg = closed.next().await.unwrap();
        assert_eq!(msg.body().deserialize::<(u32, u32)>().unwrap(), (id, 2));
    }
}
