//! NetworkManager status for the status pill and on-demand Wi-Fi management for the
//! Control → Networks subview.
//!
//! Idle behaviour is strictly event-driven with zero polling: only NetworkManager's root
//! object, active connection and current access point are watched. Access-point discovery
//! rules are installed only while the Networks subview is open and dropped as soon as it
//! closes.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use isle_core::{NetworkKind, NetworkList, NetworkStatus, WifiNetwork, WifiSecurity, WifiState};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::{debug, info, warn};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream, message::Type as MessageType};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const NM_SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
const NM_CONN_IFACE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const NM_ACTIVE_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const NM_DEVICE_IFACE: &str = "org.freedesktop.NetworkManager.Device";
const NM_WIFI_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";

const NM_DEVICE_TYPE_WIFI: u32 = 2;
const NM_ACTIVE_STATE_ACTIVATING: u32 = 1;
const NM_ACTIVE_STATE_ACTIVATED: u32 = 2;
const NM_DEVICE_STATE_ACTIVATED: u32 = 100;
const NM_DEVICE_STATE_FAILED: u32 = 120;
const NM_REASON_NO_SECRETS: u32 = 7;
const NM_REASON_SUPPLICANT_DISCONNECT: u32 = 8;
const NM_REASON_SUPPLICANT_CONFIG_FAILED: u32 = 9;

const AP_FLAG_PRIVACY: u32 = 0x1;
const AP_SEC_KEY_MGMT_PSK: u32 = 0x100;
const AP_SEC_KEY_MGMT_802_1X: u32 = 0x200;
const AP_SEC_KEY_MGMT_SAE: u32 = 0x400;

const SCAN_COOLDOWN: Duration = Duration::from_secs(10);
const SCAN_TIMEOUT: Duration = Duration::from_secs(4);
const REFRESH_DEBOUNCE: Duration = Duration::from_millis(180);

#[derive(Debug, Clone)]
pub enum NetworkCommand {
    Watch(bool),
    Scan,
    Connect {
        ssid: String,
        ap_path: String,
        connection_path: Option<String>,
        security: WifiSecurity,
        password: Option<String>,
    },
    Disconnect(String),
    Forget(String),
}

struct PendingNewWifi {
    ssid: String,
    ap_path: String,
    security: WifiSecurity,
    settings_path: OwnedObjectPath,
    used_password: bool,
}

type SettingsMap = HashMap<String, HashMap<String, OwnedValue>>;

pub async fn watch_network(sink: EventSink, mut cmd_rx: mpsc::UnboundedReceiver<NetworkCommand>) {
    let conn = match Connection::system().await {
        Ok(c) => c,
        Err(err) => {
            warn!("system D-Bus unavailable for NetworkManager: {err}");
            return;
        }
    };
    // One rule per interface we read, so the bus never wakes us for the traffic
    // statistics (`Device.Statistics`) that NetworkManager publishes every second.
    // Access points get their own rule, bound to the current one's path, because the
    // neighbours' signal updates would wake us every couple of seconds.
    let mut streams = Vec::new();
    for iface in [NM, NM_ACTIVE_IFACE, NM_WIFI_IFACE] {
        match properties_stream(&conn, iface, None).await {
            Ok(s) => streams.push(s),
            Err(err) => {
                warn!("cannot watch NetworkManager: {err}");
                return;
            }
        }
    }
    let mut stream = futures_util::stream::select_all(streams);
    let mut ap_stream: Option<(OwnedObjectPath, MessageStream)> = None;
    let mut list_stream: Option<futures_util::stream::SelectAll<MessageStream>> = None;
    info!("listening for NetworkManager events");

    let mut last_status: Option<NetworkStatus> = None;
    let mut watched: Vec<OwnedObjectPath> = Vec::new();
    let mut watching_list = false;
    let mut last_list: Option<NetworkList> = None;
    let mut scanning = false;
    let mut last_scan_req: Option<Instant> = None;
    let mut refresh_deadline: Option<Instant> = None;
    let mut scan_deadline: Option<Instant> = None;
    let mut pending_new: Option<PendingNewWifi> = None;

    refresh_status(&conn, &sink, &mut last_status, &mut watched, &mut ap_stream).await;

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
        let ap_next = async {
            match &mut ap_stream {
                Some((_, s)) => s.next().await,
                None => std::future::pending().await,
            }
        };
        let list_next = async {
            match &mut list_stream {
                Some(s) => s.next().await,
                None => std::future::pending().await,
            }
        };

        tokio::select! {
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { return };
                match cmd {
                    NetworkCommand::Watch(true) => {
                        if !watching_list {
                            watching_list = true;
                            list_stream = open_list_streams(&conn).await;
                            let wifi_dev = find_wifi_device(&conn).await;
                            let wifi_on = get::<bool>(&conn, NM_PATH, NM, "WirelessEnabled")
                                .await
                                .unwrap_or(false);
                            let should_scan = wifi_on
                                && wifi_dev.is_some()
                                && last_scan_req
                                    .is_none_or(|t| t.elapsed() >= SCAN_COOLDOWN);
                            if should_scan && let Some(dev) = &wifi_dev {
                                scanning = request_scan(&conn, dev).await;
                                if scanning {
                                    let now = Instant::now();
                                    last_scan_req = Some(now);
                                    scan_deadline = Some(now + SCAN_TIMEOUT);
                                }
                            }
                            last_list = None;
                            refresh_list(&conn, &sink, scanning, &mut last_list).await;
                        }
                    }
                    NetworkCommand::Watch(false) => {
                        watching_list = false;
                        list_stream = None;
                        refresh_deadline = None;
                        scan_deadline = None;
                        scanning = false;
                        last_list = None;
                        pending_new = None;
                    }
                    NetworkCommand::Scan => {
                        if let Some(dev) = find_wifi_device(&conn).await {
                            scanning = true;
                            let now = Instant::now();
                            last_scan_req = Some(now);
                            scan_deadline = Some(now + SCAN_TIMEOUT);
                            refresh_list(&conn, &sink, true, &mut last_list).await;
                            if !request_scan(&conn, &dev).await {
                                scanning = false;
                                scan_deadline = None;
                                refresh_list(&conn, &sink, false, &mut last_list).await;
                            }
                        }
                    }
                    NetworkCommand::Connect {
                        ssid,
                        ap_path,
                        connection_path,
                        security,
                        password,
                    } => {
                        pending_new = None;
                        match connect_wifi(
                            &conn,
                            &ssid,
                            &ap_path,
                            connection_path.as_deref(),
                            security,
                            password.as_deref(),
                        )
                        .await
                        {
                            Ok(created) => {
                                pending_new = created;
                                if watching_list {
                                    refresh_deadline = Some(Instant::now() + REFRESH_DEBOUNCE);
                                }
                            }
                            Err(msg) => {
                                sink(SystemEvent::NetworkError {
                                    message: msg,
                                    retry_password_for: password
                                        .is_some()
                                        .then_some((ssid, ap_path, security)),
                                });
                                if watching_list {
                                    refresh_list(&conn, &sink, scanning, &mut last_list).await;
                                }
                            }
                        }
                    }
                    NetworkCommand::Disconnect(active_path) => {
                        pending_new = None;
                        if let Err(err) = deactivate_connection(&conn, &active_path).await {
                            warn!("NetworkManager DeactivateConnection failed: {err}");
                            sink(SystemEvent::NetworkError {
                                message: "No se pudo desconectar".into(),
                                retry_password_for: None,
                            });
                        }
                        if watching_list {
                            refresh_deadline = Some(Instant::now() + REFRESH_DEBOUNCE);
                        }
                    }
                    NetworkCommand::Forget(conn_path) => {
                        if let Err(err) = delete_connection(&conn, &conn_path).await {
                            warn!("NetworkManager Delete connection failed: {err}");
                            sink(SystemEvent::NetworkError {
                                message: "No se pudo olvidar la red".into(),
                                retry_password_for: None,
                            });
                        }
                        if watching_list {
                            refresh_deadline = Some(Instant::now() + REFRESH_DEBOUNCE);
                        }
                    }
                }
            }
            msg = stream.next() => {
                let Some(Ok(msg)) = msg else { return };
                let header = msg.header();
                let Some(path) = header.path() else { continue };
                let ours = path.as_str() == NM_PATH
                    || watched.iter().any(|w| w.as_str() == path.as_str());
                let bars = last_status.as_ref().map_or(0, |s| s.bars);
                let prev_wifi_on = last_status.as_ref().is_some_and(|s| s.wifi_enabled);
                if ours && touches_shown_property(&msg, bars) {
                    refresh_status(&conn, &sink, &mut last_status, &mut watched, &mut ap_stream)
                        .await;
                }
                if watching_list {
                    let changes = changed_keys(&msg);
                    if changes.iter().any(|k| k == "LastScan") {
                        scanning = false;
                        scan_deadline = None;
                        refresh_deadline = Some(Instant::now() + REFRESH_DEBOUNCE);
                    } else if changes.iter().any(|k| {
                        matches!(
                            k.as_str(),
                            "WirelessEnabled"
                                | "PrimaryConnection"
                                | "ActiveConnections"
                                | "State"
                                | "ActiveAccessPoint"
                        )
                    }) {
                        let now_wifi_on = last_status.as_ref().is_some_and(|s| s.wifi_enabled);
                        if !prev_wifi_on && now_wifi_on
                            && let Some(dev) = find_wifi_device(&conn).await
                            && request_scan(&conn, &dev).await
                        {
                            let now = Instant::now();
                            scanning = true;
                            last_scan_req = Some(now);
                            scan_deadline = Some(now + SCAN_TIMEOUT);
                        }
                        refresh_deadline = Some(Instant::now() + REFRESH_DEBOUNCE);
                    }
                }
            }
            msg = ap_next => {
                let Some(Ok(msg)) = msg else {
                    ap_stream = None;
                    continue;
                };
                let bars = last_status.as_ref().map_or(0, |s| s.bars);
                if touches_shown_property(&msg, bars) {
                    refresh_status(&conn, &sink, &mut last_status, &mut watched, &mut ap_stream)
                        .await;
                    if watching_list {
                        refresh_deadline = Some(Instant::now() + REFRESH_DEBOUNCE);
                    }
                }
            }
            msg = list_next => {
                let Some(Ok(msg)) = msg else {
                    list_stream = None;
                    continue;
                };
                if watching_list {
                    handle_list_signal(&conn, &sink, &msg, &mut pending_new).await;
                    refresh_deadline = Some(Instant::now() + REFRESH_DEBOUNCE);
                }
            }
            _ = refresh_sleep => {
                refresh_deadline = None;
                if watching_list {
                    refresh_list(&conn, &sink, scanning, &mut last_list).await;
                }
            }
            _ = scan_sleep => {
                scan_deadline = None;
                if scanning {
                    scanning = false;
                    if watching_list {
                        refresh_list(&conn, &sink, false, &mut last_list).await;
                    }
                }
            }
        }
    }
}

async fn refresh_status(
    conn: &Connection,
    sink: &EventSink,
    last: &mut Option<NetworkStatus>,
    watched: &mut Vec<OwnedObjectPath>,
    ap_stream: &mut Option<(OwnedObjectPath, MessageStream)>,
) {
    let (status, next_watched) = read_status(conn).await;
    if last.as_ref() != Some(&status) {
        debug!(?status, "network status");
        sink(SystemEvent::Network(status.clone()));
        *last = Some(status);
    }
    let ap = next_watched
        .iter()
        .find(|p| p.as_str().contains("/AccessPoint/"))
        .cloned();
    if ap_stream.as_ref().map(|(p, _)| p) != ap.as_ref() {
        *ap_stream = match ap {
            Some(ap) => properties_stream(conn, AP_IFACE, Some(ap.as_str()))
                .await
                .ok()
                .map(|s| (ap, s)),
            None => None,
        };
    }
    *watched = next_watched;
}

async fn refresh_list(
    conn: &Connection,
    sink: &EventSink,
    scanning: bool,
    last: &mut Option<NetworkList>,
) {
    let list = read_network_list(conn, scanning).await;
    if last.as_ref() != Some(&list) {
        sink(SystemEvent::NetworkList(list.clone()));
        *last = Some(list);
    }
}

async fn open_list_streams(
    conn: &Connection,
) -> Option<futures_util::stream::SelectAll<MessageStream>> {
    let specs = [
        (NM_WIFI_IFACE, "AccessPointAdded"),
        (NM_WIFI_IFACE, "AccessPointRemoved"),
        (NM_DEVICE_IFACE, "StateChanged"),
        (NM_SETTINGS_IFACE, "NewConnection"),
        (NM_SETTINGS_IFACE, "ConnectionRemoved"),
    ];
    let mut streams = Vec::new();
    for (iface, member) in specs {
        let Ok(rule) = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .sender(NM)
            .and_then(|b| b.interface(iface))
            .and_then(|b| b.member(member))
        else {
            continue;
        };
        if let Ok(s) = MessageStream::for_match_rule(rule.build().to_owned(), conn, Some(32)).await
        {
            streams.push(s);
        }
    }
    (!streams.is_empty()).then(|| futures_util::stream::select_all(streams))
}

async fn handle_list_signal(
    conn: &Connection,
    sink: &EventSink,
    msg: &zbus::Message,
    pending_new: &mut Option<PendingNewWifi>,
) {
    let header = msg.header();
    if header.interface().map(|i| i.as_str()) != Some(NM_DEVICE_IFACE)
        || header.member().map(|m| m.as_str()) != Some("StateChanged")
    {
        return;
    }
    let Ok((new_state, _old_state, reason)) = msg.body().deserialize::<(u32, u32, u32)>() else {
        return;
    };
    if new_state == NM_DEVICE_STATE_ACTIVATED {
        *pending_new = None;
        return;
    }
    let auth_failed = matches!(
        reason,
        NM_REASON_NO_SECRETS | NM_REASON_SUPPLICANT_DISCONNECT | NM_REASON_SUPPLICANT_CONFIG_FAILED
    );
    if new_state == NM_DEVICE_STATE_FAILED || (auth_failed && pending_new.is_some()) {
        if let Some(pending) = pending_new.take() {
            // Remove the brand-new never-activated profile so a mistyped password does not
            // stick around as a broken saved network.
            let _ = delete_connection(conn, pending.settings_path.as_str()).await;
            let message =
                if pending.used_password && (auth_failed || new_state == NM_DEVICE_STATE_FAILED) {
                    "Contraseña incorrecta".to_string()
                } else {
                    failure_reason_es(reason).to_string()
                };
            sink(SystemEvent::NetworkError {
                message,
                retry_password_for: pending.used_password.then_some((
                    pending.ssid,
                    pending.ap_path,
                    pending.security,
                )),
            });
        } else if new_state == NM_DEVICE_STATE_FAILED {
            sink(SystemEvent::NetworkError {
                message: failure_reason_es(reason).to_string(),
                retry_password_for: None,
            });
        }
    }
}

/// Current status plus the object paths whose changes matter (connection, access point).
async fn read_status(conn: &Connection) -> (NetworkStatus, Vec<OwnedObjectPath>) {
    let wifi_enabled = get::<bool>(conn, NM_PATH, NM, "WirelessEnabled")
        .await
        .unwrap_or(false);
    let mut status = NetworkStatus {
        kind: NetworkKind::Disconnected,
        bars: 0,
        name: String::new(),
        wifi_enabled,
    };
    let mut watched = Vec::new();
    let Some(primary) = get::<OwnedObjectPath>(conn, NM_PATH, NM, "PrimaryConnection").await else {
        return (status, watched);
    };
    if primary.as_str() == "/" {
        return (status, watched);
    }
    let kind = get::<String>(conn, &primary, NM_ACTIVE_IFACE, "Type")
        .await
        .unwrap_or_default();
    status.name = get::<String>(conn, &primary, NM_ACTIVE_IFACE, "Id")
        .await
        .unwrap_or_default();
    watched.push(primary.clone());

    status.kind = match kind.as_str() {
        "802-11-wireless" => NetworkKind::Wifi,
        "802-3-ethernet" => NetworkKind::Wired,
        _ => NetworkKind::Other,
    };
    if status.kind == NetworkKind::Wifi {
        status.bars = 1;
        let device = get::<Vec<OwnedObjectPath>>(conn, &primary, NM_ACTIVE_IFACE, "Devices")
            .await
            .and_then(|d| d.into_iter().next());
        if let Some(device) = device
            && let Some(ap) =
                get::<OwnedObjectPath>(conn, &device, NM_WIFI_IFACE, "ActiveAccessPoint").await
            && ap.as_str() != "/"
        {
            if let Some(strength) = get::<u8>(conn, &ap, AP_IFACE, "Strength").await {
                status.bars = signal_bars(strength);
            }
            if let Some(ssid) = get::<Vec<u8>>(conn, &ap, AP_IFACE, "Ssid").await
                && !ssid.is_empty()
            {
                status.name = String::from_utf8_lossy(&ssid).into_owned();
            }
            watched.push(device);
            watched.push(ap);
        }
    }
    (status, watched)
}

async fn read_network_list(conn: &Connection, scanning: bool) -> NetworkList {
    let wifi_enabled = get::<bool>(conn, NM_PATH, NM, "WirelessEnabled")
        .await
        .unwrap_or(false);
    let wifi_dev = find_wifi_device(conn).await;

    let mut wired: Option<(String, String)> = None;
    let mut active_wifi: Option<(String, String, String, u32)> = None;
    if let Some(actives) = get::<Vec<OwnedObjectPath>>(conn, NM_PATH, NM, "ActiveConnections").await
    {
        for active in actives {
            let Some(props) = get_all(conn, active.as_str(), NM_ACTIVE_IFACE).await else {
                continue;
            };
            let state = prop::<u32>(&props, "State").unwrap_or(0);
            if state != NM_ACTIVE_STATE_ACTIVATED && state != NM_ACTIVE_STATE_ACTIVATING {
                continue;
            }
            let kind = prop::<String>(&props, "Type").unwrap_or_default();
            let id = prop::<String>(&props, "Id").unwrap_or_default();
            if kind == "802-3-ethernet" && wired.is_none() {
                let label = if id.is_empty() { "Cable".into() } else { id };
                wired = Some((label, active.as_str().to_string()));
            } else if kind == "802-11-wireless" && active_wifi.is_none() {
                let conn_path = prop::<OwnedObjectPath>(&props, "Connection")
                    .map(|p| p.as_str().to_string())
                    .unwrap_or_default();
                let spec_ap = prop::<OwnedObjectPath>(&props, "SpecificObject")
                    .map(|p| p.as_str().to_string())
                    .unwrap_or_default();
                active_wifi = Some((active.as_str().to_string(), conn_path, spec_ap, state));
            }
        }
    }

    let mut wifi = Vec::new();
    if wifi_enabled && let Some(dev) = &wifi_dev {
        let saved = saved_wifi_connections(conn).await;
        let active_ap =
            get::<OwnedObjectPath>(conn, dev.as_str(), NM_WIFI_IFACE, "ActiveAccessPoint")
                .await
                .map(|p| p.as_str().to_string())
                .filter(|p| p != "/");

        if let Ok(reply) = conn
            .call_method(
                Some(NM),
                dev.as_str(),
                Some(NM_WIFI_IFACE),
                "GetAllAccessPoints",
                &(),
            )
            .await
            && let Ok(aps) = reply.body().deserialize::<Vec<OwnedObjectPath>>()
        {
            let mut by_ssid: HashMap<String, (String, u8, WifiSecurity, bool)> = HashMap::new();
            for ap in aps {
                let Some(props) = get_all(conn, ap.as_str(), AP_IFACE).await else {
                    continue;
                };
                let Some(raw_ssid) = prop::<Vec<u8>>(&props, "Ssid") else {
                    continue;
                };
                if raw_ssid.is_empty() || raw_ssid.iter().all(|&b| b == 0) {
                    continue;
                }
                let ssid = String::from_utf8_lossy(&raw_ssid).into_owned();
                let strength = prop::<u8>(&props, "Strength").unwrap_or(0);
                let flags = prop::<u32>(&props, "Flags").unwrap_or(0);
                let wpa_flags = prop::<u32>(&props, "WpaFlags").unwrap_or(0);
                let rsn_flags = prop::<u32>(&props, "RsnFlags").unwrap_or(0);
                let security = classify_security(flags, wpa_flags, rsn_flags);
                let is_active = active_ap.as_deref() == Some(ap.as_str());
                match by_ssid.get(&ssid) {
                    Some((_, best_strength, _, best_active))
                        if *best_active || (!is_active && *best_strength >= strength) => {}
                    _ => {
                        by_ssid.insert(
                            ssid,
                            (ap.as_str().to_string(), strength, security, is_active),
                        );
                    }
                }
            }

            for (ssid, (ap_path, strength, security, is_active_ap)) in by_ssid {
                let connection_path = saved.get(&ssid).cloned();
                let mut active_path = None;
                let mut state = WifiState::Idle;
                if let Some((a_path, a_conn, a_ap, a_state)) = &active_wifi {
                    let matches_ap = is_active_ap || *a_ap == ap_path;
                    let matches_conn = connection_path
                        .as_deref()
                        .is_some_and(|c| !a_conn.is_empty() && c == a_conn);
                    if matches_ap || matches_conn {
                        active_path = Some(a_path.clone());
                        state = if *a_state == NM_ACTIVE_STATE_ACTIVATED {
                            WifiState::Connected
                        } else {
                            WifiState::Connecting
                        };
                    }
                }
                wifi.push(WifiNetwork {
                    ssid,
                    ap_path,
                    connection_path,
                    active_path,
                    bars: signal_bars(strength),
                    strength,
                    security,
                    state,
                });
            }
            sort_wifi_networks(&mut wifi);
        }
    }

    NetworkList {
        wifi_available: wifi_dev.is_some(),
        wifi_enabled,
        scanning,
        wired,
        wifi,
    }
}

async fn find_wifi_device(conn: &Connection) -> Option<OwnedObjectPath> {
    let reply = conn
        .call_method(Some(NM), NM_PATH, Some(NM), "GetDevices", &())
        .await
        .ok()?;
    let devices: Vec<OwnedObjectPath> = reply.body().deserialize().ok()?;
    for dev in devices {
        if get::<u32>(conn, dev.as_str(), NM_DEVICE_IFACE, "DeviceType").await
            == Some(NM_DEVICE_TYPE_WIFI)
        {
            return Some(dev);
        }
    }
    None
}

async fn saved_wifi_connections(conn: &Connection) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(reply) = conn
        .call_method(
            Some(NM),
            NM_SETTINGS_PATH,
            Some(NM_SETTINGS_IFACE),
            "ListConnections",
            &(),
        )
        .await
    else {
        return out;
    };
    let Ok(paths) = reply.body().deserialize::<Vec<OwnedObjectPath>>() else {
        return out;
    };
    for path in paths {
        let Ok(reply) = conn
            .call_method(
                Some(NM),
                path.as_str(),
                Some(NM_CONN_IFACE),
                "GetSettings",
                &(),
            )
            .await
        else {
            continue;
        };
        let Ok(settings) = reply.body().deserialize::<SettingsMap>() else {
            continue;
        };
        let is_wifi = settings
            .get("connection")
            .and_then(|s| prop::<String>(s, "type"))
            .is_some_and(|t| t == "802-11-wireless");
        if !is_wifi {
            continue;
        }
        let Some(raw_ssid) = settings
            .get("802-11-wireless")
            .and_then(|s| prop::<Vec<u8>>(s, "ssid"))
        else {
            continue;
        };
        if !raw_ssid.is_empty() {
            let ssid = String::from_utf8_lossy(&raw_ssid).into_owned();
            out.entry(ssid).or_insert_with(|| path.as_str().to_string());
        }
    }
    out
}

async fn request_scan(conn: &Connection, wifi_dev: &OwnedObjectPath) -> bool {
    let opts: HashMap<&str, Value<'_>> = HashMap::new();
    match conn
        .call_method(
            Some(NM),
            wifi_dev.as_str(),
            Some(NM_WIFI_IFACE),
            "RequestScan",
            &(opts,),
        )
        .await
    {
        Ok(_) => true,
        Err(err) => {
            debug!("NetworkManager RequestScan rejected: {err}");
            false
        }
    }
}

async fn connect_wifi(
    conn: &Connection,
    ssid: &str,
    ap_path: &str,
    connection_path: Option<&str>,
    security: WifiSecurity,
    password: Option<&str>,
) -> Result<Option<PendingNewWifi>, String> {
    let Some(wifi_dev) = find_wifi_device(conn).await else {
        return Err("No hay adaptador Wi-Fi".into());
    };
    let ap_obj = ObjectPath::try_from(ap_path).map_err(|_| "Red no disponible".to_string())?;

    if let Some(conn_path) = connection_path {
        let conn_obj =
            ObjectPath::try_from(conn_path).map_err(|_| "Perfil no válido".to_string())?;
        conn.call_method(
            Some(NM),
            NM_PATH,
            Some(NM),
            "ActivateConnection",
            &(conn_obj, wifi_dev.as_ref(), ap_obj),
        )
        .await
        .map_err(|err| {
            warn!("ActivateConnection failed for {ssid}: {err}");
            "No se pudo conectar".to_string()
        })?;
        return Ok(None);
    }

    let created = add_and_activate(conn, ssid, &wifi_dev, &ap_obj, security, password, None).await;
    let settings_path = match created {
        Ok(path) => path,
        Err(err) if is_permission_error(&err) => {
            // Fall back to user-owned connection if system-wide modification is disallowed.
            let user = std::env::var("USER").unwrap_or_default();
            if user.is_empty() {
                warn!("AddAndActivateConnection denied for {ssid}: {err}");
                return Err("Sin permiso para guardar la red".into());
            }
            add_and_activate(
                conn,
                ssid,
                &wifi_dev,
                &ap_obj,
                security,
                password,
                Some(user.as_str()),
            )
            .await
            .map_err(|e| {
                warn!("AddAndActivateConnection (user) failed for {ssid}: {e}");
                "No se pudo conectar".to_string()
            })?
        }
        Err(err) => {
            warn!("AddAndActivateConnection failed for {ssid}: {err}");
            return Err("No se pudo conectar".into());
        }
    };

    Ok(Some(PendingNewWifi {
        ssid: ssid.to_string(),
        ap_path: ap_path.to_string(),
        security,
        settings_path,
        used_password: password.is_some(),
    }))
}

async fn add_and_activate(
    conn: &Connection,
    ssid: &str,
    wifi_dev: &OwnedObjectPath,
    ap_obj: &ObjectPath<'_>,
    security: WifiSecurity,
    password: Option<&str>,
    user_perm: Option<&str>,
) -> zbus::Result<OwnedObjectPath> {
    let mut settings: HashMap<&str, HashMap<&str, Value<'_>>> = HashMap::new();

    let mut conn_sec: HashMap<&str, Value<'_>> = HashMap::new();
    conn_sec.insert("id", Value::from(ssid));
    conn_sec.insert("type", Value::from("802-11-wireless"));
    conn_sec.insert("autoconnect", Value::from(true));
    if let Some(user) = user_perm {
        conn_sec.insert("permissions", Value::from(vec![format!("user:{user}:")]));
    }
    settings.insert("connection", conn_sec);

    let mut wifi_sec: HashMap<&str, Value<'_>> = HashMap::new();
    wifi_sec.insert("ssid", Value::from(ssid.as_bytes().to_vec()));
    wifi_sec.insert("mode", Value::from("infrastructure"));
    settings.insert("802-11-wireless", wifi_sec);

    if let Some(pass) = password
        && matches!(security, WifiSecurity::Psk | WifiSecurity::Sae)
    {
        let mut wsec: HashMap<&str, Value<'_>> = HashMap::new();
        let key_mgmt = if security == WifiSecurity::Sae {
            "sae"
        } else {
            "wpa-psk"
        };
        wsec.insert("key-mgmt", Value::from(key_mgmt));
        wsec.insert("psk", Value::from(pass));
        settings.insert("802-11-wireless-security", wsec);
    }

    let reply = conn
        .call_method(
            Some(NM),
            NM_PATH,
            Some(NM),
            "AddAndActivateConnection",
            &(settings, wifi_dev.as_ref(), ap_obj),
        )
        .await?;
    let (settings_path, _active_path): (OwnedObjectPath, OwnedObjectPath) =
        reply.body().deserialize()?;
    Ok(settings_path)
}

async fn deactivate_connection(conn: &Connection, active_path: &str) -> zbus::Result<()> {
    let obj = ObjectPath::try_from(active_path)
        .map_err(|e| zbus::Error::Failure(format!("invalid path: {e}")))?;
    conn.call_method(Some(NM), NM_PATH, Some(NM), "DeactivateConnection", &(obj,))
        .await
        .map(|_| ())
}

async fn delete_connection(conn: &Connection, conn_path: &str) -> zbus::Result<()> {
    conn.call_method(Some(NM), conn_path, Some(NM_CONN_IFACE), "Delete", &())
        .await
        .map(|_| ())
}

fn is_permission_error(err: &zbus::Error) -> bool {
    let s = err.to_string().to_ascii_lowercase();
    s.contains("permission") || s.contains("not authorized") || s.contains("accessdenied")
}

/// Maps NetworkManager AccessPoint flags to our simplified security model.
pub fn classify_security(flags: u32, wpa_flags: u32, rsn_flags: u32) -> WifiSecurity {
    let sec = wpa_flags | rsn_flags;
    if sec & AP_SEC_KEY_MGMT_802_1X != 0 {
        WifiSecurity::Enterprise
    } else if rsn_flags & AP_SEC_KEY_MGMT_SAE != 0 && sec & AP_SEC_KEY_MGMT_PSK == 0 {
        WifiSecurity::Sae
    } else if sec != 0 || flags & AP_FLAG_PRIVACY != 0 {
        WifiSecurity::Psk
    } else {
        WifiSecurity::Open
    }
}

fn sort_wifi_networks(list: &mut [WifiNetwork]) {
    list.sort_by(|a, b| {
        let rank = |s: WifiState| match s {
            WifiState::Connected => 0u8,
            WifiState::Connecting => 1,
            WifiState::Idle => 2,
        };
        rank(a.state)
            .cmp(&rank(b.state))
            .then_with(|| {
                a.connection_path
                    .is_none()
                    .cmp(&b.connection_path.is_none())
            })
            .then_with(|| b.strength.cmp(&a.strength))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
}

fn failure_reason_es(reason: u32) -> &'static str {
    match reason {
        NM_REASON_NO_SECRETS => "Contraseña incorrecta",
        NM_REASON_SUPPLICANT_DISCONNECT | NM_REASON_SUPPLICANT_CONFIG_FAILED => "Clave rechazada",
        _ => "No se pudo conectar",
    }
}

async fn properties_stream(
    conn: &Connection,
    iface: &str,
    path: Option<&str>,
) -> zbus::Result<MessageStream> {
    let mut rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(NM)?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .arg(0, iface)?;
    if let Some(path) = path {
        rule = rule.path(path)?;
    }
    MessageStream::for_match_rule(rule.build().to_owned(), conn, Some(16)).await
}

fn changed_keys(msg: &zbus::Message) -> Vec<String> {
    let Ok((_, changed, invalidated)) =
        msg.body()
            .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
    else {
        return Vec::new();
    };
    changed.into_keys().chain(invalidated).collect()
}

/// True when a `PropertiesChanged` signal changes something the status pill shows (not,
/// e.g., `LastScan`, `Bitrate`, or a signal change that keeps the same number of bars).
fn touches_shown_property(msg: &zbus::Message, bars: u8) -> bool {
    const SHOWN: [&str; 8] = [
        "PrimaryConnection",
        "WirelessEnabled",
        "State",
        "ActiveAccessPoint",
        "Strength",
        "Ssid",
        "Id",
        "Type",
    ];
    let Ok((_, changed, invalidated)) =
        msg.body()
            .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
    else {
        return true;
    };
    changed.iter().any(|(k, v)| match k.as_str() {
        "Strength" => u8::try_from(v).map_or(true, |s| signal_bars(s) != bars),
        k => SHOWN.contains(&k),
    }) || invalidated.iter().any(|k| SHOWN.contains(&k.as_str()))
}

/// NetworkManager signal strength (0-100 %) to 1-4 bars.
pub fn signal_bars(strength: u8) -> u8 {
    match strength {
        0..=24 => 1,
        25..=49 => 2,
        50..=74 => 3,
        _ => 4,
    }
}

async fn get<T>(conn: &Connection, path: &str, iface: &str, name: &str) -> Option<T>
where
    T: TryFrom<OwnedValue>,
{
    let reply = conn
        .call_method(
            Some(NM),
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

async fn get_all(
    conn: &Connection,
    path: &str,
    iface: &str,
) -> Option<HashMap<String, OwnedValue>> {
    let reply = conn
        .call_method(
            Some(NM),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(iface,),
        )
        .await
        .ok()?;
    reply.body().deserialize().ok()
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
    fn signal_strength_maps_to_bars() {
        assert_eq!(signal_bars(0), 1);
        assert_eq!(signal_bars(49), 2);
        assert_eq!(signal_bars(74), 3);
        assert_eq!(signal_bars(100), 4);
    }

    #[test]
    fn security_classification_covers_open_psk_sae_and_enterprise() {
        assert_eq!(classify_security(0, 0, 0), WifiSecurity::Open);
        assert_eq!(
            classify_security(AP_FLAG_PRIVACY, 0, AP_SEC_KEY_MGMT_PSK),
            WifiSecurity::Psk
        );
        assert_eq!(
            classify_security(AP_FLAG_PRIVACY, 0, AP_SEC_KEY_MGMT_SAE),
            WifiSecurity::Sae
        );
        // WPA2/WPA3 transition mode prefers PSK for universal compatibility.
        assert_eq!(
            classify_security(
                AP_FLAG_PRIVACY,
                0,
                AP_SEC_KEY_MGMT_PSK | AP_SEC_KEY_MGMT_SAE
            ),
            WifiSecurity::Psk
        );
        assert_eq!(
            classify_security(AP_FLAG_PRIVACY, 0, AP_SEC_KEY_MGMT_802_1X),
            WifiSecurity::Enterprise
        );
    }

    #[test]
    fn wifi_networks_sort_connected_then_saved_then_strength() {
        let mk = |ssid: &str, strength: u8, saved: bool, state: WifiState| WifiNetwork {
            ssid: ssid.into(),
            ap_path: format!("/ap/{ssid}"),
            connection_path: saved.then(|| format!("/conn/{ssid}")),
            active_path: (state != WifiState::Idle).then(|| format!("/active/{ssid}")),
            bars: signal_bars(strength),
            strength,
            security: WifiSecurity::Psk,
            state,
        };
        let mut list = vec![
            mk("Cafe", 95, false, WifiState::Idle),
            mk("Casa", 55, true, WifiState::Idle),
            mk("Oficina", 40, true, WifiState::Connected),
            mk("Vecino", 80, false, WifiState::Idle),
        ];
        sort_wifi_networks(&mut list);
        let names: Vec<&str> = list.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, vec!["Oficina", "Casa", "Cafe", "Vecino"]);
    }
}
