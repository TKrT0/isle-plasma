//! StatusNotifierHost (Phase 8.3): lists the apps' tray icons through KDE's
//! `org.kde.StatusNotifierWatcher` (served by kded6, so it outlives the Plasma panel),
//! follows their icon/status changes and runs their dbusmenu menus.
//!
//! Event-driven: woken only by tray signals or by a user action.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use isle_core::{
    MenuNode, MenuToggle, TrayAction, TrayIcon, TrayItem, TrayStatus, tray::strip_mnemonic,
};
use std::collections::HashMap;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream, message::Type as MessageType};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
/// Every app that asks Plasma for the screen goes through it.
const PORTAL_ID: &str = "xdg-desktop-portal-kde";
/// Largest pixmap kept per icon (the pill draws them at 16 px × scale).
const MAX_ICON_PX: i32 = 64;

#[derive(Clone)]
pub struct TrayController {
    tx: mpsc::UnboundedSender<TrayAction>,
}

impl TrayController {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<TrayAction>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn send(&self, action: TrayAction) {
        let _ = self.tx.send(action);
    }
}

struct Entry {
    service: String,
    path: String,
    /// Unique bus name, to match the item's signals.
    owner: String,
    item: TrayItem,
    menu_path: Option<String>,
}

struct Host {
    conn: Connection,
    sink: EventSink,
    /// Registration order is the display order.
    entries: Vec<Entry>,
    /// Item whose menu is open, to refresh it when the app changes it.
    open_menu: Option<String>,
}

pub async fn run_tray(sink: EventSink, mut rx: mpsc::UnboundedReceiver<TrayAction>) {
    let conn = match Connection::session().await {
        Ok(c) => c,
        Err(err) => {
            warn!("session D-Bus unavailable for the tray: {err}");
            return;
        }
    };
    // Without kded6 nobody serves the watcher: serve our own so apps can still register.
    tokio::spawn(crate::sn_watcher::serve_if_missing());
    let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    // Plain RequestName: zbus's `request_name` would set up an object server, which spins
    // up a multi-threaded runtime we do not need (the host serves no methods).
    let owned = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "RequestName",
            &(host_name.as_str(), 4u32),
        )
        .await;
    if let Err(err) = owned {
        warn!("cannot own {host_name}: {err}");
    }

    let mut streams = Vec::new();
    for rule in [
        rule(Some(WATCHER), WATCHER, None),
        rule(None, ITEM_IFACE, None),
        rule(None, MENU_IFACE, Some("LayoutUpdated")),
        rule(None, MENU_IFACE, Some("ItemsPropertiesUpdated")),
        owner_rule(WATCHER),
    ] {
        match rule {
            Ok(r) => match MessageStream::for_match_rule(r, &conn, Some(64)).await {
                Ok(s) => streams.push(s),
                Err(err) => warn!("tray subscription failed: {err}"),
            },
            Err(err) => warn!("bad tray match rule: {err}"),
        }
    }
    let mut signals = futures_util::stream::select_all(streams);

    let mut host = Host {
        conn,
        sink,
        entries: Vec::new(),
        open_menu: None,
    };
    host.register(&host_name).await;

    loop {
        tokio::select! {
            msg = signals.next() => {
                let Some(Ok(msg)) = msg else { return };
                host.on_signal(&msg, &host_name).await;
            }
            action = rx.recv() => {
                let Some(action) = action else { return };
                host.on_action(action).await;
            }
        }
    }
}

impl Host {
    /// Registers with the watcher and loads every item it already knows.
    async fn register(&mut self, host_name: &str) {
        let registered = self
            .conn
            .call_method(
                Some(WATCHER),
                WATCHER_PATH,
                Some(WATCHER),
                "RegisterStatusNotifierHost",
                &(host_name,),
            )
            .await;
        if let Err(err) = registered {
            warn!("no StatusNotifierWatcher ({err}); tray icons unavailable until it starts");
            self.entries.clear();
            self.publish();
            return;
        }
        let items = get_prop::<Vec<String>>(
            &self.conn,
            WATCHER,
            WATCHER_PATH,
            WATCHER,
            "RegisteredStatusNotifierItems",
        )
        .await
        .unwrap_or_default();
        info!(count = items.len(), "registered as StatusNotifierHost");
        self.entries.clear();
        for item in items {
            self.add(&item).await;
        }
        self.publish();
    }

    async fn add(&mut self, registered: &str) {
        let (service, path) = split_item(registered);
        let key = format!("{service}{path}");
        if self.entries.iter().any(|e| e.item.key == key) {
            return;
        }
        let owner = if service.starts_with(':') {
            service.clone()
        } else {
            self.conn
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "GetNameOwner",
                    &(service.as_str(),),
                )
                .await
                .ok()
                .and_then(|r| r.body().deserialize::<String>().ok())
                .unwrap_or_default()
        };
        let Some((item, menu_path)) = read_item(&self.conn, &service, &path, key).await else {
            debug!(registered, "tray item vanished before it could be read");
            return;
        };
        self.entries.push(Entry {
            service,
            path,
            owner,
            item,
            menu_path,
        });
    }

    fn publish(&self) {
        (self.sink)(SystemEvent::Tray(
            self.entries.iter().map(|e| e.item.clone()).collect(),
        ));
    }

    async fn on_signal(&mut self, msg: &zbus::Message, host_name: &str) {
        let header = msg.header();
        let member = header.member().map(|m| m.to_string()).unwrap_or_default();
        let iface = header
            .interface()
            .map(|i| i.to_string())
            .unwrap_or_default();
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let path = header.path().map(|p| p.to_string()).unwrap_or_default();
        match (iface.as_str(), member.as_str()) {
            (WATCHER, "StatusNotifierItemRegistered") => {
                if let Ok(item) = msg.body().deserialize::<String>() {
                    self.add(&item).await;
                    self.publish();
                }
            }
            (WATCHER, "StatusNotifierItemUnregistered") => {
                if let Ok(item) = msg.body().deserialize::<String>() {
                    let (service, path) = split_item(&item);
                    let key = format!("{service}{path}");
                    self.entries.retain(|e| {
                        e.item.key != key
                            && !(e.service == service
                                && path == "/StatusNotifierItem"
                                && e.owner == service)
                    });
                    if self.open_menu.as_deref() == Some(key.as_str()) {
                        self.open_menu = None;
                        (self.sink)(SystemEvent::TrayMenu { key, menu: None });
                    }
                    self.publish();
                }
            }
            ("org.freedesktop.DBus", "NameOwnerChanged") => {
                // The watcher (kded6) restarted: register again.
                if let Ok((_, _, new_owner)) = msg.body().deserialize::<(String, String, String)>()
                    && !new_owner.is_empty()
                {
                    self.register(host_name).await;
                }
            }
            (ITEM_IFACE, _) => {
                let Some(i) = self
                    .entries
                    .iter()
                    .position(|e| e.owner == sender && e.path == path)
                else {
                    return;
                };
                let (service, item_path, key) = {
                    let e = &self.entries[i];
                    (e.service.clone(), e.path.clone(), e.item.key.clone())
                };
                if let Some((item, menu_path)) =
                    read_item(&self.conn, &service, &item_path, key).await
                    && item != self.entries[i].item
                {
                    let attention = item.status == TrayStatus::NeedsAttention
                        && self.entries[i].item.status != TrayStatus::NeedsAttention;
                    self.entries[i].item = item.clone();
                    self.entries[i].menu_path = menu_path;
                    self.publish();
                    if attention {
                        (self.sink)(SystemEvent::TrayAttention(item.title.clone()));
                    }
                }
            }
            (MENU_IFACE, _) => {
                let Some(key) = self.open_menu.clone() else {
                    return;
                };
                let matches = self.entries.iter().any(|e| {
                    e.item.key == key
                        && e.owner == sender
                        && e.menu_path.as_deref() == Some(path.as_str())
                });
                if matches {
                    self.send_menu(&key).await;
                }
            }
            _ => {}
        }
    }

    async fn on_action(&mut self, action: TrayAction) {
        match action {
            TrayAction::Activate { key, x, y } => {
                let Some((service, path)) = self.target(&key) else {
                    return;
                };
                let res = self
                    .conn
                    .call_method(
                        Some(service.as_str()),
                        path.as_str(),
                        Some(ITEM_IFACE),
                        "Activate",
                        &(x, y),
                    )
                    .await;
                if let Err(err) = res {
                    // Many Ayatana-style items only implement the menu.
                    debug!(%key, "Activate failed ({err}); opening the menu instead");
                    self.open(&key, x, y).await;
                }
            }
            TrayAction::SecondaryActivate { key, x, y } => {
                if let Some((service, path)) = self.target(&key) {
                    let _ = self
                        .conn
                        .call_method(
                            Some(service.as_str()),
                            path.as_str(),
                            Some(ITEM_IFACE),
                            "SecondaryActivate",
                            &(x, y),
                        )
                        .await;
                }
            }
            TrayAction::Scroll { key, delta } => {
                if let Some((service, path)) = self.target(&key) {
                    let _ = self
                        .conn
                        .call_method(
                            Some(service.as_str()),
                            path.as_str(),
                            Some(ITEM_IFACE),
                            "Scroll",
                            &(delta, "vertical"),
                        )
                        .await;
                }
            }
            TrayAction::OpenMenu { key, x, y } => self.open(&key, x, y).await,
            TrayAction::MenuClicked { key, id } => {
                self.click(&key, id).await;
                self.open_menu = None;
            }
            TrayAction::MenuAboutToShow { key, id } => {
                if let Some((service, menu)) = self.menu_target(&key) {
                    let update = self
                        .conn
                        .call_method(
                            Some(service.as_str()),
                            menu.as_str(),
                            Some(MENU_IFACE),
                            "AboutToShow",
                            &(id,),
                        )
                        .await
                        .ok()
                        .and_then(|r| r.body().deserialize::<bool>().ok())
                        .unwrap_or(false);
                    if update {
                        self.send_menu(&key).await;
                    }
                }
            }
            TrayAction::MenuClosed => self.open_menu = None,
            TrayAction::Stop { key } => match self.layout(&key).await.as_ref().and_then(only_entry)
            {
                Some(id) => self.click(&key, id).await,
                None => self.open(&key, 0, 0).await,
            },
        }
    }

    async fn open(&mut self, key: &str, x: i32, y: i32) {
        if self.menu_target(key).is_some() {
            if let Some((service, menu)) = self.menu_target(key) {
                let _ = self
                    .conn
                    .call_method(
                        Some(service.as_str()),
                        menu.as_str(),
                        Some(MENU_IFACE),
                        "AboutToShow",
                        &(0i32,),
                    )
                    .await;
            }
            self.open_menu = Some(key.to_string());
            self.send_menu(key).await;
        } else if let Some((service, path)) = self.target(key) {
            // No dbusmenu: let the app show its own menu.
            let _ = self
                .conn
                .call_method(
                    Some(service.as_str()),
                    path.as_str(),
                    Some(ITEM_IFACE),
                    "ContextMenu",
                    &(x, y),
                )
                .await;
        }
    }

    async fn click(&self, key: &str, id: i32) {
        let Some((service, menu)) = self.menu_target(key) else {
            return;
        };
        let res = self
            .conn
            .call_method(
                Some(service.as_str()),
                menu.as_str(),
                Some(MENU_IFACE),
                "Event",
                &(id, "clicked", Value::I32(0), 0u32),
            )
            .await;
        if let Err(err) = res {
            warn!(%key, id, "tray menu click failed: {err}");
        }
    }

    async fn layout(&self, key: &str) -> Option<MenuNode> {
        let (service, menu) = self.menu_target(key)?;
        let layout = self
            .conn
            .call_method(
                Some(service.as_str()),
                menu.as_str(),
                Some(MENU_IFACE),
                "GetLayout",
                &(0i32, -1i32, Vec::<String>::new()),
            )
            .await;
        match layout {
            Ok(reply) => reply
                .body()
                .deserialize::<(u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>))>()
                .ok()
                .map(|(_, (id, props, children))| {
                    node_from_parts(
                        id,
                        &props,
                        children.iter().filter_map(|c| parse_node(c)).collect(),
                    )
                }),
            Err(err) => {
                warn!(%key, "tray menu unavailable: {err}");
                None
            }
        }
    }

    async fn send_menu(&mut self, key: &str) {
        if self.menu_target(key).is_none() {
            return;
        }
        let root = self.layout(key).await;
        if root.is_none() {
            self.open_menu = None;
        }
        (self.sink)(SystemEvent::TrayMenu {
            key: key.to_string(),
            menu: root,
        });
    }

    fn target(&self, key: &str) -> Option<(String, String)> {
        self.entries
            .iter()
            .find(|e| e.item.key == key)
            .map(|e| (e.service.clone(), e.path.clone()))
    }

    fn menu_target(&self, key: &str) -> Option<(String, String)> {
        self.entries
            .iter()
            .find(|e| e.item.key == key)
            .and_then(|e| e.menu_path.clone().map(|m| (e.service.clone(), m)))
    }
}

/// `service/path` or a bare service (default path `/StatusNotifierItem`).
fn split_item(registered: &str) -> (String, String) {
    match registered.find('/') {
        Some(i) => (registered[..i].to_string(), registered[i..].to_string()),
        None => (registered.to_string(), "/StatusNotifierItem".to_string()),
    }
}

/// "Sharing contents to Firefox", or the plain title when the portal does not know the app
/// and leaves the sentence unfinished ("Sharing contents to ").
fn sharing_label(tip: Option<String>, title: &str) -> String {
    tip.filter(|t| !t.is_empty() && !t.ends_with(char::is_whitespace))
        .unwrap_or_else(|| title.to_string())
}

/// The entry to press when the menu offers just one thing.
fn only_entry(root: &MenuNode) -> Option<i32> {
    let mut entries = root
        .children
        .iter()
        .filter(|c| c.enabled && c.visible && !c.separator);
    let first = entries.next().filter(|c| !c.is_submenu())?;
    entries.next().is_none().then_some(first.id)
}

async fn read_item(
    conn: &Connection,
    service: &str,
    path: &str,
    key: String,
) -> Option<(TrayItem, Option<String>)> {
    // Property by property rather than GetAll: apps often publish every pixmap size
    // (up to 512 px) next to an icon name, and those would only be fetched to be dropped.
    let get_str = |name: &'static str| async move {
        get_prop::<String>(conn, service, path, ITEM_IFACE, name)
            .await
            .unwrap_or_default()
    };
    // `Id` is mandatory: if it cannot be read the item is gone.
    let id = get_prop::<String>(conn, service, path, ITEM_IFACE, "Id").await?;
    let title = get_str("Title").await;
    let status = TrayStatus::from_dbus(&get_str("Status").await);
    let theme_path = get_str("IconThemePath").await;
    let icon = named_or_pixmap(
        conn,
        service,
        path,
        get_str("IconName").await,
        "IconPixmap",
        &theme_path,
    )
    .await;
    let attention_icon = if status == TrayStatus::NeedsAttention {
        named_or_pixmap(
            conn,
            service,
            path,
            get_str("AttentionIconName").await,
            "AttentionIconPixmap",
            &theme_path,
        )
        .await
    } else {
        TrayIcon::None
    };
    let recording = matches!(&icon, TrayIcon::Named { name, .. } if name == "media-record");
    // By id: the portal registers it from a bus connection other than its own.
    let sharing = if recording && id == PORTAL_ID {
        type ToolTip = (String, Vec<(i32, i32, Vec<u8>)>, String, String);
        let tip = get_prop::<ToolTip>(conn, service, path, ITEM_IFACE, "ToolTip").await;
        Some(sharing_label(tip.map(|t| t.3), &title))
    } else {
        None
    };
    let menu_path =
        get_prop::<zbus::zvariant::OwnedObjectPath>(conn, service, path, ITEM_IFACE, "Menu")
            .await
            .map(|p| p.to_string())
            .filter(|p| p != "/" && !p.is_empty());
    let item_is_menu = get_prop::<bool>(conn, service, path, ITEM_IFACE, "ItemIsMenu")
        .await
        .unwrap_or(false);
    Some((
        TrayItem {
            key,
            title: if title.is_empty() { id.clone() } else { title },
            id,
            status,
            icon,
            attention_icon,
            has_menu: menu_path.is_some(),
            item_is_menu,
            sharing,
        },
        menu_path,
    ))
}

async fn named_or_pixmap(
    conn: &Connection,
    service: &str,
    path: &str,
    name: String,
    pixmap_prop: &str,
    theme_path: &str,
) -> TrayIcon {
    if !name.is_empty() {
        return TrayIcon::Named {
            name,
            theme_path: theme_path.to_string(),
        };
    }
    get_prop::<Vec<(i32, i32, Vec<u8>)>>(conn, service, path, ITEM_IFACE, pixmap_prop)
        .await
        .and_then(pick_pixmap)
        .unwrap_or(TrayIcon::None)
}

/// Largest pixmap up to `MAX_ICON_PX`, converted from ARGB32 (network order) to RGBA.
fn pick_pixmap(mut pixmaps: Vec<(i32, i32, Vec<u8>)>) -> Option<TrayIcon> {
    pixmaps.retain(|(w, h, data)| *w > 0 && *h > 0 && data.len() == (*w * *h * 4) as usize);
    pixmaps.sort_by_key(|(w, _, _)| *w);
    let (w, h, data) = pixmaps
        .iter()
        .rev()
        .find(|(w, _, _)| *w <= MAX_ICON_PX)
        .or_else(|| pixmaps.first())?
        .clone();
    let mut rgba = Vec::with_capacity(data.len());
    for px in data.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[px[1], px[2], px[3], px[0]]);
    }
    Some(TrayIcon::Pixmap {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

/// One dbusmenu layout node: `(id, properties, children)`.
fn parse_node(value: &Value) -> Option<MenuNode> {
    let mut value = value;
    while let Value::Value(inner) = value {
        value = inner.as_ref();
    }
    let Value::Structure(s) = value else {
        return None;
    };
    let fields = s.fields();
    let id = match fields.first()? {
        Value::I32(id) => *id,
        _ => return None,
    };
    let props: HashMap<String, OwnedValue> = fields
        .get(1)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| HashMap::<String, OwnedValue>::try_from(v).ok())
        .unwrap_or_default();
    let children = match fields.get(2) {
        Some(Value::Array(arr)) => arr.iter().filter_map(parse_node).collect(),
        _ => Vec::new(),
    };
    Some(node_from_parts(id, &props, children))
}

fn node_from_parts(
    id: i32,
    props: &HashMap<String, OwnedValue>,
    children: Vec<MenuNode>,
) -> MenuNode {
    let toggle_on = prop::<i32>(props, "toggle-state").unwrap_or(0) == 1;
    let toggle = match prop::<String>(props, "toggle-type").as_deref() {
        Some("checkmark") => MenuToggle::Check(toggle_on),
        Some("radio") => MenuToggle::Radio(toggle_on),
        _ => MenuToggle::None,
    };
    MenuNode {
        id,
        label: strip_mnemonic(&prop::<String>(props, "label").unwrap_or_default()),
        enabled: prop::<bool>(props, "enabled").unwrap_or(true),
        visible: prop::<bool>(props, "visible").unwrap_or(true),
        separator: prop::<String>(props, "type").as_deref() == Some("separator"),
        toggle,
        children,
    }
}

fn rule(
    sender: Option<&'static str>,
    iface: &'static str,
    member: Option<&'static str>,
) -> zbus::Result<MatchRule<'static>> {
    let mut b = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(iface)?;
    if let Some(sender) = sender {
        b = b.sender(sender)?;
    }
    if let Some(member) = member {
        b = b.member(member)?;
    }
    Ok(b.build())
}

fn owner_rule(name: &'static str) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, name)?
        .build())
}

fn prop<T: TryFrom<OwnedValue>>(props: &HashMap<String, OwnedValue>, name: &str) -> Option<T> {
    props
        .get(name)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| T::try_from(v).ok())
}

async fn get_prop<T: TryFrom<OwnedValue>>(
    conn: &Connection,
    service: &str,
    path: &str,
    iface: &str,
    name: &str,
) -> Option<T> {
    let reply = conn
        .call_method(
            Some(service),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(iface, name),
        )
        .await
        .ok()?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    T::try_from(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_who_sees_the_screen_when_known() {
        let label = |tip: &str| sharing_label(Some(tip.into()), "Compartiendo la pantalla");
        assert_eq!(
            label("Compartiendo contenido con OBS Studio"),
            "Compartiendo contenido con OBS Studio"
        );
        assert_eq!(
            label("Compartiendo contenido con "),
            "Compartiendo la pantalla"
        );
        assert_eq!(label(""), "Compartiendo la pantalla");
    }

    #[test]
    fn presses_only_an_unambiguous_entry() {
        let node = |id, separator, children| MenuNode {
            id,
            label: String::new(),
            enabled: true,
            visible: true,
            separator,
            toggle: MenuToggle::None,
            children,
        };
        let end = || node(3, false, vec![]);
        assert_eq!(only_entry(&node(0, false, vec![end()])), Some(3));
        let lines = vec![node(1, true, vec![]), end()];
        assert_eq!(only_entry(&node(0, false, lines)), Some(3));
        let two = vec![end(), node(4, false, vec![])];
        assert_eq!(only_entry(&node(0, false, two)), None);
        assert_eq!(only_entry(&node(0, false, vec![])), None);
    }

    #[test]
    fn splits_registered_item_names() {
        assert_eq!(
            split_item(":1.5/org/ayatana/NotificationItem/x"),
            (":1.5".into(), "/org/ayatana/NotificationItem/x".into())
        );
        assert_eq!(
            split_item("org.kde.StatusNotifierItem-1-1"),
            (
                "org.kde.StatusNotifierItem-1-1".into(),
                "/StatusNotifierItem".into()
            )
        );
    }

    #[test]
    fn converts_argb_pixmaps_and_picks_a_size() {
        let px = |w: i32| (w, w, [255u8, 10, 20, 30].repeat((w * w) as usize));
        let Some(TrayIcon::Pixmap { width, rgba, .. }) = pick_pixmap(vec![px(16), px(32), px(128)])
        else {
            panic!("no pixmap");
        };
        assert_eq!(width, 32);
        assert_eq!(&rgba[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn parses_a_menu_layout() {
        let child = Value::Structure(
            zbus::zvariant::StructureBuilder::new()
                .add_field(7i32)
                .add_field(HashMap::from([(
                    "label".to_string(),
                    Value::from("_Salir"),
                )]))
                .add_field(zbus::zvariant::Array::from(Vec::<Value>::new()))
                .build()
                .unwrap(),
        );
        let root = Value::Structure(
            zbus::zvariant::StructureBuilder::new()
                .add_field(0i32)
                .add_field(HashMap::<String, Value>::new())
                .add_field(zbus::zvariant::Array::from(vec![Value::Value(Box::new(
                    child,
                ))]))
                .build()
                .unwrap(),
        );
        let node = parse_node(&root).unwrap();
        assert_eq!(node.children.len(), 1);
        assert_eq!(node.children[0].label, "Salir");
        assert_eq!(node.children[0].id, 7);
    }
}
