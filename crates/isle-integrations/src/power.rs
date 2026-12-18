use crate::clipboard::{ClipboardController, watch_klipper_clipboard};
use crate::events::{EventSink, SystemEvent};
use crate::recorder::{RecorderController, run_recorder_loop};
use futures_util::StreamExt;
use isle_core::{BatteryChargeState, BatteryStatus, NotificationRecord, RecorderConfig};
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tracing::{debug, info, warn};
use zbus::zvariant::OwnedValue;
use zbus::{Connection, MessageStream, message::Type as MessageType, proxy};

#[proxy(
    interface = "org.kde.ScreenBrightness",
    default_service = "org.kde.ScreenBrightness",
    default_path = "/org/kde/ScreenBrightness"
)]
trait ScreenBrightness {
    #[zbus(property, name = "DisplaysDBusNames")]
    fn displays_dbus_names(&self) -> zbus::Result<Vec<String>>;

    #[zbus(signal)]
    fn brightness_changed(
        &self,
        display_name: &str,
        brightness: i32,
        source_client_name: &str,
        source_client_context: &str,
    ) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.kde.ScreenBrightness.Display",
    default_service = "org.kde.ScreenBrightness"
)]
trait ScreenBrightnessDisplay {
    #[zbus(property)]
    fn brightness(&self) -> zbus::Result<i32>;

    #[zbus(property)]
    fn max_brightness(&self) -> zbus::Result<i32>;
}

#[proxy(
    interface = "org.freedesktop.UPower.Device",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower/devices/DisplayDevice"
)]
trait UPowerDisplayDevice {
    #[zbus(property)]
    fn is_present(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn percentage(&self) -> zbus::Result<f64>;

    #[zbus(property)]
    fn state(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn time_to_empty(&self) -> zbus::Result<i64>;

    #[zbus(property)]
    fn time_to_full(&self) -> zbus::Result<i64>;
}

/// Minutes left (to empty while discharging, to full while charging), in 5 minute steps so
/// the Control tab does not redraw for every UPower estimate.
fn battery_minutes(state: BatteryChargeState, to_empty: i64, to_full: i64) -> Option<u32> {
    let secs = match state {
        BatteryChargeState::Discharging => to_empty,
        BatteryChargeState::Charging => to_full,
        _ => 0,
    };
    (secs > 0).then(|| (((secs as f64 / 60.0) / 5.0).round() as u32 * 5).max(5))
}

#[derive(Debug, Clone)]
pub struct RuntimeMonitorOptions {
    pub osd_enabled: bool,
    pub notifications_enabled: bool,
    pub downloads_enabled: bool,
    pub shortcut_enabled: bool,
    pub clipboard_enabled: bool,
    pub klipper_seed_only: bool,
    pub recorder: RecorderConfig,
}

/// Async pipe I/O executor backed by the shared `isle-runtime` Tokio thread.
/// Eliminates spawning a new OS thread per clipboard copy/paste and enforces hard timeouts.
#[derive(Clone)]
pub struct AsyncPipeIo {
    handle: Option<tokio::runtime::Handle>,
}

impl AsyncPipeIo {
    pub fn read_pipe_bounded<F>(&self, fd: OwnedFd, max_bytes: usize, timeout: Duration, on_done: F)
    where
        F: FnOnce(Option<Vec<u8>>) + Send + 'static,
    {
        let Some(handle) = &self.handle else {
            on_done(None);
            return;
        };
        handle.spawn(async move {
            use tokio::io::AsyncReadExt;
            let Ok(rx) = tokio::net::unix::pipe::Receiver::from_owned_fd(fd) else {
                on_done(None);
                return;
            };
            let mut limited = rx.take((max_bytes + 1) as u64);
            let mut buf = Vec::new();
            match tokio::time::timeout(timeout, limited.read_to_end(&mut buf)).await {
                Ok(Ok(_)) if !buf.is_empty() && buf.len() <= max_bytes => on_done(Some(buf)),
                _ => on_done(None),
            }
        });
    }

    pub fn write_pipe_all(&self, fd: OwnedFd, data: Arc<Vec<u8>>, timeout: Duration) {
        let Some(handle) = &self.handle else {
            return;
        };
        handle.spawn(async move {
            use tokio::io::AsyncWriteExt;
            let Ok(mut tx) = tokio::net::unix::pipe::Sender::from_owned_fd(fd) else {
                return;
            };
            let _ = tokio::time::timeout(timeout, tx.write_all(&data)).await;
        });
    }
}

/// Spawns a single lightweight Tokio runtime thread hosting all enabled async monitors:
/// - PowerDevil ScreenBrightness (when `osd_enabled`)
/// - D-Bus BecomeMonitor (KDE osdService + freedesktop Notifications, gated by module flags)
/// - UPower Battery
/// - KDE Klipper Clipboard History (seed-only when native Wayland clipboard is active)
/// - OBS WebSocket / Local Screen Recorder
pub fn spawn_runtime_monitors(
    opts: RuntimeMonitorOptions,
    sink: EventSink,
) -> (
    ClipboardController,
    RecorderController,
    AsyncPipeIo,
    crate::control::ControlController,
    crate::tray::TrayController,
    crate::notify_server::NotifyController,
) {
    let (clipboard_ctrl, clipboard_rx) = ClipboardController::new();
    let (notify_ctrl, notify_rx) = crate::notify_server::NotifyController::new();
    let (control_ctrl, control_rx) = crate::control::ControlController::new();
    let (net_tx, net_rx) = tokio::sync::mpsc::unbounded_channel();
    let (bt_tx, bt_rx) = tokio::sync::mpsc::unbounded_channel();
    let (tray_ctrl, tray_rx) = crate::tray::TrayController::new();
    let (recorder_ctrl, recorder_rx) = RecorderController::new_channel();

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            warn!("failed to create tokio runtime for background monitors: {err}");
            return (
                clipboard_ctrl,
                recorder_ctrl,
                AsyncPipeIo { handle: None },
                control_ctrl,
                tray_ctrl,
                notify_ctrl,
            );
        }
    };
    let pipe_io = AsyncPipeIo {
        handle: Some(rt.handle().clone()),
    };

    thread::Builder::new()
        .name("isle-runtime".to_string())
        .spawn(move || {
            rt.block_on(async move {
                let sink_b = sink.clone();
                let sink_m = sink.clone();
                let sink_p = sink.clone();
                let sink_c = sink.clone();
                let sink_n = sink.clone();
                let sink_d = sink.clone();
                let sink_k = sink.clone();
                tokio::join!(
                    crate::network::watch_network(sink_n, net_rx),
                    crate::bluetooth::watch_bluetooth(sink.clone(), bt_rx),
                    crate::control::watch_night_light(sink.clone()),
                    crate::control::watch_power_profile(sink.clone()),
                    crate::control::watch_activities(sink.clone()),
                    crate::config_watch::watch_config(sink.clone()),
                    crate::devices::watch_keyboard(sink.clone()),
                    crate::devices::watch_phone(sink.clone()),
                    crate::devices::watch_gadgets(sink.clone()),
                    crate::devices::watch_usb(sink.clone()),
                    crate::devices::watch_camera(sink.clone()),
                    crate::control::run_control_loop(control_rx, net_tx, bt_tx, sink.clone()),
                    crate::jobs::serve_jobs(sink.clone()),
                    crate::tray::run_tray(sink.clone(), tray_rx),
                    async move {
                        if opts.osd_enabled {
                            watch_screen_brightness(sink_b).await;
                        }
                    },
                    async move {
                        if opts.osd_enabled || opts.notifications_enabled {
                            watch_kde_dbus_monitor(
                                sink_m,
                                opts.osd_enabled,
                                opts.notifications_enabled.then_some(notify_rx),
                            )
                            .await;
                        }
                    },
                    watch_upower_battery(sink_p),
                    async move {
                        if opts.downloads_enabled {
                            crate::downloads::watch_downloads(sink_d).await;
                        }
                    },
                    async move {
                        if opts.shortcut_enabled {
                            crate::shortcut::watch_shortcut(sink_k).await;
                        }
                    },
                    async move {
                        if opts.clipboard_enabled {
                            watch_klipper_clipboard(sink_c, clipboard_rx, opts.klipper_seed_only)
                                .await;
                        }
                    },
                    run_recorder_loop(opts.recorder, sink, recorder_rx),
                );
            });
        })
        .expect("failed to spawn isle-runtime thread");

    (
        clipboard_ctrl,
        recorder_ctrl,
        pipe_io,
        control_ctrl,
        tray_ctrl,
        notify_ctrl,
    )
}

/// Spawns a single lightweight Tokio runtime thread hosting only the D-Bus listeners.
pub fn spawn_dbus_monitors(sink: EventSink) -> ClipboardController {
    let (clipboard_ctrl, clipboard_rx) = ClipboardController::new();

    thread::Builder::new()
        .name("isle-dbus".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    warn!("failed to create tokio runtime for D-Bus monitors: {err}");
                    return;
                }
            };

            rt.block_on(async move {
                let sink_b = sink.clone();
                let sink_m = sink.clone();
                let sink_p = sink.clone();
                let sink_c = sink;
                tokio::join!(
                    watch_screen_brightness(sink_b),
                    watch_kde_dbus_monitor(
                        sink_m,
                        true,
                        Some(crate::notify_server::NotifyController::new().1),
                    ),
                    watch_upower_battery(sink_p),
                    watch_klipper_clipboard(sink_c, clipboard_rx, false),
                );
            });
        })
        .expect("failed to spawn isle-dbus thread");

    clipboard_ctrl
}

/// Monitors incoming D-Bus method calls on a dedicated `BecomeMonitor` connection:
/// 1. `org.kde.osdService` -> guarantees Volume & Brightness OSD feedback even at 100% / 0%.
/// 2. `org.freedesktop.Notifications::Notify` -> non-invasive Monitor Mode alongside Plasma.
async fn watch_kde_dbus_monitor(
    sink: EventSink,
    watch_osd: bool,
    notify_rx: Option<tokio::sync::mpsc::UnboundedReceiver<crate::notify_server::NotifyCmd>>,
) {
    let watch_notifications = notify_rx.is_some();
    let conn = match Connection::session().await {
        Ok(c) => c,
        Err(err) => {
            warn!("session D-Bus unavailable for monitor: {err}");
            return;
        }
    };

    let mut rules: Vec<&str> = Vec::with_capacity(2);
    if watch_osd {
        rules.push("type='method_call',interface='org.kde.osdService'");
    }
    if watch_notifications {
        rules.push("type='method_call',interface='org.freedesktop.Notifications',member='Notify'");
    }
    if rules.is_empty() {
        return;
    }
    let call_res = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus.Monitoring"),
            "BecomeMonitor",
            &(rules, 0u32),
        )
        .await;

    if let Err(err) = call_res {
        warn!("BecomeMonitor failed: {err}");
        return;
    }

    info!("D-Bus monitor active (org.kde.osdService + org.freedesktop.Notifications)");
    if let Some(rx) = notify_rx {
        tokio::spawn(crate::notify_server::serve_if_missing(sink.clone(), rx));
    }

    let mut stream = MessageStream::from(&conn);
    while let Some(msg_res) = stream.next().await {
        let Ok(msg) = msg_res else {
            continue;
        };
        let header = msg.header();
        if header.message_type() != MessageType::MethodCall {
            continue;
        }
        let Some(iface) = header.interface() else {
            continue;
        };
        let Some(member) = header.member() else {
            continue;
        };

        let body = msg.body();
        match (iface.as_str(), member.as_str()) {
            ("org.kde.osdService", "volumeChanged") => {
                let parsed = body
                    .deserialize::<(i32, i32)>()
                    .map(|(p, max)| (p, max.max(100)))
                    .or_else(|_| body.deserialize::<i32>().map(|p| (p, 100)));
                if let Ok((raw_pct, max_pct)) = parsed {
                    let pct = raw_pct.clamp(0, max_pct) as u8;
                    let muted = raw_pct <= 0;
                    debug!(percent = pct, muted, "osdService.volumeChanged intercepted");
                    sink(SystemEvent::Volume {
                        percent: pct,
                        muted,
                        show_osd: true,
                    });
                }
            }
            ("org.kde.osdService", "microphoneVolumeChanged") => {
                let parsed = body
                    .deserialize::<(i32, i32)>()
                    .map(|(p, _)| p)
                    .or_else(|_| body.deserialize::<i32>());
                if let Ok(raw_pct) = parsed {
                    let muted = raw_pct <= 0;
                    debug!(
                        raw_pct,
                        muted, "osdService.microphoneVolumeChanged intercepted"
                    );
                    sink(SystemEvent::MicMute {
                        muted,
                        show_osd: true,
                    });
                }
            }
            ("org.kde.osdService", "microphoneMuteChanged") => {
                if let Ok(muted) = body.deserialize::<bool>() {
                    debug!(muted, "osdService.microphoneMuteChanged intercepted");
                    sink(SystemEvent::MicMute {
                        muted,
                        show_osd: true,
                    });
                }
            }
            ("org.kde.osdService", "brightnessChanged") => {
                if let Ok(raw_pct) = body.deserialize::<i32>() {
                    let pct = raw_pct.clamp(0, 100) as u8;
                    debug!(percent = pct, "osdService.brightnessChanged intercepted");
                    sink(SystemEvent::Brightness {
                        percent: pct,
                        show_osd: true,
                    });
                }
            }
            ("org.kde.osdService", "screenBrightnessChanged") => {
                // Plasma 6.8 exact signature: issi(iiii)
                let parsed = body
                    .deserialize::<(i32, String, String, i32, (i32, i32, i32, i32))>()
                    .map(|(p, _, _, _, _)| p)
                    .or_else(|_| {
                        body.deserialize::<(i32, String, String)>()
                            .map(|(p, _, _)| p)
                    });
                if let Ok(raw_pct) = parsed {
                    let pct = raw_pct.clamp(0, 100) as u8;
                    debug!(
                        percent = pct,
                        "osdService.screenBrightnessChanged intercepted"
                    );
                    sink(SystemEvent::Brightness {
                        percent: pct,
                        show_osd: true,
                    });
                }
            }
            ("org.freedesktop.Notifications", "Notify") => {
                // Freedesktop Notify signature: susssasa{sv}i
                type NotifyArgs = (
                    String,
                    u32,
                    String,
                    String,
                    String,
                    Vec<String>,
                    HashMap<String, OwnedValue>,
                    i32,
                );
                if let Ok((
                    app_name,
                    _replaces,
                    _icon,
                    summary,
                    body_raw,
                    _actions,
                    hints,
                    _timeout,
                )) = body.deserialize::<NotifyArgs>()
                {
                    let app = if app_name.trim().is_empty() {
                        "Sistema".to_string()
                    } else {
                        app_name.trim().to_string()
                    };
                    let clean_summary = clean_notification_text(&summary);
                    let clean_body = clean_notification_text(&body_raw);
                    if crate::notify_server::monitor_should_report()
                        && (!clean_summary.is_empty() || !clean_body.is_empty())
                    {
                        debug!(%app, summary = %clean_summary, "notification intercepted (monitor mode)");
                        let desktop_entry = hints
                            .get("desktop-entry")
                            .and_then(|v| <&str>::try_from(v).ok())
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(str::to_string);
                        sink(SystemEvent::Notification {
                            record: Box::new(isle_core::NotificationRecord {
                                app,
                                summary: clean_summary,
                                body: clean_body,
                                desktop_entry,
                                urls: crate::notify_server::parse_urls(&hints),
                                ..Default::default()
                            }),
                            replaces: false,
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

/// Strips basic HTML markup (`<b>`, `<i>`, `<br>`, `<a ...>`) and common entities from notification bodies.
pub fn clean_notification_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            '\n' | '\r' | '\t' if !in_tag => out.push(' '),
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let unescaped = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    unescaped.split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn watch_screen_brightness(sink: EventSink) {
    let conn = match Connection::session().await {
        Ok(c) => c,
        Err(err) => {
            warn!("session D-Bus unavailable for brightness: {err}");
            return;
        }
    };

    let proxy = match ScreenBrightnessProxy::new(&conn).await {
        Ok(p) => p,
        Err(err) => {
            warn!("failed to create ScreenBrightness proxy: {err}");
            return;
        }
    };

    let mut max_cache: HashMap<String, i32> = HashMap::new();

    // Seed initial display brightness silently (no OSD on startup)
    if let Ok(displays) = proxy.displays_dbus_names().await {
        for name in displays {
            if let Some((cur, max)) = read_display_brightness(&conn, &name).await {
                max_cache.insert(name.clone(), max);
                let percent = ratio_percent(cur, max);
                debug!(display = %name, percent, "initial screen brightness");
                sink(SystemEvent::Brightness {
                    percent,
                    show_osd: false,
                });
                break;
            }
        }
    }

    let mut stream = match proxy.receive_brightness_changed().await {
        Ok(s) => s,
        Err(err) => {
            warn!("failed to subscribe to ScreenBrightness.BrightnessChanged: {err}");
            return;
        }
    };

    info!("listening for KDE PowerDevil brightness changes");

    while let Some(signal) = stream.next().await {
        let Ok(args) = signal.args() else {
            continue;
        };
        let display_name = args.display_name.to_string();
        let max = if let Some(&cached) = max_cache.get(&display_name) {
            cached
        } else if let Some((_, m)) = read_display_brightness(&conn, &display_name).await {
            max_cache.insert(display_name.clone(), m);
            m
        } else {
            100
        };

        let percent = ratio_percent(args.brightness, max);
        debug!(display = %display_name, percent, "brightness changed");
        sink(SystemEvent::Brightness {
            percent,
            show_osd: true,
        });
    }
}

async fn read_display_brightness(conn: &Connection, display_name: &str) -> Option<(i32, i32)> {
    let path = format!("/org/kde/ScreenBrightness/{display_name}");
    let display = ScreenBrightnessDisplayProxy::builder(conn)
        .path(path)
        .ok()?
        .build()
        .await
        .ok()?;
    let cur = display.brightness().await.ok()?;
    let max = display.max_brightness().await.ok()?.max(1);
    Some((cur, max))
}

fn ratio_percent(cur: i32, max: i32) -> u8 {
    if max <= 0 {
        return 0;
    }
    ((cur as f64 / max as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

fn map_upower_state(raw: u32) -> BatteryChargeState {
    match raw {
        1 => BatteryChargeState::Charging,
        2 | 6 => BatteryChargeState::Discharging,
        // 5: plugged in but not charging, held at the laptop's charge limit.
        4 | 5 => BatteryChargeState::Full,
        _ => BatteryChargeState::Unknown,
    }
}

/// Charging past this wears the battery.
const UNPLUG_AT: u8 = 80;

/// The laptop already stops charging there.
fn stops_by_itself() -> bool {
    let supplies = std::fs::read_dir("/sys/class/power_supply");
    supplies.into_iter().flatten().flatten().any(|s| {
        std::fs::read_to_string(s.path().join("charge_control_end_threshold"))
            .ok()
            .and_then(|t| t.trim().parse::<u8>().ok())
            .is_some_and(|limit| limit <= UNPLUG_AT)
    })
}

async fn watch_upower_battery(sink: EventSink) {
    let conn = match Connection::system().await {
        Ok(c) => c,
        Err(err) => {
            warn!("system D-Bus unavailable for UPower: {err}");
            return;
        }
    };

    let proxy = match UPowerDisplayDeviceProxy::new(&conn).await {
        Ok(p) => p,
        Err(err) => {
            warn!("failed to create UPower DisplayDevice proxy: {err}");
            return;
        }
    };

    let present = proxy.is_present().await.unwrap_or(false);
    if !present {
        debug!("no battery present on UPower DisplayDevice");
        return;
    }

    let mut last_percent = proxy
        .percentage()
        .await
        .unwrap_or(0.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let mut last_state = map_upower_state(proxy.state().await.unwrap_or(0));
    let mut last_low_alert: Option<u8> = None;

    sink(SystemEvent::Battery {
        status: BatteryStatus {
            percent: last_percent,
            state: last_state,
        },
        show_osd: false,
    });

    info!(
        percent = last_percent,
        state = ?last_state,
        "listening for UPower battery events"
    );

    let mut pct_stream = proxy.receive_percentage_changed().await;
    let mut state_stream = proxy.receive_state_changed().await;
    // Same PropertiesChanged signals as the streams above: no extra wakeups.
    let mut tte_stream = proxy.receive_time_to_empty_changed().await;
    let mut ttf_stream = proxy.receive_time_to_full_changed().await;
    let mut to_empty = proxy.time_to_empty().await.unwrap_or(0);
    let mut to_full = proxy.time_to_full().await.unwrap_or(0);
    let mut last_minutes = battery_minutes(last_state, to_empty, to_full);
    sink(SystemEvent::BatteryTime(last_minutes));

    loop {
        tokio::select! {
            Some(change) = pct_stream.next() => {
                if let Ok(raw) = change.get().await {
                    let pct = raw.round().clamp(0.0, 100.0) as u8;
                    if pct != last_percent {
                        if last_state == BatteryChargeState::Charging
                            && last_percent < UNPLUG_AT
                            && pct >= UNPLUG_AT
                            && !stops_by_itself()
                        {
                            sink(SystemEvent::Notice(Box::new(NotificationRecord {
                                app: "Batería".into(),
                                summary: format!("Batería al {pct} %"),
                                body: "Ya puedes desconectar el cargador: cuidas la batería.".into(),
                                desktop_entry: None,
                                ..Default::default()
                            })));
                        }
                        last_percent = pct;
                        let low_tier = if last_state == BatteryChargeState::Discharging {
                            if pct <= 5 { Some(5) }
                            else if pct <= 10 { Some(10) }
                            else if pct <= 20 { Some(20) }
                            else { None }
                        } else {
                            last_low_alert = None;
                            None
                        };
                        let show_osd = low_tier.is_some() && low_tier != last_low_alert;
                        if show_osd {
                            last_low_alert = low_tier;
                        }
                        sink(SystemEvent::Battery {
                            status: BatteryStatus { percent: pct, state: last_state },
                            show_osd,
                        });
                    }
                }
            }
            Some(change) = state_stream.next() => {
                if let Ok(raw) = change.get().await {
                    let next_state = map_upower_state(raw);
                    if next_state != last_state {
                        last_state = next_state;
                        if next_state != BatteryChargeState::Discharging {
                            last_low_alert = None;
                        }
                        debug!(percent = last_percent, state = ?last_state, "battery charge state changed");
                        sink(SystemEvent::Battery {
                            status: BatteryStatus { percent: last_percent, state: last_state },
                            show_osd: true,
                        });
                    }
                }
            }
            Some(change) = tte_stream.next() => {
                to_empty = change.get().await.unwrap_or(to_empty);
            }
            Some(change) = ttf_stream.next() => {
                to_full = change.get().await.unwrap_or(to_full);
            }
            else => break,
        }
        let minutes = battery_minutes(last_state, to_empty, to_full);
        if minutes != last_minutes {
            last_minutes = minutes;
            sink(SystemEvent::BatteryTime(minutes));
        }
    }
}

#[cfg(test)]
mod battery_time_tests {
    use super::*;

    #[test]
    fn rounds_to_five_minutes_for_the_current_direction() {
        use BatteryChargeState::*;
        assert_eq!(battery_minutes(Discharging, 2673, 0), Some(45));
        assert_eq!(battery_minutes(Charging, 2673, 600), Some(10));
        assert_eq!(battery_minutes(Charging, 0, 60), Some(5));
        assert_eq!(battery_minutes(Full, 2673, 0), None);
        assert_eq!(battery_minutes(Discharging, 0, 0), None);
    }
}
