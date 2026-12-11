//! Fallback `org.kde.StatusNotifierWatcher`, served only when nobody else owns the name
//! (normally kded6 does). Without a watcher, apps have nowhere to register tray icons.

use futures_util::StreamExt;
use std::sync::{Arc, Mutex};
use tracing::{info, warn};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, MatchRule, MessageStream, interface, message::Header};

pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";

#[derive(Default, Clone)]
struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
    hosts: Arc<Mutex<Vec<String>>>,
}

/// KDE's registration id: `<bus name><object path>`. Apps pass either their bus name
/// (path defaults to /StatusNotifierItem) or just an object path on the sender's name.
fn item_id(service: &str, sender: &str) -> String {
    if service.starts_with('/') {
        format!("{sender}{service}")
    } else {
        format!("{service}/StatusNotifierItem")
    }
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let id = item_id(service, &sender);
        let added = {
            let mut items = self.items.lock().unwrap();
            if items.contains(&id) {
                false
            } else {
                items.push(id.clone());
                true
            }
        };
        if added {
            let _ = Self::status_notifier_item_registered(&emitter, &id).await;
            let _ = self
                .registered_status_notifier_items_changed(&emitter)
                .await;
        }
    }

    async fn register_status_notifier_host(
        &self,
        service: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        self.hosts.lock().unwrap().push(service.to_string());
        let _ = Self::status_notifier_host_registered(&emitter).await;
        let _ = self
            .is_status_notifier_host_registered_changed(&emitter)
            .await;
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        !self.hosts.lock().unwrap().is_empty()
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Serves the watcher if the name is free. Returns once it is unneeded or gone; while
/// serving it drops items (and hosts) whose bus name disappears.
pub async fn serve_if_missing() {
    let Ok(probe) = Connection::session().await else {
        return;
    };
    let dbus = zbus::fdo::DBusProxy::new(&probe).await;
    let Ok(dbus) = dbus else { return };
    if dbus
        .name_has_owner(WATCHER.try_into().expect("valid name"))
        .await
        .unwrap_or(true)
    {
        return;
    }
    let watcher = Watcher::default();
    let conn = match zbus::connection::Builder::session()
        .and_then(|b| b.serve_at(WATCHER_PATH, watcher.clone()))
        .and_then(|b| b.name(WATCHER))
    {
        Ok(b) => match b.build().await {
            Ok(c) => c,
            Err(err) => {
                warn!("cannot serve {WATCHER}: {err}");
                return;
            }
        },
        Err(err) => {
            warn!("cannot serve {WATCHER}: {err}");
            return;
        }
    };
    info!("no StatusNotifierWatcher on the bus: serving isle's own");

    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .and_then(|b| b.interface("org.freedesktop.DBus"))
        .and_then(|b| b.member("NameOwnerChanged"))
        .map(|b| b.build());
    let Ok(rule) = rule else { return };
    let Ok(mut stream) = MessageStream::for_match_rule(rule, &conn, Some(64)).await else {
        return;
    };
    let Ok(emitter) = SignalEmitter::new(&conn, WATCHER_PATH) else {
        return;
    };
    while let Some(Ok(msg)) = stream.next().await {
        let Ok((name, _old, new)) = msg.body().deserialize::<(String, String, String)>() else {
            continue;
        };
        if !new.is_empty() {
            continue;
        }
        let gone: Vec<String> = {
            let mut items = watcher.items.lock().unwrap();
            let (gone, kept) = items.drain(..).partition(|id: &String| {
                id.strip_prefix(&name).is_some_and(|r| r.starts_with('/'))
            });
            *items = kept;
            gone
        };
        watcher.hosts.lock().unwrap().retain(|h| *h != name);
        for id in &gone {
            let _ = Watcher::status_notifier_item_unregistered(&emitter, id).await;
        }
        if !gone.is_empty() {
            let _ = watcher
                .registered_status_notifier_items_changed(&emitter)
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_kde_style_item_ids() {
        assert_eq!(
            item_id("org.kde.StatusNotifierItem-12-1", ":1.5"),
            "org.kde.StatusNotifierItem-12-1/StatusNotifierItem"
        );
        assert_eq!(
            item_id("/org/ayatana/NotificationItem/nm", ":1.5"),
            ":1.5/org/ayatana/NotificationItem/nm"
        );
    }

    /// Needs a session bus with no watcher: `dbus-run-session -- cargo test -p
    /// isle-integrations sn_watcher -- --ignored`.
    #[tokio::test]
    #[ignore = "needs a private session bus"]
    async fn registers_and_drops_items() {
        tokio::spawn(serve_if_missing());
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let app = Connection::session().await.unwrap();
        app.call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some(WATCHER),
            "RegisterStatusNotifierItem",
            &("/StatusNotifierItem",),
        )
        .await
        .unwrap();
        let reader = Connection::session().await.unwrap();
        let props = zbus::fdo::PropertiesProxy::builder(&reader)
            .destination(WATCHER)
            .unwrap()
            .path(WATCHER_PATH)
            .unwrap()
            .build()
            .await
            .unwrap();
        let items = || async {
            let v = props
                .get(WATCHER.try_into().unwrap(), "RegisteredStatusNotifierItems")
                .await
                .unwrap();
            Vec::<String>::try_from(v).unwrap()
        };
        let id = format!("{}/StatusNotifierItem", app.unique_name().unwrap());
        assert_eq!(items().await, vec![id]);
        drop(app);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(items().await.is_empty());
    }
}
