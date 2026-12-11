//! NetworkManager status for the status pill: primary connection kind, Wi-Fi signal bars
//! and whether Wi-Fi is enabled. Event-driven: re-reads only when NetworkManager reports a
//! property change on its root object, the primary connection or the current access point,
//! and emits only when the visible status changes (signal is quantized to 4 bars).

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use isle_core::{NetworkKind, NetworkStatus};
use std::collections::HashMap;
use tracing::{debug, info, warn};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, MatchRule, MessageStream, message::Type as MessageType};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const AP_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";

pub async fn watch_network(sink: EventSink) {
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
    for iface in [
        NM,
        "org.freedesktop.NetworkManager.Connection.Active",
        "org.freedesktop.NetworkManager.Device.Wireless",
    ] {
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
    info!("listening for NetworkManager events");

    let mut last: Option<NetworkStatus> = None;
    loop {
        let (status, watched) = read_status(&conn).await;
        if last.as_ref() != Some(&status) {
            debug!(?status, "network status");
            sink(SystemEvent::Network(status.clone()));
            last = Some(status);
        }
        let ap = watched
            .iter()
            .find(|p| p.as_str().contains("/AccessPoint/"))
            .cloned();
        if ap_stream.as_ref().map(|(p, _)| p) != ap.as_ref() {
            ap_stream = match ap {
                Some(ap) => properties_stream(&conn, AP_IFACE, Some(ap.as_str()))
                    .await
                    .ok()
                    .map(|s| (ap, s)),
                None => None,
            };
        }
        // Sleep until a change that can affect what we show.
        loop {
            let next = match &mut ap_stream {
                Some((_, ap)) => tokio::select! {
                    m = stream.next() => m,
                    m = ap.next() => m,
                },
                None => stream.next().await,
            };
            let Some(Ok(msg)) = next else {
                return;
            };
            let header = msg.header();
            let Some(path) = header.path() else { continue };
            let ours =
                path.as_str() == NM_PATH || watched.iter().any(|w| w.as_str() == path.as_str());
            let bars = last.as_ref().map_or(0, |s| s.bars);
            if ours && touches_shown_property(&msg, bars) {
                break;
            }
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
    let active = "org.freedesktop.NetworkManager.Connection.Active";
    let kind = get::<String>(conn, &primary, active, "Type")
        .await
        .unwrap_or_default();
    status.name = get::<String>(conn, &primary, active, "Id")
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
        let device = get::<Vec<OwnedObjectPath>>(conn, &primary, active, "Devices")
            .await
            .and_then(|d| d.into_iter().next());
        if let Some(device) = device
            && let Some(ap) = get::<OwnedObjectPath>(
                conn,
                &device,
                "org.freedesktop.NetworkManager.Device.Wireless",
                "ActiveAccessPoint",
            )
            .await
            && ap.as_str() != "/"
        {
            let ap_iface = AP_IFACE;
            if let Some(strength) = get::<u8>(conn, &ap, ap_iface, "Strength").await {
                status.bars = signal_bars(strength);
            }
            if let Some(ssid) = get::<Vec<u8>>(conn, &ap, ap_iface, "Ssid").await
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

#[cfg(test)]
mod tests {
    #[test]
    fn signal_strength_maps_to_bars() {
        assert_eq!(super::signal_bars(0), 1);
        assert_eq!(super::signal_bars(49), 2);
        assert_eq!(super::signal_bars(74), 3);
        assert_eq!(super::signal_bars(100), 4);
    }
}
