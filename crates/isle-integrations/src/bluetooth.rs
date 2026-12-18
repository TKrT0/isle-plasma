//! BlueZ status for the Control tile and on-demand device discovery/management for the
//! Control → Bluetooth subview.
//!
//! Idle behaviour is strictly event-driven with zero scanning and zero polling: discovery
//! (`StartDiscovery`) runs only while the Bluetooth subview is open (for a bounded window)
//! and is stopped immediately when the subview closes.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use isle_core::{
    BluetoothDevice, BluetoothDeviceKind, BluetoothDeviceState, BluetoothList, BluetoothStatus,
};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::{debug, info, warn};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream, message::Type as MessageType};

const BLUEZ: &str = "org.bluez";
const ADAPTER_IFACE: &str = "org.bluez.Adapter1";
const DEVICE_IFACE: &str = "org.bluez.Device1";
const BATTERY_IFACE: &str = "org.bluez.Battery1";
const OBJ_MGR_IFACE: &str = "org.freedesktop.DBus.ObjectManager";

const SCAN_WINDOW: Duration = Duration::from_secs(12);
const REFRESH_DEBOUNCE: Duration = Duration::from_millis(200);

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Debug, Clone)]
pub enum BluetoothCommand {
    Watch(bool),
    Scan,
    Connect { path: String, paired: bool },
    Disconnect(String),
    Forget(String),
}

struct OpDone {
    path: String,
    error: Option<String>,
}

pub async fn watch_bluetooth(
    sink: EventSink,
    mut cmd_rx: mpsc::UnboundedReceiver<BluetoothCommand>,
) {
    let Ok(conn) = Connection::system().await else {
        return;
    };
    let mut streams = Vec::new();
    for rule in [
        properties_rule(BLUEZ, ADAPTER_IFACE),
        properties_rule(BLUEZ, DEVICE_IFACE),
        signal_rule(BLUEZ, OBJ_MGR_IFACE, "InterfacesAdded"),
        signal_rule(BLUEZ, OBJ_MGR_IFACE, "InterfacesRemoved"),
        owner_rule(BLUEZ),
    ] {
        match subscribe(&conn, rule).await {
            Some(s) => streams.push(s),
            None => return,
        }
    }
    let mut stream = futures_util::stream::select_all(streams);
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<OpDone>();
    info!("listening for BlueZ events");

    let mut last_status: Option<Option<BluetoothStatus>> = None;
    let mut watching_list = false;
    let mut last_list: Option<BluetoothList> = None;
    let mut we_started_discovery = false;
    let mut adapter_path: Option<OwnedObjectPath> = None;
    let mut connecting: HashSet<String> = HashSet::new();
    let mut refresh_deadline: Option<Instant> = None;
    let mut scan_deadline: Option<Instant> = None;

    refresh_status(&conn, &sink, &mut last_status, &mut adapter_path).await;

    loop {
        let refresh_sleep = async {
            match refresh_deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending().await,
            }
        };
        let scan_sleep = async {
            match scan_deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending().await,
            }
        };

        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else {
                    stop_our_discovery(&conn, &adapter_path, &mut we_started_discovery).await;
                    return;
                };
                match cmd {
                    BluetoothCommand::Watch(true) => {
                        if !watching_list {
                            watching_list = true;
                            let (list, adapter) = read_bluetooth_list(&conn, &connecting).await;
                            adapter_path = adapter;
                            let mut list = list;
                            if list.powered && !list.scanning
                                && let Some(ad) = &adapter_path
                                && start_discovery(&conn, ad.as_str()).await
                            {
                                we_started_discovery = true;
                                list.scanning = true;
                                scan_deadline = Some(Instant::now() + SCAN_WINDOW);
                            }
                            sink(SystemEvent::BluetoothList(list.clone()));
                            last_list = Some(list);
                        }
                    }
                    BluetoothCommand::Watch(false) => {
                        watching_list = false;
                        refresh_deadline = None;
                        scan_deadline = None;
                        last_list = None;
                        stop_our_discovery(&conn, &adapter_path, &mut we_started_discovery).await;
                    }
                    BluetoothCommand::Scan => {
                        if adapter_path.is_none() {
                            adapter_path = first_adapter(&conn).await;
                        }
                        if let Some(ad) = &adapter_path {
                            if start_discovery(&conn, ad.as_str()).await {
                                we_started_discovery = true;
                                scan_deadline = Some(Instant::now() + SCAN_WINDOW);
                            }
                            refresh_list(&conn, &sink, &connecting, &mut last_list, &mut adapter_path).await;
                        }
                    }
                    BluetoothCommand::Connect { path, paired } => {
                        connecting.insert(path.clone());
                        let c = conn.clone();
                        let tx = done_tx.clone();
                        tokio::spawn(async move {
                            let error = connect_device(&c, &path, paired).await.err();
                            let _ = tx.send(OpDone { path, error });
                        });
                        if watching_list {
                            refresh_deadline = Some(Instant::now() + Duration::from_millis(40));
                        }
                    }
                    BluetoothCommand::Disconnect(path) => {
                        let c = conn.clone();
                        let tx = done_tx.clone();
                        tokio::spawn(async move {
                            let error = disconnect_device(&c, &path).await.err();
                            let _ = tx.send(OpDone { path, error });
                        });
                    }
                    BluetoothCommand::Forget(path) => {
                        let ad = match &adapter_path {
                            Some(ad) => Some(ad.clone()),
                            None => first_adapter(&conn).await,
                        };
                        let c = conn.clone();
                        let tx = done_tx.clone();
                        tokio::spawn(async move {
                            let error = match ad {
                                Some(ad) => remove_device(&c, ad.as_str(), &path).await.err(),
                                None => Some("No hay adaptador Bluetooth".into()),
                            };
                            let _ = tx.send(OpDone { path, error });
                        });
                    }
                }
            }
            done = done_rx.recv() => {
                let Some(done) = done else { return };
                connecting.remove(&done.path);
                if let Some(msg) = done.error {
                    sink(SystemEvent::BluetoothError(msg));
                }
                refresh_status(&conn, &sink, &mut last_status, &mut adapter_path).await;
                if watching_list {
                    refresh_list(&conn, &sink, &connecting, &mut last_list, &mut adapter_path).await;
                }
            }
            msg = stream.next() => {
                let Some(Ok(msg)) = msg else { return };
                let prev_powered = last_status
                    .as_ref()
                    .and_then(|s| s.as_ref())
                    .is_some_and(|s| s.powered);
                if is_relevant(&msg, &["Powered", "Connected", "Alias"]) {
                    refresh_status(&conn, &sink, &mut last_status, &mut adapter_path).await;
                }
                if watching_list && is_relevant(&msg, &["Powered", "Discovering", "Connected", "Paired", "Trusted", "Alias"]) {
                    let now_powered = last_status
                        .as_ref()
                        .and_then(|s| s.as_ref())
                        .is_some_and(|s| s.powered);
                    if !prev_powered && now_powered {
                        if let Some(ad) = &adapter_path
                            && start_discovery(&conn, ad.as_str()).await
                        {
                            we_started_discovery = true;
                            scan_deadline = Some(Instant::now() + SCAN_WINDOW);
                        }
                    } else if !now_powered {
                        we_started_discovery = false;
                        scan_deadline = None;
                    }
                    refresh_deadline = Some(Instant::now() + REFRESH_DEBOUNCE);
                }
            }
            _ = refresh_sleep => {
                refresh_deadline = None;
                if watching_list {
                    refresh_list(&conn, &sink, &connecting, &mut last_list, &mut adapter_path).await;
                }
            }
            _ = scan_sleep => {
                scan_deadline = None;
                stop_our_discovery(&conn, &adapter_path, &mut we_started_discovery).await;
                if watching_list {
                    refresh_list(&conn, &sink, &connecting, &mut last_list, &mut adapter_path).await;
                }
            }
        }
    }
}

async fn refresh_status(
    conn: &Connection,
    sink: &EventSink,
    last: &mut Option<Option<BluetoothStatus>>,
    adapter_path: &mut Option<OwnedObjectPath>,
) {
    let (status, adapter) = read_bluetooth_status(conn).await;
    *adapter_path = adapter;
    if last.as_ref() != Some(&status) {
        debug!(?status, "bluetooth status");
        sink(SystemEvent::Bluetooth(status.clone()));
        *last = Some(status);
    }
}

async fn refresh_list(
    conn: &Connection,
    sink: &EventSink,
    connecting: &HashSet<String>,
    last: &mut Option<BluetoothList>,
    adapter_path: &mut Option<OwnedObjectPath>,
) {
    let (list, adapter) = read_bluetooth_list(conn, connecting).await;
    *adapter_path = adapter;
    if last.as_ref() != Some(&list) {
        sink(SystemEvent::BluetoothList(list.clone()));
        *last = Some(list);
    }
}

async fn managed_objects(conn: &Connection) -> Option<ManagedObjects> {
    let reply = conn
        .call_method(
            Some(BLUEZ),
            "/",
            Some(OBJ_MGR_IFACE),
            "GetManagedObjects",
            &(),
        )
        .await
        .ok()?;
    reply.body().deserialize().ok()
}

pub async fn first_adapter(conn: &Connection) -> Option<OwnedObjectPath> {
    let objects = managed_objects(conn).await?;
    let mut adapters: Vec<_> = objects
        .into_iter()
        .filter(|(_, ifaces)| ifaces.contains_key(ADAPTER_IFACE))
        .map(|(p, _)| p)
        .collect();
    adapters.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    adapters.into_iter().next()
}

async fn read_bluetooth_status(
    conn: &Connection,
) -> (Option<BluetoothStatus>, Option<OwnedObjectPath>) {
    let Some(objects) = managed_objects(conn).await else {
        return (None, None);
    };
    let mut adapter_path = None;
    let mut powered = None;
    let mut connected = Vec::new();
    let mut paths: Vec<_> = objects.keys().collect();
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    for path in paths {
        let ifaces = &objects[path];
        if let Some(adapter) = ifaces.get(ADAPTER_IFACE)
            && powered.is_none()
        {
            adapter_path = Some(path.clone());
            powered = Some(prop::<bool>(adapter, "Powered").unwrap_or(false));
        }
        if let Some(device) = ifaces.get(DEVICE_IFACE)
            && prop::<bool>(device, "Connected").unwrap_or(false)
        {
            connected.push(prop::<String>(device, "Alias").unwrap_or_default());
        }
    }
    let status = powered.map(|powered| BluetoothStatus { powered, connected });
    (status, adapter_path)
}

async fn read_bluetooth_list(
    conn: &Connection,
    connecting: &HashSet<String>,
) -> (BluetoothList, Option<OwnedObjectPath>) {
    let Some(objects) = managed_objects(conn).await else {
        return (BluetoothList::default(), None);
    };
    let mut paths: Vec<_> = objects.keys().collect();
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));

    let mut adapter_path: Option<OwnedObjectPath> = None;
    let mut powered = false;
    let mut scanning = false;
    for path in &paths {
        if let Some(adapter) = objects[*path].get(ADAPTER_IFACE) {
            adapter_path = Some((*path).clone());
            powered = prop::<bool>(adapter, "Powered").unwrap_or(false);
            scanning = prop::<bool>(adapter, "Discovering").unwrap_or(false);
            break;
        }
    }

    let mut devices = Vec::new();
    if powered && let Some(ad) = &adapter_path {
        let prefix = format!("{}/", ad.as_str());
        for path in paths {
            if !path.as_str().starts_with(&prefix) {
                continue;
            }
            let ifaces = &objects[path];
            let Some(dev) = ifaces.get(DEVICE_IFACE) else {
                continue;
            };
            let connected = prop::<bool>(dev, "Connected").unwrap_or(false);
            let paired = prop::<bool>(dev, "Paired").unwrap_or(false);
            let name_prop = prop::<String>(dev, "Name").unwrap_or_default();
            let alias = prop::<String>(dev, "Alias").unwrap_or_default();
            let address = prop::<String>(dev, "Address").unwrap_or_default();

            // Skip unnamed BLE beacons unless they are already paired or connected.
            if !paired && !connected && (name_prop.trim().is_empty() || looks_like_mac(&name_prop))
            {
                continue;
            }
            let name = if !alias.trim().is_empty() {
                alias
            } else if !name_prop.trim().is_empty() {
                name_prop
            } else {
                address
            };
            if name.trim().is_empty() {
                continue;
            }
            let icon = prop::<String>(dev, "Icon").unwrap_or_default();
            let battery = ifaces
                .get(BATTERY_IFACE)
                .and_then(|b| prop::<u8>(b, "Percentage"));
            let path_str = path.as_str().to_string();
            let state = if connected {
                BluetoothDeviceState::Connected
            } else if connecting.contains(&path_str) {
                BluetoothDeviceState::Connecting
            } else {
                BluetoothDeviceState::Idle
            };
            devices.push(BluetoothDevice {
                path: path_str,
                name,
                kind: classify_kind(&icon),
                paired,
                state,
                battery,
            });
        }
        sort_devices(&mut devices);
    }

    (
        BluetoothList {
            available: adapter_path.is_some(),
            powered,
            scanning,
            devices,
        },
        adapter_path,
    )
}

async fn start_discovery(conn: &Connection, adapter: &str) -> bool {
    match conn
        .call_method(
            Some(BLUEZ),
            adapter,
            Some(ADAPTER_IFACE),
            "StartDiscovery",
            &(),
        )
        .await
    {
        Ok(_) => true,
        Err(err) => {
            let s = err.to_string();
            if s.contains("InProgress") {
                true
            } else {
                debug!("BlueZ StartDiscovery failed: {err}");
                false
            }
        }
    }
}

async fn stop_our_discovery(
    conn: &Connection,
    adapter: &Option<OwnedObjectPath>,
    we_started: &mut bool,
) {
    if !std::mem::take(we_started) {
        return;
    }
    if let Some(ad) = adapter {
        let _ = conn
            .call_method(
                Some(BLUEZ),
                ad.as_str(),
                Some(ADAPTER_IFACE),
                "StopDiscovery",
                &(),
            )
            .await;
    }
}

async fn connect_device(conn: &Connection, path: &str, paired: bool) -> Result<(), String> {
    if !paired {
        if let Err(err) = conn
            .call_method(Some(BLUEZ), path, Some(DEVICE_IFACE), "Pair", &())
            .await
        {
            let msg = err.to_string();
            if !msg.contains("AlreadyExists") {
                warn!("BlueZ Pair failed for {path}: {err}");
                return Err(if msg.contains("Canceled") || msg.contains("Rejected") {
                    "Emparejamiento cancelado".into()
                } else {
                    "No se pudo emparejar".into()
                });
            }
        }
        // Mark newly paired device as trusted so future reconnections work smoothly.
        let _ = conn
            .call_method(
                Some(BLUEZ),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &(DEVICE_IFACE, "Trusted", Value::Bool(true)),
            )
            .await;
    }
    conn.call_method(Some(BLUEZ), path, Some(DEVICE_IFACE), "Connect", &())
        .await
        .map(|_| ())
        .map_err(|err| {
            warn!("BlueZ Connect failed for {path}: {err}");
            "No se pudo conectar".to_string()
        })
}

async fn disconnect_device(conn: &Connection, path: &str) -> Result<(), String> {
    conn.call_method(Some(BLUEZ), path, Some(DEVICE_IFACE), "Disconnect", &())
        .await
        .map(|_| ())
        .map_err(|err| {
            warn!("BlueZ Disconnect failed for {path}: {err}");
            "No se pudo desconectar".to_string()
        })
}

async fn remove_device(conn: &Connection, adapter: &str, path: &str) -> Result<(), String> {
    let obj = ObjectPath::try_from(path).map_err(|_| "Dispositivo no válido".to_string())?;
    conn.call_method(
        Some(BLUEZ),
        adapter,
        Some(ADAPTER_IFACE),
        "RemoveDevice",
        &(obj,),
    )
    .await
    .map(|_| ())
    .map_err(|err| {
        warn!("BlueZ RemoveDevice failed for {path}: {err}");
        "No se pudo olvidar".to_string()
    })
}

/// Maps BlueZ `Device1.Icon` to our device categories.
pub fn classify_kind(icon: &str) -> BluetoothDeviceKind {
    match icon {
        "audio-headset" | "audio-headphones" | "audio-card" | "audio-speakers" => {
            BluetoothDeviceKind::Audio
        }
        "input-mouse" => BluetoothDeviceKind::Mouse,
        "input-keyboard" => BluetoothDeviceKind::Keyboard,
        "input-gaming" => BluetoothDeviceKind::Gamepad,
        "phone" => BluetoothDeviceKind::Phone,
        s if s.contains("audio") || s.contains("head") => BluetoothDeviceKind::Audio,
        _ => BluetoothDeviceKind::Other,
    }
}

/// True when a string looks like a bare Bluetooth MAC address (`AA:BB:CC:DD:EE:FF` or `-`).
pub fn looks_like_mac(s: &str) -> bool {
    let bytes = s.trim().as_bytes();
    if bytes.len() != 17 {
        return false;
    }
    bytes.iter().enumerate().all(|(i, &b)| {
        if i % 3 == 2 {
            b == b':' || b == b'-'
        } else {
            b.is_ascii_hexdigit()
        }
    })
}

fn sort_devices(list: &mut [BluetoothDevice]) {
    list.sort_by(|a, b| {
        let rank = |s: BluetoothDeviceState| match s {
            BluetoothDeviceState::Connected => 0u8,
            BluetoothDeviceState::Connecting => 1,
            BluetoothDeviceState::Idle => 2,
        };
        rank(a.state)
            .cmp(&rank(b.state))
            .then_with(|| (!a.paired).cmp(&(!b.paired)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

fn is_relevant(msg: &zbus::Message, properties: &[&str]) -> bool {
    let member = msg.header().member().map(|m| m.to_string());
    if member.as_deref() != Some("PropertiesChanged") {
        return true;
    }
    let Ok((_, changed, invalidated)) =
        msg.body()
            .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
    else {
        return true;
    };
    changed.keys().any(|k| properties.contains(&k.as_str()))
        || invalidated.iter().any(|k| properties.contains(&k.as_str()))
}

fn properties_rule(sender: &str, iface: &str) -> Option<MatchRule<'static>> {
    MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(sender)
        .ok()?
        .interface("org.freedesktop.DBus.Properties")
        .ok()?
        .member("PropertiesChanged")
        .ok()?
        .arg(0, iface)
        .ok()
        .map(|b| b.build().to_owned())
}

fn signal_rule(sender: &str, iface: &str, member: &str) -> Option<MatchRule<'static>> {
    MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(sender)
        .ok()?
        .interface(iface)
        .ok()?
        .member(member)
        .ok()
        .map(|b| b.build().to_owned())
}

fn owner_rule(name: &str) -> Option<MatchRule<'static>> {
    MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")
        .ok()?
        .interface("org.freedesktop.DBus")
        .ok()?
        .member("NameOwnerChanged")
        .ok()?
        .arg(0, name)
        .ok()
        .map(|b| b.build().to_owned())
}

async fn subscribe(conn: &Connection, rule: Option<MatchRule<'static>>) -> Option<MessageStream> {
    MessageStream::for_match_rule(rule?, conn, Some(32))
        .await
        .ok()
}

fn prop<T>(map: &HashMap<String, OwnedValue>, key: &str) -> Option<T>
where
    T: TryFrom<OwnedValue>,
{
    T::try_from(map.get(key)?.try_clone().ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_device_icons_and_filters_macs() {
        assert_eq!(
            classify_kind("audio-headphones"),
            BluetoothDeviceKind::Audio
        );
        assert_eq!(classify_kind("input-mouse"), BluetoothDeviceKind::Mouse);
        assert_eq!(
            classify_kind("input-keyboard"),
            BluetoothDeviceKind::Keyboard
        );
        assert_eq!(classify_kind("input-gaming"), BluetoothDeviceKind::Gamepad);
        assert_eq!(classify_kind("phone"), BluetoothDeviceKind::Phone);
        assert_eq!(classify_kind(""), BluetoothDeviceKind::Other);

        assert!(looks_like_mac("AA:BB:CC:DD:EE:FF"));
        assert!(looks_like_mac("12-34-56-78-9a-bc"));
        assert!(!looks_like_mac("WH-1000XM5"));
    }

    #[test]
    fn sorts_connected_then_paired_then_nearby() {
        let mk = |name: &str, paired: bool, state: BluetoothDeviceState| BluetoothDevice {
            path: format!("/dev/{name}"),
            name: name.into(),
            kind: BluetoothDeviceKind::Audio,
            paired,
            state,
            battery: None,
        };
        let mut list = vec![
            mk("Vecino", false, BluetoothDeviceState::Idle),
            mk("Mouse", true, BluetoothDeviceState::Idle),
            mk("Audífonos", true, BluetoothDeviceState::Connected),
            mk("Altavoz", false, BluetoothDeviceState::Connecting),
        ];
        sort_devices(&mut list);
        let names: Vec<&str> = list.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["Audífonos", "Altavoz", "Mouse", "Vecino"]);
    }
}
