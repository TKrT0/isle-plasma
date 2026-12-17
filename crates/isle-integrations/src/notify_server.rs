//! Fallback `org.freedesktop.Notifications`, served only when nobody owns the name.
//! Plasma's server lives in the system tray applet: without a Plasma panel nothing owns
//! it, and KNotification apps (Spectacle, Dolphin…) queue their notifications and drop
//! them. While isle serves, this server is the source of notification events (it knows
//! ids and actions and can send `ActionInvoked`); the `BecomeMonitor` connection in
//! `power.rs` only reports `Notify` calls when someone else is the server.

use crate::events::{EventSink, SystemEvent};
use futures_util::StreamExt;
use isle_core::{NotificationRecord, TrayIcon};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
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

/// Largest picture accepted from an app, in bytes.
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Longest side of the thumbnail kept in memory.
const THUMB_PX: u32 = 96;

/// Scales RGBA pixels down to a thumbnail (never up).
fn thumbnail(img: image::RgbaImage) -> TrayIcon {
    let longest = img.width().max(img.height());
    let img = if longest > THUMB_PX {
        image::DynamicImage::ImageRgba8(img)
            .thumbnail(THUMB_PX, THUMB_PX)
            .into_rgba8()
    } else {
        img
    };
    TrayIcon::Pixmap {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    }
}

/// Picture sent inline (`image-data`: width, height, rowstride, alpha, bits, channels,
/// pixels). Anything inconsistent is ignored: the numbers come from the app.
pub fn parse_image_data(hints: &HashMap<String, OwnedValue>) -> TrayIcon {
    type Raw = (i32, i32, i32, bool, i32, i32, Vec<u8>);
    let parse = || -> Option<TrayIcon> {
        let value = ["image-data", "image_data", "icon_data"]
            .iter()
            .find_map(|k| hints.get(*k))?;
        let (w, h, stride, _, bits, channels, data) =
            Raw::try_from(value.try_clone().ok()?).ok()?;
        let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
        let (stride, channels) = (
            usize::try_from(stride).ok()?,
            usize::try_from(channels).ok()?,
        );
        let row = (w as usize).checked_mul(channels)?;
        let needed = stride
            .checked_mul((h as usize).checked_sub(1)?)?
            .checked_add(row)?;
        if w == 0
            || bits != 8
            || !(3..=4).contains(&channels)
            || stride < row
            || data.len() < needed
            || data.len() > MAX_IMAGE_BYTES
        {
            return None;
        }
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            let at = y as usize * stride + x as usize * channels;
            let a = if channels == 4 { data[at + 3] } else { 255 };
            image::Rgba([data[at], data[at + 1], data[at + 2], a])
        });
        Some(thumbnail(img))
    };
    parse().unwrap_or_default()
}

/// Thumbnail of a local picture; `None` if it is not one, is too big or cannot be read.
pub(crate) fn load_thumbnail(path: &str) -> Option<TrayIcon> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    let mut reader = image::ImageReader::open(path).ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.with_guessed_format().ok()?.decode().ok()?;
    // Screenshots are big: shrink before converting the pixel format.
    Some(thumbnail(img.thumbnail(THUMB_PX, THUMB_PX).into_rgba8()))
}

/// First `http(s)` link of a notification body: an `<a href>` or a bare URL.
pub fn first_link(body: &str) -> Option<String> {
    let start = ["https://", "http://"]
        .iter()
        .filter_map(|p| body.find(p))
        .min()?;
    let end = body[start..]
        .find(|c: char| c.is_whitespace() || c.is_control() || "<>\"'".contains(c))
        .map_or(body.len(), |i| start + i);
    let url = body[start..end]
        .replace("&amp;", "&")
        .trim_end_matches(['.', ',', ';', ':', ')', '!', '?'])
        .to_string();
    (url.split_once("://")?.1.len() > 2).then_some(url)
}

/// Alert duration the app asked for, within reason; `None` leaves isle's own.
pub fn alert_timeout(expire_ms: i32) -> Option<Duration> {
    (expire_ms > 0).then(|| Duration::from_millis(expire_ms.clamp(3_000, 15_000) as u64))
}

fn hint_str(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    hints
        .get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

pub enum NotifyCmd {
    Invoke {
        server_id: u32,
        key: String,
        /// Lets the app raise its window (Wayland activation).
        token: Option<String>,
    },
    Reply {
        server_id: u32,
        text: String,
    },
    /// The user dismissed it.
    Close {
        server_id: u32,
    },
}

/// Lets the app thread act on a notification isle's server handed out.
#[derive(Clone)]
pub struct NotifyController {
    tx: mpsc::UnboundedSender<NotifyCmd>,
}

impl NotifyController {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<NotifyCmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    pub fn invoke(&self, server_id: u32, key: String, token: Option<String>) {
        let _ = self.tx.send(NotifyCmd::Invoke {
            server_id,
            key,
            token,
        });
    }

    pub fn reply(&self, server_id: u32, text: String) {
        let _ = self.tx.send(NotifyCmd::Reply { server_id, text });
    }

    pub fn close(&self, server_id: u32) {
        let _ = self.tx.send(NotifyCmd::Close { server_id });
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
    async fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> u32 {
        let replaces = replaces_id != 0;
        let id = if replaces {
            // An id from an earlier server must not be handed out again.
            self.last_id.fetch_max(replaces_id, Ordering::Relaxed);
            replaces_id
        } else {
            self.last_id.fetch_add(1, Ordering::Relaxed) + 1
        };
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let resident = hints
            .get("resident")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false);
        self.live
            .lock()
            .unwrap()
            .insert(id, (sender.clone(), resident));

        let link = first_link(body);
        let summary = crate::power::clean_notification_text(summary);
        let body = crate::power::clean_notification_text(body);
        if summary.is_empty() && body.is_empty() {
            return id;
        }
        let app = match app_name.trim() {
            "" => "Sistema".to_string(),
            name => name.to_string(),
        };
        let mut icon = match app_icon.trim().trim_start_matches("file://") {
            "" => TrayIcon::None,
            name => TrayIcon::Named {
                name: name.to_string(),
                theme_path: String::new(),
            },
        };
        let image = parse_image_data(&hints);
        let urls = parse_urls(&hints);
        let mut picture = match urls.as_slice() {
            [url] => isle_core::file_url_path(url),
            _ => None,
        };
        if let Some(path) =
            hint_str(&hints, "image-path").or_else(|| hint_str(&hints, "image_path"))
        {
            if path.starts_with('/') || path.starts_with("file://") {
                picture = match path.starts_with('/') {
                    true => Some(path),
                    false => isle_core::file_url_path(&path),
                };
            } else if icon == TrayIcon::None {
                icon = TrayIcon::Named {
                    name: path,
                    theme_path: String::new(),
                };
            }
        }
        if image != TrayIcon::None {
            picture = None;
        }
        let actions = pair_actions(&actions);
        let reply_placeholder = actions.iter().find(|(k, _)| k == REPLY_KEY).map(|_| {
            hint_str(&hints, "x-kde-reply-placeholder-text")
                .unwrap_or_else(|| "Escribe una respuesta…".to_string())
        });
        // KDE Connect closes it when the phone stops ringing.
        let call = hint_str(&hints, "x-kde-appname").as_deref() == Some("kdeconnect")
            && hint_str(&hints, "x-kde-eventId").as_deref() == Some("callReceived");
        let record = NotificationRecord {
            app,
            summary,
            body,
            desktop_entry: hint_str(&hints, "desktop-entry"),
            urls,
            actions,
            server_id: Some(id),
            urgent: call || hints.get("urgency").and_then(|v| u8::try_from(v).ok()) == Some(2),
            call,
            timeout: alert_timeout(expire_timeout),
            progress: hints.contains_key("value"),
            link,
            icon,
            image,
            reply_placeholder,
            sender_pid: sender_pid(conn, &sender).await,
            ..Default::default()
        };
        (self.sink)(SystemEvent::Notification {
            record: Box::new(record),
            replaces,
        });
        // Decoding a screenshot takes a while: the alert does not wait for it.
        if let Some(path) = picture {
            let sink = self.sink.clone();
            tokio::task::spawn_blocking(move || {
                if let Some(image) = load_thumbnail(&path) {
                    sink(SystemEvent::NotificationImage {
                        server_id: id,
                        image,
                    });
                }
            });
        }
        id
    }

    async fn close_notification(
        &self,
        id: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        if self.live.lock().unwrap().remove(&id).is_some() {
            (self.sink)(SystemEvent::NotificationGone {
                server_id: id,
                closed: true,
            });
        }
        // Reason 3: closed by a call to CloseNotification.
        let _ = Self::notification_closed(&emitter, id, 3).await;
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec![
            "body",
            "body-markup",
            "body-hyperlinks",
            "actions",
            "inline-reply",
            "icon-static",
            "persistence",
        ]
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

    #[zbus(signal)]
    async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        token: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_replied(
        emitter: &SignalEmitter<'_>,
        id: u32,
        text: &str,
    ) -> zbus::Result<()>;
}

/// Action key of KNotification's inline reply.
pub const REPLY_KEY: &str = "inline-reply";

async fn sender_pid(conn: &zbus::Connection, sender: &str) -> Option<u32> {
    let dbus = DBusProxy::new(conn).await.ok()?;
    let name = zbus::names::BusName::try_from(sender).ok()?;
    dbus.get_connection_unix_process_id(name).await.ok()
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
            Some(cmd) = rx.recv() => {
                let (server_id, dismissed) = match cmd {
                    NotifyCmd::Invoke { server_id, key, token } => {
                        if let Some(token) = token {
                            let _ = Server::activation_token(&emitter, server_id, &token).await;
                        }
                        let _ = Server::action_invoked(&emitter, server_id, &key).await;
                        (server_id, false)
                    }
                    NotifyCmd::Reply { server_id, text } => {
                        let _ = Server::notification_replied(&emitter, server_id, &text).await;
                        (server_id, false)
                    }
                    NotifyCmd::Close { server_id } => (server_id, true),
                };
                // Acting on a `resident` notification keeps it; dismissing it does not.
                let ends = {
                    let mut live = live.lock().unwrap();
                    let ends = live
                        .get(&server_id)
                        .is_some_and(|(_, resident)| dismissed || !*resident);
                    if ends {
                        live.remove(&server_id);
                    }
                    ends
                };
                if ends {
                    // Reason 2: dismissed by the user.
                    let _ = Server::notification_closed(&emitter, server_id, 2).await;
                    sink(SystemEvent::NotificationGone { server_id, closed: true });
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
                    sink(SystemEvent::NotificationGone { server_id: id, closed: false });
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
            Some(SystemEvent::Notification { replaces: true, record }) if record.server_id == Some(first)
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
            Some(SystemEvent::Notification { record, .. })
                if record.server_id == Some(id)
                    && record.sender_pid == Some(std::process::id())
                    && record.actions == vec![("annotate".to_string(), "Anotar".to_string())]
        ));
        let mut tokens = proxy.receive_signal("ActivationToken").await.unwrap();
        ctrl.invoke(id, "annotate".to_string(), Some("tok".to_string()));
        let token = tokens.next().await.unwrap();
        assert_eq!(
            token.body().deserialize::<(u32, String)>().unwrap(),
            (id, "tok".to_string())
        );
        let msg = invoked.next().await.unwrap();
        assert!(token.primary_header().serial_num() < msg.primary_header().serial_num());
        assert_eq!(
            msg.body().deserialize::<(u32, String)>().unwrap(),
            (id, "annotate".to_string())
        );
        let msg = closed.next().await.unwrap();
        assert_eq!(msg.body().deserialize::<(u32, u32)>().unwrap(), (id, 2));
    }

    #[tokio::test]
    #[ignore = "needs a private session bus"]
    async fn reply_and_dismiss_reach_the_app() {
        let (_seen, ctrl, app) = start().await;
        let proxy = zbus::Proxy::new(&app, NAME, PATH, NAME).await.unwrap();
        let mut replied = proxy.receive_signal("NotificationReplied").await.unwrap();
        let mut closed = proxy.receive_signal("NotificationClosed").await.unwrap();
        let first = notify(&app, 0, &["inline-reply", "Responder"]).await;
        ctrl.reply(first, "voy".to_string());
        let msg = replied.next().await.unwrap();
        assert_eq!(
            msg.body().deserialize::<(u32, String)>().unwrap(),
            (first, "voy".to_string())
        );
        closed.next().await.unwrap();
        let second = notify(&app, 0, &[]).await;
        ctrl.close(second);
        let msg = closed.next().await.unwrap();
        assert_eq!(msg.body().deserialize::<(u32, u32)>().unwrap(), (second, 2));
    }

    #[test]
    fn finds_only_web_links() {
        assert_eq!(
            first_link("ver <a href=\"https://x.org/a?b=1&amp;c=2\">esto</a>").as_deref(),
            Some("https://x.org/a?b=1&c=2")
        );
        assert_eq!(
            first_link("en http://a.io/b.").as_deref(),
            Some("http://a.io/b")
        );
        assert_eq!(first_link("<a href=\"javascript:x()\">no</a>"), None);
        assert_eq!(first_link("https://"), None);
    }

    #[test]
    fn clamps_the_requested_duration() {
        assert_eq!(alert_timeout(1), Some(Duration::from_secs(3)));
        assert_eq!(alert_timeout(60_000), Some(Duration::from_secs(15)));
        assert_eq!(alert_timeout(-1), None);
        assert_eq!(alert_timeout(0), None);
    }

    #[test]
    fn rejects_inconsistent_pictures() {
        let parse = |w: i32, h: i32, stride: i32, channels: i32, len: usize| {
            let v = Value::from((w, h, stride, channels == 4, 8i32, channels, vec![7u8; len]));
            let hints =
                HashMap::from([("image-data".to_string(), OwnedValue::try_from(v).unwrap())]);
            parse_image_data(&hints)
        };
        // The last row may come without its padding.
        assert!(matches!(
            parse(2, 2, 8, 3, 14),
            TrayIcon::Pixmap {
                width: 2,
                height: 2,
                ..
            }
        ));
        assert_eq!(parse(2, 2, 4, 3, 64), TrayIcon::None, "short rowstride");
        assert_eq!(parse(-2, 2, 8, 4, 64), TrayIcon::None, "negative size");
        assert_eq!(parse(2, 2, 8, 4, 10), TrayIcon::None, "short data");
        assert_eq!(parse(i32::MAX, i32::MAX, i32::MAX, 4, 10), TrayIcon::None);
        assert_eq!(parse(0, 0, 0, 4, 0), TrayIcon::None);
        assert_eq!(parse_image_data(&HashMap::new()), TrayIcon::None);
    }
}
