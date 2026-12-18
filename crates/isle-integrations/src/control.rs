//! Control tab services (Phase 8.2): Bluetooth (BlueZ), Night Light (KWin) and power
//! profiles watchers, plus the loop that carries out D-Bus control actions.
//!
//! Every watcher is optional (a missing service reports `None` and the tile shows as
//! unavailable) and event-driven: it re-reads only when a property it shows changes.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use isle_core::{
    BluetoothStatus, ControlAction, NightLightStatus, PhoneOp, PowerProfile, PowerProfileStatus,
    SessionOp,
};
use std::collections::HashMap;
use tokio::sync::mpsc;
use tracing::{info, warn};
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream, message::Type as MessageType};

const BLUEZ: &str = "org.bluez";
const KWIN: &str = "org.kde.KWin";
const NIGHT_LIGHT_PATH: &str = "/org/kde/KWin/NightLight";
const NIGHT_LIGHT_IFACE: &str = "org.kde.KWin.NightLight";
const ACTIVITIES: &str = "org.kde.ActivityManager";
const ACTIVITIES_PATH: &str = "/ActivityManager/Activities";
const ACTIVITIES_IFACE: &str = "org.kde.ActivityManager.Activities";
const PROFILES: &str = "org.freedesktop.UPower.PowerProfiles";
const PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

/// Sends control actions to the `isle-runtime` thread.
#[derive(Clone)]
pub struct ControlController {
    tx: mpsc::UnboundedSender<ControlAction>,
}

impl ControlController {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<ControlAction>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn send(&self, action: ControlAction) {
        let _ = self.tx.send(action);
    }
}

// ── Watchers ──────────────────────────────────────────────────────────────────

pub async fn watch_bluetooth(sink: EventSink) {
    let Ok(conn) = Connection::system().await else {
        return;
    };
    let mut streams = Vec::new();
    for rule in [
        properties_rule(BLUEZ, "org.bluez.Adapter1", None),
        properties_rule(BLUEZ, "org.bluez.Device1", None),
        signal_rule(
            BLUEZ,
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesAdded",
        ),
        signal_rule(
            BLUEZ,
            "org.freedesktop.DBus.ObjectManager",
            "InterfacesRemoved",
        ),
        owner_rule(BLUEZ),
    ] {
        match subscribe(&conn, rule).await {
            Some(s) => streams.push(s),
            None => return,
        }
    }
    let mut stream = futures_util::stream::select_all(streams);
    info!("listening for BlueZ events");
    let mut last = None;
    loop {
        let status = read_bluetooth(&conn).await;
        if last.as_ref() != Some(&status) {
            sink(SystemEvent::Bluetooth(status.clone()));
            last = Some(status);
        }
        if !wait_relevant(&mut stream, &["Powered", "Connected", "Alias"]).await {
            return;
        }
    }
}

async fn read_bluetooth(conn: &Connection) -> Option<BluetoothStatus> {
    let reply = conn
        .call_method(
            Some(BLUEZ),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .ok()?;
    let objects: ManagedObjects = reply.body().deserialize().ok()?;
    let mut powered = None;
    let mut connected = Vec::new();
    let mut paths: Vec<_> = objects.keys().collect();
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    for path in paths {
        let ifaces = &objects[path];
        if let Some(adapter) = ifaces.get("org.bluez.Adapter1")
            && powered.is_none()
        {
            powered = Some(prop::<bool>(adapter, "Powered").unwrap_or(false));
        }
        if let Some(device) = ifaces.get("org.bluez.Device1")
            && prop::<bool>(device, "Connected").unwrap_or(false)
        {
            connected.push(prop::<String>(device, "Alias").unwrap_or_default());
        }
    }
    Some(BluetoothStatus {
        powered: powered?,
        connected,
    })
}

async fn first_adapter(conn: &Connection) -> Option<OwnedObjectPath> {
    let reply = conn
        .call_method(
            Some(BLUEZ),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .ok()?;
    let objects: ManagedObjects = reply.body().deserialize().ok()?;
    let mut adapters: Vec<_> = objects
        .into_iter()
        .filter(|(_, ifaces)| ifaces.contains_key("org.bluez.Adapter1"))
        .map(|(p, _)| p)
        .collect();
    adapters.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    adapters.into_iter().next()
}

pub async fn watch_night_light(sink: EventSink) {
    let Ok(conn) = Connection::session().await else {
        return;
    };
    let mut streams = Vec::new();
    for rule in [
        properties_rule(KWIN, NIGHT_LIGHT_IFACE, Some(NIGHT_LIGHT_PATH)),
        owner_rule(KWIN),
    ] {
        match subscribe(&conn, rule).await {
            Some(s) => streams.push(s),
            None => return,
        }
    }
    let mut stream = futures_util::stream::select_all(streams);
    let mut last = None;
    loop {
        let status = read_night_light(&conn).await;
        if last != Some(status) {
            sink(SystemEvent::NightLight(status));
            last = Some(status);
        }
        // `currentTemperature` changes every few seconds during a transition: ignored.
        if !wait_relevant(
            &mut stream,
            &["available", "enabled", "inhibited", "running"],
        )
        .await
        {
            return;
        }
    }
}

async fn read_night_light(conn: &Connection) -> Option<NightLightStatus> {
    let get = |name: &'static str| {
        get_prop::<bool>(conn, KWIN, NIGHT_LIGHT_PATH, NIGHT_LIGHT_IFACE, name)
    };
    if !get("available").await? {
        return None;
    }
    Some(NightLightStatus {
        enabled: get("enabled").await.unwrap_or(false),
        inhibited: get("inhibited").await.unwrap_or(false),
        running: get("running").await.unwrap_or(false),
    })
}

pub async fn watch_power_profile(sink: EventSink) {
    let Ok(conn) = Connection::system().await else {
        return;
    };
    let mut streams = Vec::new();
    for rule in [
        properties_rule(PROFILES, PROFILES, Some(PROFILES_PATH)),
        owner_rule(PROFILES),
    ] {
        match subscribe(&conn, rule).await {
            Some(s) => streams.push(s),
            None => return,
        }
    }
    let mut stream = futures_util::stream::select_all(streams);
    let mut last = None;
    loop {
        let status = read_power_profile(&conn).await;
        if last.as_ref() != Some(&status) {
            sink(SystemEvent::PowerProfile(status.clone()));
            last = Some(status);
        }
        if !wait_relevant(&mut stream, &["ActiveProfile", "Profiles"]).await {
            return;
        }
    }
}

async fn read_power_profile(conn: &Connection) -> Option<PowerProfileStatus> {
    let active =
        get_prop::<String>(conn, PROFILES, PROFILES_PATH, PROFILES, "ActiveProfile").await?;
    let profiles = get_prop::<Vec<HashMap<String, OwnedValue>>>(
        conn,
        PROFILES,
        PROFILES_PATH,
        PROFILES,
        "Profiles",
    )
    .await
    .unwrap_or_default();
    let mut available: Vec<PowerProfile> = profiles
        .iter()
        .filter_map(|p| prop::<String>(p, "Profile"))
        .filter_map(|name| PowerProfile::from_dbus(&name))
        .collect();
    available.sort_by_key(|p| *p as u8);
    available.dedup();
    let active = PowerProfile::from_dbus(&active)?;
    if available.is_empty() {
        available.push(active);
    }
    Some(PowerProfileStatus { active, available })
}

/// KDE activities: list and current one. Woken by activity signals only.
pub async fn watch_activities(sink: EventSink) {
    let Ok(conn) = Connection::session().await else {
        return;
    };
    let mut streams = Vec::new();
    for rule in [
        MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(ACTIVITIES)
            .and_then(|b| b.interface(ACTIVITIES_IFACE))
            .map(|b| b.build()),
        owner_rule(ACTIVITIES),
    ] {
        match subscribe(&conn, rule).await {
            Some(s) => streams.push(s),
            None => return,
        }
    }
    let mut stream = futures_util::stream::select_all(streams);
    let mut last = None;
    loop {
        let current = read_activities(&conn).await;
        if last != Some(current.clone()) {
            sink(SystemEvent::Activities {
                list: current.0.clone(),
                current: current.1.clone(),
            });
            last = Some(current);
        }
        if stream.next().await.is_none() {
            return;
        }
    }
}

async fn read_activities(conn: &Connection) -> (Vec<(String, String)>, String) {
    let call = |method: &'static str, arg: Option<String>| async move {
        match arg {
            Some(a) => {
                conn.call_method(
                    Some(ACTIVITIES),
                    ACTIVITIES_PATH,
                    Some(ACTIVITIES_IFACE),
                    method,
                    &(a,),
                )
                .await
            }
            None => {
                conn.call_method(
                    Some(ACTIVITIES),
                    ACTIVITIES_PATH,
                    Some(ACTIVITIES_IFACE),
                    method,
                    &(),
                )
                .await
            }
        }
    };
    let ids: Vec<String> = match call("ListActivities", None).await {
        Ok(r) => r.body().deserialize().unwrap_or_default(),
        Err(_) => return (Vec::new(), String::new()),
    };
    let mut list = Vec::with_capacity(ids.len());
    for id in ids {
        let name = match call("ActivityName", Some(id.clone())).await {
            Ok(r) => r.body().deserialize::<String>().unwrap_or_default(),
            Err(_) => String::new(),
        };
        list.push((id, name));
    }
    let current = match call("CurrentActivity", None).await {
        Ok(r) => r.body().deserialize::<String>().unwrap_or_default(),
        Err(_) => String::new(),
    };
    (list, current)
}

// ── Actions ───────────────────────────────────────────────────────────────────

/// Carries out D-Bus control actions. Holds the Night Light inhibit cookie: KWin drops
/// the inhibition if this connection closes, so a crash never leaves it paused.
pub async fn run_control_loop(
    mut rx: mpsc::UnboundedReceiver<ControlAction>,
    net_tx: mpsc::UnboundedSender<crate::network::NetworkCommand>,
    sink: EventSink,
) {
    let mut system: Option<Connection> = None;
    let mut session: Option<Connection> = None;
    let mut night_light_cookie: Option<u32> = None;
    // logind lifts the inhibition when this closes, so a crash never leaves it on.
    let mut awake: Option<OwnedFd> = None;
    while let Some(action) = rx.recv().await {
        let result = match action.clone() {
            ControlAction::ToggleWifi => match system_conn(&mut system).await {
                Some(conn) => {
                    // Live state, not the pill's copy: a missed change signal must never turn
                    // a click meant to switch Wi-Fi on into another "off".
                    let on = !get_prop::<bool>(conn, NM, NM_PATH, NM, "WirelessEnabled")
                        .await
                        .unwrap_or(true);
                    if on {
                        // NetworkManager soft-blocks the radio when it turns Wi-Fi off and may
                        // then not lift it; /dev/rfkill is the seat user's (uaccess).
                        rfkill_unblock("wlan");
                    }
                    set_prop(conn, NM, NM_PATH, NM, "WirelessEnabled", Value::Bool(on)).await
                }
                None => Ok(()),
            },
            ControlAction::NetworkWatch(open) => {
                let _ = net_tx.send(crate::network::NetworkCommand::Watch(open));
                Ok(())
            }
            ControlAction::NetworkScan => {
                let _ = net_tx.send(crate::network::NetworkCommand::Scan);
                Ok(())
            }
            ControlAction::WifiConnect {
                ssid,
                ap_path,
                connection_path,
                security,
                password,
            } => {
                let _ = net_tx.send(crate::network::NetworkCommand::Connect {
                    ssid,
                    ap_path,
                    connection_path,
                    security,
                    password,
                });
                Ok(())
            }
            ControlAction::NetworkDisconnect(path) => {
                let _ = net_tx.send(crate::network::NetworkCommand::Disconnect(path));
                Ok(())
            }
            ControlAction::NetworkForget(path) => {
                let _ = net_tx.send(crate::network::NetworkCommand::Forget(path));
                Ok(())
            }
            ControlAction::ToggleBluetooth => match system_conn(&mut system).await {
                Some(conn) => match first_adapter(conn).await {
                    Some(adapter) => {
                        let adapter = adapter.as_str();
                        let on = !get_prop::<bool>(
                            conn,
                            BLUEZ,
                            adapter,
                            "org.bluez.Adapter1",
                            "Powered",
                        )
                        .await
                        .unwrap_or(true);
                        if on {
                            rfkill_unblock("bluetooth");
                        }
                        set_prop(
                            conn,
                            BLUEZ,
                            adapter,
                            "org.bluez.Adapter1",
                            "Powered",
                            Value::Bool(on),
                        )
                        .await
                    }
                    None => Ok(()),
                },
                None => Ok(()),
            },
            ControlAction::SetPowerProfile(profile) => match system_conn(&mut system).await {
                Some(conn) => {
                    set_prop(
                        conn,
                        PROFILES,
                        PROFILES_PATH,
                        PROFILES,
                        "ActiveProfile",
                        Value::from(profile.dbus_name()),
                    )
                    .await
                }
                None => Ok(()),
            },
            ControlAction::SetNightLightInhibited(pause) => {
                match session_conn(&mut session).await {
                    Some(conn) => {
                        if pause && night_light_cookie.is_none() {
                            conn.call_method(
                                Some(KWIN),
                                NIGHT_LIGHT_PATH,
                                Some(NIGHT_LIGHT_IFACE),
                                "inhibit",
                                &(),
                            )
                            .await
                            .and_then(|r| r.body().deserialize::<u32>())
                            .map(|cookie| night_light_cookie = Some(cookie))
                        } else if !pause && let Some(cookie) = night_light_cookie.take() {
                            conn.call_method(
                                Some(KWIN),
                                NIGHT_LIGHT_PATH,
                                Some(NIGHT_LIGHT_IFACE),
                                "uninhibit",
                                &(cookie,),
                            )
                            .await
                            .map(|_| ())
                        } else {
                            Ok(())
                        }
                    }
                    None => Ok(()),
                }
            }
            ControlAction::SetActivity(id) => match session_conn(&mut session).await {
                Some(conn) => conn
                    .call_method(
                        Some(ACTIVITIES),
                        ACTIVITIES_PATH,
                        Some(ACTIVITIES_IFACE),
                        "SetCurrentActivity",
                        &(id.as_str(),),
                    )
                    .await
                    .map(|_| ()),
                None => Ok(()),
            },
            ControlAction::SetKeyboardLayout(index) => match session_conn(&mut session).await {
                Some(conn) => crate::devices::set_keyboard_layout(conn, index).await,
                None => Ok(()),
            },
            ControlAction::OpenUsb(block) => match system_conn(&mut system).await {
                Some(conn) => crate::devices::open_usb(conn, &block).await,
                None => Ok(()),
            },
            ControlAction::EjectUsb(block) => match system_conn(&mut system).await {
                Some(conn) => crate::devices::eject_usb(conn, &block).await,
                None => Ok(()),
            },
            ControlAction::SetBrightness(percent) => match session_conn(&mut session).await {
                Some(conn) => set_brightness(conn, percent).await,
                None => Ok(()),
            },
            ControlAction::KeepAwake(on) => {
                let result = match system_conn(&mut system).await {
                    Some(conn) if on => inhibit_sleep(conn).await.map(|fd| awake = Some(fd)),
                    _ => {
                        awake = None;
                        Ok(())
                    }
                };
                sink(SystemEvent::KeepAwake(awake.is_some()));
                result
            }
            ControlAction::Phone(phone, op) => {
                let done = match session_conn(&mut session).await {
                    Some(conn) => crate::devices::phone_request(conn, &phone.id, &op).await,
                    None => Err(zbus::Error::Failure("no session bus".into())),
                };
                let title = match (&done, &op) {
                    (Ok(()), PhoneOp::Ring) => "Haciendo sonar",
                    (Ok(()), _) => "Enviado al teléfono",
                    (Err(_), PhoneOp::Ring) => "No se pudo hacer sonar",
                    (Err(_), _) => "No se pudo enviar",
                };
                if let Err(err) = &done {
                    warn!("KDE Connect refused: {err}");
                }
                sink(SystemEvent::InfoToast {
                    title: title.into(),
                    failed: done.is_err(),
                    subtitle: phone.name,
                });
                Ok(())
            }
            ControlAction::Job(id, op) => crate::jobs::request(id, op).await,
            ControlAction::Session(SessionOp::Suspend) => {
                // Asked for by hand: our own "No suspender" must not stop it.
                if awake.take().is_some() {
                    sink(SystemEvent::KeepAwake(false));
                }
                match system_conn(&mut system).await {
                    Some(conn) => conn
                        .call_method(
                            Some("org.freedesktop.login1"),
                            "/org/freedesktop/login1",
                            Some("org.freedesktop.login1.Manager"),
                            "Suspend",
                            &(true,),
                        )
                        .await
                        .map(|_| ()),
                    None => Ok(()),
                }
            }
            ControlAction::Session(op) => match session_conn(&mut session).await {
                Some(conn) => end_session(conn, op).await,
                None => Ok(()),
            },
            // Audio and settings actions are handled by the app layer.
            _ => Ok(()),
        };
        if let Err(err) = result {
            warn!(?action, "control action failed: {err}");
        }
    }
}

/// Through Plasma, which lets the apps ask about unsaved work.
async fn end_session(conn: &Connection, op: SessionOp) -> zbus::Result<()> {
    let shutdown = ("org.kde.Shutdown", "/Shutdown");
    let ((service, path), method) = match op {
        SessionOp::Restart => (shutdown, "logoutAndReboot"),
        SessionOp::PowerOff => (shutdown, "logoutAndShutdown"),
        _ => (("org.freedesktop.ScreenSaver", "/ScreenSaver"), "Lock"),
    };
    conn.call_method(Some(service), path, Some(service), method, &())
        .await
        .map(|_| ())
}

async fn inhibit_sleep(conn: &Connection) -> zbus::Result<OwnedFd> {
    conn.call_method(
        Some("org.freedesktop.login1"),
        "/org/freedesktop/login1",
        Some("org.freedesktop.login1.Manager"),
        "Inhibit",
        &("idle:sleep", "isle", "Activado desde la isla", "block"),
    )
    .await?
    .body()
    .deserialize()
}

async fn set_brightness(conn: &Connection, percent: u8) -> zbus::Result<()> {
    let service = "org.kde.ScreenBrightness";
    let displays = get_prop::<Vec<String>>(
        conn,
        service,
        "/org/kde/ScreenBrightness",
        service,
        "DisplaysDBusNames",
    )
    .await
    .unwrap_or_default();
    let Some(display) = displays.first() else {
        return Ok(());
    };
    let path = format!("/org/kde/ScreenBrightness/{display}");
    let iface = "org.kde.ScreenBrightness.Display";
    let max = get_prop::<i32>(conn, service, &path, iface, "MaxBrightness")
        .await
        .unwrap_or(100)
        .max(1);
    // Never go fully dark from a slider: 1 % is the floor.
    let value = ((percent.max(1) as f64 / 100.0) * max as f64).round() as i32;
    conn.call_method(
        Some(service),
        path.as_str(),
        Some(iface),
        "SetBrightness",
        &(value, 0u32),
    )
    .await
    .map(|_| ())
}

async fn system_conn(slot: &mut Option<Connection>) -> Option<&Connection> {
    if slot.is_none() {
        *slot = Connection::system().await.ok();
    }
    slot.as_ref()
}

async fn session_conn(slot: &mut Option<Connection>) -> Option<&Connection> {
    if slot.is_none() {
        *slot = Connection::session().await.ok();
    }
    slot.as_ref()
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn properties_rule(
    sender: &'static str,
    iface: &'static str,
    path: Option<&'static str>,
) -> zbus::Result<MatchRule<'static>> {
    let mut b = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(sender)?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .arg(0, iface)?;
    if let Some(path) = path {
        b = b.path(path)?;
    }
    Ok(b.build())
}

fn signal_rule(
    sender: &'static str,
    iface: &'static str,
    member: &'static str,
) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(sender)?
        .interface(iface)?
        .member(member)?
        .build())
}

/// The service starting or stopping (e.g. bluetoothd restarted).
pub(crate) fn owner_rule(name: &'static str) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, name)?
        .build())
}

pub(crate) async fn subscribe(
    conn: &Connection,
    rule: zbus::Result<MatchRule<'static>>,
) -> Option<MessageStream> {
    match rule {
        Ok(rule) => match MessageStream::for_match_rule(rule, conn, Some(16)).await {
            Ok(s) => Some(s),
            Err(err) => {
                warn!("D-Bus subscription failed: {err}");
                None
            }
        },
        Err(err) => {
            warn!("bad D-Bus match rule: {err}");
            None
        }
    }
}

/// Waits for a signal that can change what we show: a `PropertiesChanged` touching one of
/// `keys`, or any other subscribed signal. Returns false when the connection closed.
async fn wait_relevant<S>(stream: &mut S, keys: &[&str]) -> bool
where
    S: futures_util::Stream<Item = zbus::Result<zbus::Message>> + Unpin,
{
    loop {
        let Some(Ok(msg)) = stream.next().await else {
            return false;
        };
        let header = msg.header();
        if header.member().map(|m| m.as_str()) != Some("PropertiesChanged") {
            return true;
        }
        let Ok((_, changed, invalidated)) =
            msg.body()
                .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
        else {
            return true;
        };
        if changed
            .keys()
            .chain(invalidated.iter())
            .any(|k| keys.contains(&k.as_str()))
        {
            return true;
        }
    }
}

pub(crate) fn prop<T: TryFrom<OwnedValue>>(
    props: &HashMap<String, OwnedValue>,
    name: &str,
) -> Option<T> {
    props
        .get(name)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| T::try_from(v).ok())
}

pub(crate) async fn get_prop<T: TryFrom<OwnedValue>>(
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

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";

/// Lifts an rfkill soft block (best effort: a hard block or a missing `rfkill` is left as is).
fn rfkill_unblock(kind: &str) {
    if let Err(err) = std::process::Command::new("rfkill")
        .args(["unblock", kind])
        .status()
    {
        warn!("rfkill unblock {kind}: {err}");
    }
}

async fn set_prop(
    conn: &Connection,
    service: &str,
    path: &str,
    iface: &str,
    name: &str,
    value: Value<'_>,
) -> zbus::Result<()> {
    conn.call_method(
        Some(service),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &(iface, name, value),
    )
    .await
    .map(|_| ())
}
