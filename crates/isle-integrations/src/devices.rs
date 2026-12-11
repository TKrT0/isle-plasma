//! Phase 8.5 watchers: keyboard layouts, KDE Connect phone battery, removable drives and
//! camera use. Each one is optional (no service → nothing shown) and wakes only on events.

use crate::control::{get_prop, owner_rule, prop, subscribe};
use crate::events::{EventSink, SystemEvent};
use futures_util::{FutureExt, StreamExt};
use isle_core::{PhoneStatus, UsbDrive};
use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, MatchRule, message::Type as MessageType};

const KEYBOARD: &str = "org.kde.keyboard";
const KDECONNECT: &str = "org.kde.kdeconnect";
const UDISKS: &str = "org.freedesktop.UDisks2";

/// Signal `member` from `sender`; with `arg0`, only when the first argument matches
/// (the interface name of a PropertiesChanged).
fn member_rule(
    sender: &'static str,
    member: &'static str,
    arg0: Option<&'static str>,
) -> zbus::Result<MatchRule<'static>> {
    let mut b = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(sender)?
        .member(member)?;
    if let Some(arg) = arg0 {
        b = b.arg(0, arg)?;
    }
    Ok(b.build())
}

/// Re-reads with `read` on start, on every signal named in `members` and when `sender`
/// changes owner, and emits when the result changes. Only named signals: services such
/// as KDE Connect send chatty ones (the phone's media position every couple of seconds).
async fn watch_service<T, F, Fut>(
    conn: Connection,
    sender: &'static str,
    members: &[(&'static str, Option<&'static str>)],
    read: F,
    emit: impl Fn(T) -> SystemEvent,
    sink: EventSink,
) where
    T: PartialEq + Clone,
    F: Fn(Connection) -> Fut,
    Fut: Future<Output = T>,
{
    let mut streams = Vec::new();
    let rules = members
        .iter()
        .map(|(member, arg0)| member_rule(sender, member, *arg0))
        .chain([owner_rule(sender)]);
    for rule in rules {
        match subscribe(&conn, rule).await {
            Some(s) => streams.push(s),
            None => return,
        }
    }
    let mut stream = futures_util::stream::select_all(streams);
    let mut last: Option<T> = None;
    loop {
        let now = read(conn.clone()).await;
        if last.as_ref() != Some(&now) {
            sink(emit(now.clone()));
            last = Some(now);
        }
        if stream.next().await.is_none() {
            return;
        }
        // Signals come in bursts (a phone reconnecting, a drive mounting): settle first.
        tokio::time::sleep(Duration::from_millis(150)).await;
        while let Some(Some(_)) = stream.next().now_or_never() {}
    }
}

// ── Keyboard layouts ──

pub async fn watch_keyboard(sink: EventSink) {
    let Ok(conn) = Connection::session().await else {
        return;
    };
    watch_service(
        conn,
        KEYBOARD,
        &[("layoutChanged", None), ("layoutListChanged", None)],
        read_keyboard,
        |(layouts, current)| SystemEvent::KeyboardLayouts { layouts, current },
        sink,
    )
    .await;
}

async fn read_keyboard(conn: Connection) -> (Vec<String>, usize) {
    let call = |method: &'static str| {
        let conn = conn.clone();
        async move {
            conn.call_method(
                Some(KEYBOARD),
                "/Layouts",
                Some("org.kde.KeyboardLayouts"),
                method,
                &(),
            )
            .await
        }
    };
    let layouts: Vec<(String, String, String)> = match call("getLayoutsList").await {
        Ok(r) => r.body().deserialize().unwrap_or_default(),
        Err(_) => return (Vec::new(), 0),
    };
    let current: u32 = match call("getLayout").await {
        Ok(r) => r.body().deserialize().unwrap_or(0),
        Err(_) => 0,
    };
    let names = layouts
        .into_iter()
        .map(|(short, variant, _)| layout_label(&short, &variant))
        .collect();
    (names, current as usize)
}

/// "us" → "US", "es" + "cat" → "ES·cat".
fn layout_label(short: &str, variant: &str) -> String {
    let base = short.to_uppercase();
    if variant.is_empty() {
        base
    } else {
        format!("{base}·{variant}")
    }
}

pub(crate) async fn set_keyboard_layout(conn: &Connection, index: u32) -> zbus::Result<()> {
    conn.call_method(
        Some(KEYBOARD),
        "/Layouts",
        Some("org.kde.KeyboardLayouts"),
        "setLayout",
        &(index,),
    )
    .await
    .map(|_| ())
}

// ── KDE Connect ──

pub async fn watch_phone(sink: EventSink) {
    let Ok(conn) = Connection::session().await else {
        return;
    };
    let members = [
        ("refreshed", None),
        ("reachableChanged", None),
        ("pairStateChanged", None),
        ("deviceAdded", None),
        ("deviceRemoved", None),
        ("deviceVisibilityChanged", None),
        ("deviceListChanged", None),
    ];
    watch_service(
        conn,
        KDECONNECT,
        &members,
        read_phone,
        SystemEvent::Phone,
        sink,
    )
    .await;
}

/// First reachable paired device that reports a battery.
async fn read_phone(conn: Connection) -> Option<PhoneStatus> {
    let ids: Vec<String> = conn
        .call_method(
            Some(KDECONNECT),
            "/modules/kdeconnect",
            Some("org.kde.kdeconnect.daemon"),
            "devices",
            &(true, true),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    for id in ids {
        let path = format!("/modules/kdeconnect/devices/{id}");
        let battery = format!("{path}/battery");
        let iface = "org.kde.kdeconnect.device.battery";
        if get_prop::<bool>(&conn, KDECONNECT, &battery, iface, "hasBattery").await != Some(true) {
            continue;
        }
        let Some(charge) = get_prop::<i32>(&conn, KDECONNECT, &battery, iface, "charge").await
        else {
            continue;
        };
        let charging = get_prop::<bool>(&conn, KDECONNECT, &battery, iface, "isCharging")
            .await
            .unwrap_or(false);
        let name = get_prop::<String>(
            &conn,
            KDECONNECT,
            &path,
            "org.kde.kdeconnect.device",
            "name",
        )
        .await
        .unwrap_or_else(|| "Móvil".into());
        return Some(PhoneStatus {
            name,
            percent: charge.clamp(0, 100) as u8,
            charging,
        });
    }
    None
}

// ── Removable drives (UDisks2) ──

type Managed = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub async fn watch_usb(sink: EventSink) {
    let Ok(conn) = Connection::system().await else {
        return;
    };
    let members = [
        ("InterfacesAdded", None),
        ("InterfacesRemoved", None),
        ("PropertiesChanged", Some(FS_IFACE)),
    ];
    watch_service(conn, UDISKS, &members, read_usb, SystemEvent::Usb, sink).await;
}

async fn read_usb(conn: Connection) -> Vec<UsbDrive> {
    let Ok(reply) = conn
        .call_method(
            Some(UDISKS),
            "/org/freedesktop/UDisks2",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
    else {
        return Vec::new();
    };
    let objects: Managed = reply.body().deserialize().unwrap_or_default();
    usb_drives(&objects)
}

fn usb_drives(objects: &Managed) -> Vec<UsbDrive> {
    let mut out = Vec::new();
    for (path, ifaces) in objects {
        let (Some(block), Some(fs)) = (
            ifaces.get("org.freedesktop.UDisks2.Block"),
            ifaces.get("org.freedesktop.UDisks2.Filesystem"),
        ) else {
            continue;
        };
        if prop::<bool>(block, "HintIgnore").unwrap_or(false) {
            continue;
        }
        let Some(drive_path) = prop::<OwnedObjectPath>(block, "Drive") else {
            continue;
        };
        let Some(drive) = objects
            .get(&drive_path)
            .and_then(|d| d.get("org.freedesktop.UDisks2.Drive"))
        else {
            continue;
        };
        let removable = prop::<bool>(drive, "Removable").unwrap_or(false)
            || prop::<String>(drive, "ConnectionBus").is_some_and(|b| b == "usb");
        if !removable {
            continue;
        }
        let label = prop::<String>(block, "IdLabel")
            .filter(|l| !l.is_empty())
            .or_else(|| prop::<String>(drive, "Model").filter(|m| !m.is_empty()))
            .unwrap_or_else(|| "Unidad USB".into());
        let mount_point = prop::<Vec<Vec<u8>>>(fs, "MountPoints")
            .and_then(|m| m.into_iter().next())
            .map(|bytes| {
                String::from_utf8_lossy(bytes.split(|b| *b == 0).next().unwrap_or(&[])).into_owned()
            });
        out.push(UsbDrive {
            key: path.to_string(),
            label,
            mount_point,
        });
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

const FS_IFACE: &str = "org.freedesktop.UDisks2.Filesystem";

pub(crate) async fn open_usb(conn: &Connection, block: &str) -> zbus::Result<()> {
    let options: HashMap<&str, zbus::zvariant::Value> = HashMap::new();
    let mounted: Option<Vec<Vec<u8>>> =
        get_prop(conn, UDISKS, block, FS_IFACE, "MountPoints").await;
    let mount = match mounted.and_then(|m| m.into_iter().next()) {
        Some(bytes) => {
            String::from_utf8_lossy(bytes.split(|b| *b == 0).next().unwrap_or(&[])).into_owned()
        }
        None => conn
            .call_method(Some(UDISKS), block, Some(FS_IFACE), "Mount", &(options,))
            .await?
            .body()
            .deserialize::<String>()?,
    };
    let _ = std::process::Command::new("xdg-open").arg(mount).spawn();
    Ok(())
}

pub(crate) async fn eject_usb(conn: &Connection, block: &str) -> zbus::Result<()> {
    let options = || HashMap::<&str, zbus::zvariant::Value>::new();
    let mounted: Option<Vec<Vec<u8>>> =
        get_prop(conn, UDISKS, block, FS_IFACE, "MountPoints").await;
    if mounted.is_some_and(|m| !m.is_empty()) {
        conn.call_method(
            Some(UDISKS),
            block,
            Some(FS_IFACE),
            "Unmount",
            &(options(),),
        )
        .await?;
    }
    let drive: Option<OwnedObjectPath> = get_prop(
        conn,
        UDISKS,
        block,
        "org.freedesktop.UDisks2.Block",
        "Drive",
    )
    .await;
    if let Some(drive) = drive {
        let iface = Some("org.freedesktop.UDisks2.Drive");
        // PowerOff is the safe-removal for USB; card readers only support Eject.
        if conn
            .call_method(
                Some(UDISKS),
                drive.as_str(),
                iface,
                "PowerOff",
                &(options(),),
            )
            .await
            .is_err()
        {
            let _ = conn
                .call_method(Some(UDISKS), drive.as_str(), iface, "Eject", &(options(),))
                .await;
        }
    }
    Ok(())
}

// ── Camera ──

/// Watches /dev/video* opens and closes (inotify, on the tokio reactor: no extra thread),
/// then checks whether any process still holds one. /dev itself is watched for new
/// device nodes, so a webcam plugged in later is followed too.
pub async fn watch_camera(sink: EventSink) {
    use inotify::{Inotify, WatchMask};
    let Ok(inotify) = Inotify::init() else {
        return;
    };
    let Ok(dev_dir) = inotify.watches().add("/dev", WatchMask::CREATE) else {
        return;
    };
    let mask = WatchMask::OPEN | WatchMask::CLOSE;
    for entry in std::fs::read_dir("/dev").into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with("video") {
            let _ = inotify.watches().add(entry.path(), mask);
        }
    }
    let Ok(mut events) = inotify.into_event_stream([0u8; 1024]) else {
        return;
    };
    let mut last = None;
    loop {
        let in_use = tokio::task::spawn_blocking(camera_in_use)
            .await
            .unwrap_or(false);
        if last != Some(in_use) {
            sink(SystemEvent::CameraInUse(in_use));
            last = Some(in_use);
        }
        // Wait for an open/close on a camera; new nodes in /dev only add a watch.
        loop {
            let Some(Ok(event)) = events.next().await else {
                return;
            };
            if event.wd != dev_dir {
                break;
            }
            if let Some(name) = event.name.as_ref().and_then(|n| n.to_str())
                && name.starts_with("video")
            {
                let _ = events.watches().add(format!("/dev/{name}"), mask);
            }
        }
        // PipeWire probes devices with quick open/close pairs: let them pass.
        tokio::time::sleep(Duration::from_millis(400)).await;
        while let Some(Some(_)) = events.next().now_or_never() {}
    }
}

fn camera_in_use() -> bool {
    let me = std::process::id().to_string();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return false;
    };
    for proc in procs.flatten() {
        let name = proc.file_name();
        let name = name.to_string_lossy();
        if !name.bytes().all(|b| b.is_ascii_digit()) || name == me {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(proc.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            if std::fs::read_link(fd.path())
                .is_ok_and(|t| t.to_string_lossy().starts_with("/dev/video"))
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn ov(v: Value<'_>) -> OwnedValue {
        v.try_to_owned().unwrap()
    }

    #[test]
    fn finds_removable_filesystems_only() {
        let mut objects: Managed = HashMap::new();
        let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
        let drive = |removable: bool, bus: &str| {
            let mut d = HashMap::new();
            d.insert("Removable".into(), ov(Value::from(removable)));
            d.insert("ConnectionBus".into(), ov(Value::from(bus)));
            d.insert("Model".into(), ov(Value::from("Cruzer")));
            HashMap::from([("org.freedesktop.UDisks2.Drive".to_string(), d)])
        };
        objects.insert(path("/d/usb"), drive(false, "usb"));
        objects.insert(path("/d/nvme"), drive(false, ""));
        let block = |drive: &str, label: &str, mount: Option<&str>| {
            let mut b = HashMap::new();
            b.insert("Drive".into(), ov(Value::from(path(drive))));
            b.insert("IdLabel".into(), ov(Value::from(label)));
            let mut f = HashMap::new();
            let mounts: Vec<Vec<u8>> = mount
                .map(|m| vec![[m.as_bytes(), &[0]].concat()])
                .unwrap_or_default();
            f.insert("MountPoints".into(), ov(Value::from(mounts)));
            HashMap::from([
                ("org.freedesktop.UDisks2.Block".to_string(), b),
                ("org.freedesktop.UDisks2.Filesystem".to_string(), f),
            ])
        };
        objects.insert(
            path("/b/sdb1"),
            block("/d/usb", "", Some("/run/media/x/KEY")),
        );
        objects.insert(path("/b/nvme0n1p2"), block("/d/nvme", "root", Some("/")));
        let drives = usb_drives(&objects);
        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].label, "Cruzer");
        assert_eq!(drives[0].mount_point.as_deref(), Some("/run/media/x/KEY"));
        assert_eq!(layout_label("es", "cat"), "ES·cat");
    }
}
