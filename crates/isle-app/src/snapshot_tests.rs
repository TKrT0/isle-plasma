//! Render snapshot tests: every island state is drawn with a fixed theme and a frozen
//! clock and compared against the golden PNGs in `tests/snapshots/`.
//!
//! Text goes through the system fonts (`fc-match`), so the goldens are only valid on the
//! machine that recorded them. That is why these tests are ignored by default and CI
//! does not run them. Run them locally before and after touching the renderer:
//!
//! ```text
//! cargo test -p isle-app snapshot -- --ignored               # compare
//! ISLE_UPDATE_SNAPSHOTS=1 cargo test -p isle-app snapshot -- --ignored   # record
//! ```
//!
//! On a mismatch the actual frame is written next to the golden as `<name>.actual.png`.

use crate::renderer::{Renderer, STATUS_CANVAS_HEIGHT, STATUS_CANVAS_WIDTH};
use chrono::{Local, TimeZone};
use isle_core::{
    AgyUsageState, BatteryChargeState, BatteryStatus, BluetoothStatus, CANVAS_HEIGHT, CANVAS_WIDTH,
    ClipboardEntry, ClipboardKind, Config, ExpandedTab, IslandCommand, IslandState, NetworkKind,
    NetworkStatus, NightLightStatus, NotificationRecord, PowerProfile, PowerProfileStatus,
    RecordingStatus, ResolvedTheme, StatusView, TaskItem, TransientEvent, UsagePool, UsageWindow,
    clock,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tiny_skia::{IntSize, Pixmap};

/// A channel may differ by this much (antialiasing noise) before a pixel counts as changed.
const CHANNEL_TOLERANCE: u8 = 3;
/// Share of changed pixels allowed before a snapshot fails.
const MAX_CHANGED_RATIO: f64 = 0.00002;

fn snapshot_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn frozen_state() -> (IslandState, Instant) {
    clock::freeze(Some(Local.with_ymd_and_hms(2026, 3, 14, 9, 41, 0).unwrap()));
    let cfg = Config::default();
    let theme = ResolvedTheme::resolve_isolated(&cfg);
    (IslandState::new(cfg, theme), Instant::now())
}

/// Lets springs and fades settle, then renders one frame into an RGBA pixmap.
fn render(state: &mut IslandState, mut now: Instant, scale: f32) -> Pixmap {
    for _ in 0..240 {
        now += Duration::from_millis(16);
        state.tick(0.016, now);
    }
    // The breathing phase depends on elapsed time; pin it so frames are reproducible.
    state.anim_time = 0.0;

    let bw = (CANVAS_WIDTH as f32 * scale).round() as u32;
    let bh = (CANVAS_HEIGHT as f32 * scale).round() as u32;
    let mut buf = vec![0u8; (bw * bh * 4) as usize];
    let mut renderer = Renderer::new(&state.theme.font_family);
    renderer.render(state, &mut buf, bw, bh, scale);

    // Wayland buffer is premultiplied BGRA; tiny-skia pixmaps are premultiplied RGBA.
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Pixmap::from_vec(buf, IntSize::from_wh(bw, bh).unwrap()).unwrap()
}

fn assert_snapshot(name: &str, actual: &Pixmap) {
    let dir = snapshot_dir();
    let golden_path = dir.join(format!("{name}.png"));
    let actual_path = dir.join(format!("{name}.actual.png"));

    if std::env::var_os("ISLE_UPDATE_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(&dir).unwrap();
        actual.save_png(&golden_path).unwrap();
        let _ = std::fs::remove_file(&actual_path);
        return;
    }

    let golden = Pixmap::load_png(&golden_path).unwrap_or_else(|_| {
        panic!(
            "missing golden {}; record it with ISLE_UPDATE_SNAPSHOTS=1",
            golden_path.display()
        )
    });
    let same_size = golden.width() == actual.width() && golden.height() == actual.height();
    let changed = if same_size {
        golden
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(actual.data().as_chunks::<4>().0)
            .filter(|(g, a)| {
                g.iter()
                    .zip(*a)
                    .any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE)
            })
            .count()
    } else {
        usize::MAX
    };
    let total = (actual.width() * actual.height()) as usize;
    if !same_size || changed as f64 / total as f64 > MAX_CHANGED_RATIO {
        actual.save_png(&actual_path).unwrap();
        panic!(
            "snapshot `{name}` changed ({}): compare {} with {}",
            if same_size {
                format!("{changed} of {total} pixels")
            } else {
                "size differs".to_string()
            },
            golden_path.display(),
            actual_path.display()
        );
    }
    let _ = std::fs::remove_file(&actual_path);
}

fn expanded(tab: ExpandedTab) -> Pixmap {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::ToggleExpand, t0);
    st.apply(IslandCommand::SelectTab(tab), t0);
    match tab {
        ExpandedTab::Control => {
            st.network = Some(NetworkStatus {
                kind: NetworkKind::Wifi,
                bars: 3,
                name: "Casa 5G".into(),
                wifi_enabled: true,
            });
            st.bluetooth = Some(BluetoothStatus {
                powered: true,
                connected: vec!["Auriculares".into()],
            });
            st.night_light = Some(NightLightStatus {
                enabled: true,
                inhibited: true,
                running: false,
            });
            st.power_profile = Some(PowerProfileStatus {
                active: PowerProfile::Balanced,
                available: vec![PowerProfile::PowerSaver, PowerProfile::Balanced],
            });
            st.dnd = true;
            st.volume_percent = Some(45);
            st.audio_outputs = vec![
                isle_core::AudioOutput {
                    name: "speakers".into(),
                    description: "Altavoces integrados".into(),
                },
                isle_core::AudioOutput {
                    name: "hdmi".into(),
                    description: "HDMI".into(),
                },
            ];
            st.audio_default = "speakers".into();
            st.brightness_percent = Some(70);
            st.battery = Some(BatteryStatus {
                percent: 64,
                state: BatteryChargeState::Discharging,
            });
        }
        ExpandedTab::Notifications => {
            push_sample_notifications(&mut st, t0, 2);
            st.transient = None;
        }
        ExpandedTab::Tasks => {
            st.apply(
                IslandCommand::SetTasks(vec![
                    TaskItem {
                        id: 1,
                        title: "Revisar PR".into(),
                        completed: false,
                        due: Some(isle_core::clock::now().timestamp() + 3600),
                        repeat: Some(isle_core::Repeat::Minutes(120)),
                    },
                    TaskItem {
                        id: 2,
                        title: "Probar Isle".into(),
                        completed: true,
                        due: None,
                        repeat: None,
                    },
                ]),
                t0,
            );
        }
        ExpandedTab::Clipboard => {
            st.apply(IslandCommand::UpdateClipboard(clips()), t0);
        }
        ExpandedTab::Call => {}
        ExpandedTab::Usage => {
            st.apply(
                IslandCommand::UpdateAgyUsage(AgyUsageState {
                    pools: vec![
                        UsagePool {
                            id: "claude".into(),
                            name: "Claude".into(),
                            plan: "Pro".into(),
                            windows: vec![
                                UsageWindow {
                                    label: "Sesión (5 h)".into(),
                                    used_percent: 42.0,
                                    reset_time_rfc3339: Some("2026-03-14T12:00:00Z".into()),
                                },
                                UsageWindow {
                                    label: "Semanal".into(),
                                    used_percent: 71.0,
                                    reset_time_rfc3339: Some("2026-03-18T00:00:00Z".into()),
                                },
                                UsageWindow {
                                    label: "Semanal · Opus".into(),
                                    used_percent: 96.0,
                                    reset_time_rfc3339: None,
                                },
                            ],
                        },
                        UsagePool {
                            id: "agy-gemini".into(),
                            name: "Gemini".into(),
                            plan: "Antigravity".into(),
                            windows: Vec::new(),
                        },
                    ],
                    updated_label: "09:30".into(),
                    updated_epoch_secs: 0,
                    loading: false,
                    note: None,
                }),
                t0,
            );
        }
        ExpandedTab::Overview | ExpandedTab::Calendar => {}
    }
    render(&mut st, t0, 1.0)
}

fn push_sample_notifications(st: &mut IslandState, t0: Instant, count: usize) {
    let samples = [
        ("Discord", "Nuevo mensaje", "¿Te unes a la llamada?"),
        ("Firefox", "Descarga completa", "isle-plasma.tar.gz"),
        ("Dolphin", "Copia terminada", "3 archivos copiados"),
        ("Spectacle", "Captura guardada", "Captura_20260314.png"),
    ];
    for (i, (app, summary, body)) in samples.iter().cycle().take(count).enumerate() {
        st.apply(
            IslandCommand::PushNotification(NotificationRecord {
                id: i as i64 + 1,
                app: (*app).into(),
                summary: (*summary).into(),
                body: (*body).into(),
                time_label: "09:41".into(),
                desktop_entry: None,
                ..Default::default()
            }),
            t0,
        );
    }
}

fn recording() -> RecordingStatus {
    RecordingStatus {
        backend: "obs".into(),
        label: "OBS".into(),
        elapsed_secs: 754,
        paused: false,
        can_pause: true,
        replay_active: false,
    }
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_idle() {
    let (mut st, t0) = frozen_state();
    assert_snapshot("idle", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_idle_hidpi() {
    let (mut st, t0) = frozen_state();
    assert_snapshot("idle@1.25", &render(&mut st, t0, 1.25));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_charging_settled() {
    let (mut st, t0) = frozen_state();
    st.apply(
        IslandCommand::UpdateBattery {
            status: BatteryStatus {
                percent: 64,
                state: BatteryChargeState::Charging,
            },
            show_osd: false,
        },
        t0,
    );
    assert_snapshot("charging", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_recording() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::SetRecording(Some(recording())), t0);
    assert_snapshot("recording", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_mic_active() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::SetMicActive(Some("Discord".into())), t0);
    assert_snapshot("mic", &render(&mut st, t0, 1.0));
    st.apply(IslandCommand::SetCamera(Some("firefox".into())), t0);
    let muted = IslandCommand::UpdateMicMute {
        muted: true,
        show_osd: false,
    };
    st.apply(muted, t0);
    assert_snapshot("mic-muted-camera", &render(&mut st, t0, 1.0));
    st.apply(IslandCommand::SetMicActive(None), t0);
    assert_snapshot("camera", &render(&mut st, t0, 1.0));

    st.apply(
        IslandCommand::SetMicActive(Some("Google Chrome".into())),
        t0,
    );
    let place = isle_core::state::CallPlace {
        service: Some("Meet".into()),
        title: Some("Reunión semanal".into()),
        window: Some(1),
    };
    st.apply(IslandCommand::SetCallPlace(place), t0);
    st.call.as_mut().unwrap().since -= chrono::Duration::minutes(72);
    assert_snapshot("call-pill", &render(&mut st, t0, 1.0));
    let outputs = ["Altavoces", "WH-1000XM4"].map(|n| isle_core::AudioOutput {
        name: n.into(),
        description: n.into(),
    });
    let outputs = IslandCommand::UpdateAudioOutputs(outputs.to_vec(), "Altavoces".into());
    st.apply(outputs, t0);
    for id in 1..=2 {
        let note = isle_core::NotificationRecord {
            id,
            ..Default::default()
        };
        st.apply(IslandCommand::PushNotification(note), t0);
    }
    st.apply(IslandCommand::ToggleExpand, t0);
    assert_snapshot("call-muted", &render(&mut st, t0, 1.0));
    let unmuted = IslandCommand::UpdateMicMute {
        muted: false,
        show_osd: false,
    };
    st.apply(unmuted, t0);
    assert_snapshot("call", &render(&mut st, t0, 1.0));
    let sharing = (
        "k".into(),
        "Compartiendo contenidos con Google Chrome".into(),
    );
    st.apply(IslandCommand::SetSharing(Some(sharing)), t0);
    assert_snapshot("call-sharing", &render(&mut st, t0, 1.0));
    st.apply(IslandCommand::ToggleExpand, t0);
    assert_snapshot("call-sharing-pill", &render(&mut st, t0, 1.0));
    st.apply(IslandCommand::SetCamera(None), t0);
    st.apply(IslandCommand::SetMicActive(None), t0);
    st.call.as_mut().unwrap().place = Default::default();
    st.apply(IslandCommand::ToggleExpand, t0);
    assert_snapshot("sharing", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_pomodoro() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::PomodoroToggle, t0);
    assert_snapshot("pomodoro", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_volume_osd() {
    let (mut st, t0) = frozen_state();
    st.apply(
        IslandCommand::TriggerTransient(
            TransientEvent::Volume {
                percent: 65,
                muted: false,
            },
            Duration::from_secs(60),
        ),
        t0,
    );
    assert_snapshot("osd-volume", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_expanded_tabs() {
    for (tab, name) in [
        (ExpandedTab::Control, "expanded-control"),
        (ExpandedTab::Overview, "expanded-overview"),
        (ExpandedTab::Notifications, "expanded-notifications"),
        (ExpandedTab::Tasks, "expanded-tasks"),
        (ExpandedTab::Clipboard, "expanded-clipboard"),
        (ExpandedTab::Calendar, "expanded-calendar"),
        (ExpandedTab::Usage, "expanded-usage"),
    ] {
        assert_snapshot(name, &expanded(tab));
    }
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_notifications_dnd_hover_scrolled() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::ToggleExpand, t0);
    st.apply(IslandCommand::SelectTab(ExpandedTab::Notifications), t0);
    push_sample_notifications(&mut st, t0, 6);
    st.dnd = true;
    st.apply(IslandCommand::Scroll(1.0), t0);
    // Settle the springs once so the hover lands on the first visible card.
    let _ = render(&mut st, t0, 1.0);
    let pill = st.current_pill();
    st.apply(
        IslandCommand::PointerMove(pill.x + pill.width * 0.5, pill.y + 100.0),
        t0,
    );
    assert_snapshot("expanded-notifications-dnd", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_clipboard_search_and_qr() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::OpenTab(ExpandedTab::Clipboard), t0);
    st.apply(IslandCommand::UpdateClipboard(clips()), t0);
    st.apply(IslandCommand::TextInput("co".into()), t0);
    st.apply(IslandCommand::Move(1), t0);
    let _ = render(&mut st, t0, 1.0);
    let pill = st.current_pill();
    let over = IslandCommand::PointerMove(pill.x + 60.0, pill.y + 120.0);
    st.apply(IslandCommand::Escape, t0);
    st.apply(IslandCommand::TextInput("kde".into()), t0);
    st.apply(over, t0);
    assert_snapshot("clipboard-search", &render(&mut st, t0, 1.0));

    // Not a real code: only its size and place matter here.
    let qr = isle_core::QrCode {
        size: 29,
        dark: (0..29 * 29).map(|i| (i * 7 + i / 29 * 3) % 5 < 2).collect(),
        text: "https://kde.org/plasma-desktop".into(),
    };
    st.apply(IslandCommand::ShowQr(qr), t0);
    assert_snapshot("clipboard-qr", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_files_and_drop_zone() {
    let (mut st, t0) = frozen_state();
    let file = |name: &str, detail: &str, tray| isle_core::FileCard {
        url: format!("file:///x/{name}"),
        name: name.into(),
        detail: detail.into(),
        tray,
        image: isle_core::TrayIcon::None,
    };
    st.apply(IslandCommand::OpenFiles, t0);
    let files = vec![
        file("informe final.pdf", "Bandeja", true),
        file("fotos", "Bandeja", true),
        file("Captura_20261216_182233.png", "Captura · ayer 18:22", false),
        file("isle-plasma.tar.gz", "Descarga · 12 dic 9:41", false),
        file("otro.zip", "Descarga · 9:41", false),
    ];
    st.apply(IslandCommand::UpdateFiles(files), t0);
    let _ = render(&mut st, t0, 1.0);
    let pill = st.current_pill();
    let over = IslandCommand::PointerMove(pill.x + 60.0, pill.y + 120.0);
    st.apply(over, t0);
    assert_snapshot("files", &render(&mut st, t0, 1.0));

    st.apply(IslandCommand::DropHover(true), t0);
    assert_snapshot("files-drop", &render(&mut st, t0, 1.0));
}

fn render_status(view: &StatusView, theme: &ResolvedTheme, scale: f32) -> Pixmap {
    let bw = (STATUS_CANVAS_WIDTH as f32 * scale).round() as u32;
    let bh = (STATUS_CANVAS_HEIGHT as f32 * scale).round() as u32;
    let mut buf = vec![0u8; (bw * bh * 4) as usize];
    let mut renderer = Renderer::new(&theme.font_family);
    renderer.render_status(view, theme, &mut buf, bw, bh, scale);
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Pixmap::from_vec(buf, IntSize::from_wh(bw, bh).unwrap()).unwrap()
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_status_pill() {
    let (st, _) = frozen_state();
    let mut view = StatusView {
        tray: Vec::new(),
        tray_menu: None,
        layout: None,
        camera: false,
        usb: 0,
        pointer: None,
        network: Some(NetworkStatus {
            kind: NetworkKind::Wifi,
            bars: 3,
            name: "casa".into(),
            wifi_enabled: true,
        }),
        volume: Some((45, false)),
        battery: Some(BatteryStatus {
            percent: 64,
            state: BatteryChargeState::Discharging,
        }),
        dnd: false,
        keep_awake: false,
        hovered: false,
        hidden: false,
        tuck: 0,
        lift: 0,
        flush: false,
        merge: 0,
        menu_in: 1000,
    };
    assert_snapshot("status-wifi", &render_status(&view, &st.theme, 1.0));

    view.network = Some(NetworkStatus {
        kind: NetworkKind::Disconnected,
        bars: 0,
        name: String::new(),
        wifi_enabled: false,
    });
    view.volume = Some((0, true));
    view.battery = Some(BatteryStatus {
        percent: 12,
        state: BatteryChargeState::Discharging,
    });
    view.dnd = true;
    view.hovered = true;
    assert_snapshot(
        "status-offline-dnd@1.25",
        &render_status(&view, &st.theme, 1.25),
    );
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_status_tray_menu() {
    use isle_core::{MenuNode, MenuToggle, TrayIcon, TrayItem, TrayMenu, TrayStatus};
    let (st, _) = frozen_state();
    // A 16×16 orange disc as the app icon (pixmaps keep the golden machine-independent).
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt();
            rgba.extend_from_slice(&[255, 140, 0, if d < 7.0 { 255 } else { 0 }]);
        }
    }
    let item = |key: &str| TrayItem {
        key: key.into(),
        id: key.into(),
        title: "Actualizaciones".into(),
        status: TrayStatus::Active,
        icon: TrayIcon::Pixmap {
            width: 16,
            height: 16,
            rgba: rgba.clone(),
        },
        attention_icon: TrayIcon::None,
        has_menu: true,
        item_is_menu: false,
        sharing: None,
    };
    let node = |id, label: &str, toggle, children: Vec<MenuNode>| MenuNode {
        id,
        label: label.into(),
        enabled: id != 4,
        visible: true,
        separator: label.is_empty(),
        toggle,
        children,
    };
    let root = node(
        0,
        "root",
        MenuToggle::None,
        vec![
            node(1, "29 actualizaciones", MenuToggle::None, vec![]),
            node(
                2,
                "Paquetes (27)",
                MenuToggle::None,
                vec![node(9, "x", MenuToggle::None, vec![])],
            ),
            node(3, "", MenuToggle::None, vec![]),
            node(4, "Última comprobación hace 5 h", MenuToggle::None, vec![]),
            node(5, "Avisar al terminar", MenuToggle::Check(true), vec![]),
            node(6, "Salir", MenuToggle::None, vec![]),
        ],
    );
    let view = StatusView {
        tray: vec![item("a"), item("b")],
        tray_menu: Some(TrayMenu::new("a".into(), "Actualizaciones".into(), root)),
        layout: None,
        camera: false,
        usb: 0,
        pointer: Some((300.0, 112.0)),
        network: Some(NetworkStatus {
            kind: NetworkKind::Wired,
            bars: 0,
            name: "cable".into(),
            wifi_enabled: true,
        }),
        volume: Some((70, false)),
        battery: None,
        dnd: false,
        keep_awake: false,
        hovered: true,
        hidden: false,
        tuck: 0,
        lift: 0,
        flush: false,
        merge: 0,
        menu_in: 1000,
    };
    assert_snapshot("status-tray-menu", &render_status(&view, &st.theme, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_workspace_pill() {
    use crate::renderer::{WORKSPACE_CANVAS_HEIGHT, WORKSPACE_CANVAS_WIDTH};
    use isle_core::{Desktop, KdeActivity, WorkspaceView};
    let (st, _) = frozen_state();
    let desk = |n: &str, active| Desktop {
        id: n.into(),
        name: n.into(),
        active,
    };
    let view = WorkspaceView {
        desktops: vec![
            desk("1", false),
            desk("2", true),
            desk("3", false),
            desk("4", false),
        ],
        activities: vec![
            KdeActivity {
                id: "a".into(),
                name: "Trabajo".into(),
            },
            KdeActivity {
                id: "b".into(),
                name: "Casa".into(),
            },
        ],
        current_activity: "a".into(),
        hidden: false,
        tuck: 0,
        lift: 0,
        flush: false,
        merge: 0,
        pointer: Some((60, 16)),
    };
    let scale = 1.25;
    let bw = (WORKSPACE_CANVAS_WIDTH as f32 * scale).round() as u32;
    let bh = (WORKSPACE_CANVAS_HEIGHT as f32 * scale).round() as u32;
    let mut buf = vec![0u8; (bw * bh * 4) as usize];
    let mut renderer = Renderer::new(&st.theme.font_family);
    renderer.render_workspace(&view, &st.theme, &mut buf, bw, bh, scale);
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let pixmap = Pixmap::from_vec(buf, IntSize::from_wh(bw, bh).unwrap()).unwrap();
    assert_snapshot("workspace@1.25", &pixmap);
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_status_devices() {
    let (st, _) = frozen_state();
    let view = StatusView {
        tray: Vec::new(),
        tray_menu: None,
        layout: Some("ES".into()),
        camera: true,
        usb: 1,
        pointer: None,
        network: Some(NetworkStatus {
            kind: NetworkKind::Wifi,
            bars: 3,
            name: "casa".into(),
            wifi_enabled: true,
        }),
        volume: Some((40, false)),
        battery: None,
        dnd: false,
        keep_awake: false,
        hovered: false,
        hidden: false,
        tuck: 0,
        lift: 0,
        flush: false,
        merge: 0,
        menu_in: 1000,
    };
    assert_snapshot("status-devices", &render_status(&view, &st.theme, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_expanded_header_busy() {
    // Header while recording and with the pomodoro running.
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::PomodoroToggle, t0);
    st.apply(IslandCommand::SetRecording(Some(recording())), t0);
    st.apply(IslandCommand::ToggleExpand, t0);
    st.apply(IslandCommand::SelectTab(ExpandedTab::Control), t0);
    assert_snapshot("expanded-header-busy", &render(&mut st, t0, 1.0));
    // Longest tab label: the date gives way so nothing overlaps the tabs.
    st.apply(IslandCommand::SelectTab(ExpandedTab::Notifications), t0);
    assert_snapshot("expanded-header-busy-long-tab", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_phone() {
    let (mut st, t0) = frozen_state();
    let call = isle_core::NotificationRecord {
        id: 1,
        app: "KDE Connect".into(),
        summary: "Galaxy S24 FE".into(),
        body: "Llamada entrante desde Mamá".into(),
        actions: vec![("1".into(), "Silenciar llamada".into())],
        server_id: Some(3),
        urgent: true,
        call: true,
        ..Default::default()
    };
    st.apply(IslandCommand::PushNotification(call), t0);
    assert_snapshot("phone-call", &render(&mut st, t0, 1.0));

    let (mut st, t0) = frozen_state();
    st.phone = Some(isle_core::PhoneStatus {
        id: "x".into(),
        name: "Galaxy S24 FE".into(),
        percent: 78,
        charging: false,
    });
    st.apply(IslandCommand::OpenTab(ExpandedTab::Control), t0);
    let _ = render(&mut st, t0, 1.0);
    let mut ring = st.hit_targets.iter().copied();
    let ring = ring
        .find(|t| t.action == isle_core::state::HitAction::RingPhone)
        .unwrap();
    st.apply(IslandCommand::PointerMove(ring.x + 5.0, ring.y + 5.0), t0);
    assert_snapshot("phone-ring", &render(&mut st, t0, 1.0));

    st.apply(IslandCommand::OpenTab(ExpandedTab::Clipboard), t0);
    st.apply(IslandCommand::UpdateClipboard(clips()), t0);
    st.apply(IslandCommand::TextInput("kde".into()), t0);
    let _ = render(&mut st, t0, 1.0);
    let pill = st.current_pill();
    let over = IslandCommand::PointerMove(pill.x + 60.0, pill.y + 120.0);
    st.apply(over, t0);
    assert_snapshot("phone-send", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_power_menu() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::ToggleExpand, t0);
    st.apply(IslandCommand::SelectTab(ExpandedTab::Control), t0);
    st.gadgets = vec![
        isle_core::Gadget {
            name: "WH-1000XM4".into(),
            kind: isle_core::GadgetKind::Headphones,
            percent: 64,
        },
        isle_core::Gadget {
            name: "MX Master".into(),
            kind: isle_core::GadgetKind::Mouse,
            percent: 12,
        },
    ];
    st.power_off_at = Some(isle_core::clock::now() + chrono::Duration::minutes(30));
    let _ = render(&mut st, t0, 1.0);
    for _ in 0..4 {
        st.apply(IslandCommand::Arrow(1, 0), t0);
        let _ = render(&mut st, t0, 1.0);
    }
    assert_snapshot("control-gadgets", &render(&mut st, t0, 1.0));
    st.power_menu = true;
    let _ = render(&mut st, t0, 1.0);
    let target = |st: &IslandState, op| {
        let hit = st.hit_targets.iter();
        let t = hit
            .copied()
            .find(|t| t.action == isle_core::state::HitAction::Session(op));
        t.map(|t| (t.x + 13.0, t.y + 13.0)).unwrap()
    };
    let (x, y) = target(&st, isle_core::SessionOp::PowerOff);
    st.apply(IslandCommand::PointerMove(x, y), t0);
    // The render lets 3.84 s pass.
    st.apply(
        IslandCommand::LeftClick(x, y),
        t0 + Duration::from_millis(3200),
    );
    assert_snapshot("control-power", &render(&mut st, t0, 1.0));
}

/// Writes frame-by-frame PNGs of the main transitions to `$ISLE_FILMSTRIP_DIR`, for tuning
/// motion by eye: `ISLE_FILMSTRIP_DIR=/tmp/f cargo test -p isle-app filmstrip -- --ignored`.
#[test]
#[ignore = "writes frames for manual review"]
fn filmstrip() {
    let Some(dir) = std::env::var_os("ISLE_FILMSTRIP_DIR").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let mut renderer = Renderer::new("JetBrainsMono Nerd Font");
    let mut frame = |st: &mut IslandState, now: &mut Instant, name: &str, n: usize| {
        for i in 0..n {
            for _ in 0..2 {
                *now += Duration::from_millis(16);
                st.tick(0.0166, *now);
            }
            let (bw, bh) = (CANVAS_WIDTH, CANVAS_HEIGHT);
            let mut buf = vec![0u8; (bw * bh * 4) as usize];
            renderer.render(st, &mut buf, bw, bh, 1.0);
            for px in buf.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            let pm = Pixmap::from_vec(buf, IntSize::from_wh(bw, bh).unwrap()).unwrap();
            pm.save_png(dir.join(format!("{name}-{i:02}.png"))).unwrap();
        }
    };
    let (mut st, mut now) = frozen_state();
    frame(&mut st, &mut now, "a-idle", 2);
    st.apply(IslandCommand::ToggleExpand, now);
    frame(&mut st, &mut now, "b-open", 18);
    st.apply(IslandCommand::SelectTab(ExpandedTab::Calendar), now);
    frame(&mut st, &mut now, "c-tab", 10);
    st.apply(IslandCommand::Escape, now);
    frame(&mut st, &mut now, "d-close", 16);
    st.apply(
        IslandCommand::TriggerTransient(
            TransientEvent::Volume {
                percent: 65,
                muted: false,
            },
            Duration::from_secs(60),
        ),
        now,
    );
    frame(&mut st, &mut now, "e-osd", 14);

    // Window dodging: a window covers the island, the pointer rests on the line, then leaves.
    let (mut st, mut now) = frozen_state();
    frame(&mut st, &mut now, "f-rest", 1);
    st.island_dodge.covered = true;
    frame(&mut st, &mut now, "g-tuck", 12);
    let pill = st.current_pill();
    st.apply(IslandCommand::PointerEnter(pill.x + 10.0, 2.0), now);
    frame(&mut st, &mut now, "h-peek", 14);
    st.apply(IslandCommand::PointerLeave, now);
    frame(&mut st, &mut now, "i-back", 20);

    // The status pill's morph, by tuck amount.
    let mut view = st.status_view();
    view.network = Some(NetworkStatus {
        kind: NetworkKind::Wifi,
        bars: 3,
        name: "casa".into(),
        wifi_enabled: true,
    });
    view.volume = Some((45, false));
    for (i, t) in [0, 100, 300, 600, 1000].into_iter().enumerate() {
        view.tuck = t;
        view.lift = if t == 1000 { 3 } else { 0 };
        render_status(&view, &st.theme, 1.0)
            .save_png(dir.join(format!("j-status-{i}.png")))
            .unwrap();
    }
}

/// Per-frame render cost of opening and closing the island (prints; for profiling).
#[test]
#[ignore = "timing report"]
fn bench_open_close() {
    let (mut st, mut now) = frozen_state();
    let mut renderer = Renderer::new(&st.theme.font_family);
    let (bw, bh) = (CANVAS_WIDTH, CANVAS_HEIGHT);
    let mut buf = vec![0u8; (bw * bh * 4) as usize];
    let mut times = Vec::new();
    for step in 0..3 {
        if step == 1 {
            st.apply(IslandCommand::ToggleExpand, now);
        }
        if step == 2 {
            st.apply(IslandCommand::Escape, now);
        }
        for _ in 0..40 {
            now += Duration::from_millis(16);
            st.tick(0.016, now);
            let t = Instant::now();
            renderer.render(&mut st, &mut buf, bw, bh, 1.0);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            times.push(ms);
        }
    }
    times.sort_by(f64::total_cmp);
    let n = times.len();
    println!(
        "frames {n}: median {:.2} ms, p90 {:.2} ms, max {:.2} ms",
        times[n / 2],
        times[n * 9 / 10],
        times[n - 1]
    );
}

fn note_with_buttons(id: i64) -> NotificationRecord {
    NotificationRecord {
        id,
        app: "Spectacle".into(),
        summary: "Captura guardada".into(),
        body: "Captura_20260314.png".into(),
        time_label: "09:41".into(),
        urls: vec![format!("file://{}/Cargo.toml", env!("CARGO_MANIFEST_DIR"))],
        actions: vec![("annotate".into(), "Anotar".into())],
        server_id: Some(3),
        ..Default::default()
    }
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_transient_notification_hover() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::PushNotification(note_with_buttons(1)), t0);
    let _ = render(&mut st, t0, 1.0);
    let pill = st.current_pill();
    st.apply(
        IslandCommand::PointerMove(pill.x + pill.width * 0.5, pill.y + pill.height * 0.5),
        t0,
    );
    assert_snapshot("transient-notification-hover", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_expanded_notifications_hover() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::ToggleExpand, t0);
    st.apply(IslandCommand::SelectTab(ExpandedTab::Notifications), t0);
    push_sample_notifications(&mut st, t0, 2);
    st.apply(IslandCommand::PushNotification(note_with_buttons(9)), t0);
    let _ = render(&mut st, t0, 1.0);
    let pill = st.current_pill();
    st.apply(
        IslandCommand::PointerMove(pill.x + pill.width * 0.5, pill.y + 100.0),
        t0,
    );
    assert_snapshot("expanded-notifications-hover", &render(&mut st, t0, 1.0));
}

/// A chat message with everything: icon, picture, long text, link and reply.
fn rich_notification() -> NotificationRecord {
    let rgba = (0..96 * 54)
        .flat_map(|i| [(i % 96 * 2) as u8, 120, (i / 96 * 4) as u8, 255])
        .collect();
    NotificationRecord {
        id: 1,
        app: "Telegram".into(),
        summary: "Ana".into(),
        body: "¿Llegas a las cinco? Te mando la dirección nueva porque han cerrado la calle \
               de siempre y hay que entrar por detrás, al lado de la panadería"
            .into(),
        time_label: "14:36".into(),
        desktop_entry: Some("org.kde.dolphin".into()),
        server_id: Some(1),
        link: Some("https://example.org".into()),
        image: isle_core::TrayIcon::Pixmap {
            width: 96,
            height: 54,
            rgba,
        },
        reply_placeholder: Some("Escribe una respuesta…".into()),
        actions: vec![
            ("inline-reply".into(), "Responder".into()),
            ("read".into(), "Marcar leído".into()),
        ],
        ..Default::default()
    }
}

fn hovered_rich_alert() -> (IslandState, Instant) {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::PushNotification(rich_notification()), t0);
    let p = st.current_pill();
    st.apply(IslandCommand::PointerMove(p.x + 60.0, p.y + 14.0), t0);
    (st, t0)
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_alert_rich() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::PushNotification(rich_notification()), t0);
    assert_snapshot("alert_rich", &render(&mut st, t0, 1.25));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_alert_rich_hover() {
    let (mut st, t0) = hovered_rich_alert();
    assert_snapshot("alert_rich_hover", &render(&mut st, t0, 1.25));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_alert_reply() {
    let (mut st, t0) = hovered_rich_alert();
    st.reply = Some((1, "Sí, salgo ya".into()));
    st.apply(IslandCommand::PointerLeave, t0);
    assert_snapshot("alert_reply", &render(&mut st, t0, 1.25));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_notification_open() {
    let (mut st, t0) = frozen_state();
    let mut n = rich_notification();
    n.body = n.body.repeat(4);
    st.apply(IslandCommand::PushNotification(n), t0);
    st.apply(IslandCommand::ShowNotification(1), t0);
    assert_snapshot("notification_open", &render(&mut st, t0, 1.25));
}

fn permission(detail: &str) -> (IslandState, Instant) {
    let (mut st, t0) = frozen_state();
    let ask = isle_core::PermissionAsk {
        id: 1,
        title: "Claude Code · proyecto".into(),
        verb: "Quiere ejecutar".into(),
        detail: detail.into(),
        complete: true,
        ..Default::default()
    };
    st.apply(IslandCommand::AskPermission(ask), t0);
    (st, t0)
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_permission() {
    let (mut st, t0) = permission("npm run build && git push origin main");
    assert_snapshot("permission", &render(&mut st, t0, 1.25));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_permission_long() {
    let (mut st, t0) = permission(&"for f in *.rs; do wc -l \"$f\"; done && ".repeat(16));
    assert_snapshot("permission_long", &render(&mut st, t0, 1.25));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_job() {
    let (mut st, t0) = frozen_state();
    let job = isle_core::Job {
        id: 1,
        title: "Copiando".into(),
        detail: "vacaciones-2025.mkv".into(),
        percent: 42,
        can_cancel: true,
        can_suspend: true,
        ..Default::default()
    };
    st.apply(IslandCommand::UpdateJob(job), t0);
    assert_snapshot("job", &render(&mut st, t0, 1.25));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_reminder_input() {
    let (mut st, t0) = frozen_state();
    st.apply(IslandCommand::QuickAdd, t0);
    st.apply(IslandCommand::TextInput("regar cada 2 horas".into()), t0);
    assert_snapshot("reminder_input", &render(&mut st, t0, 1.25));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_networks() {
    use isle_core::{NetworkList, WifiNetwork, WifiSecurity, WifiState};
    let (mut st, t0) = frozen_state();
    let wifi =
        |ssid: &str, bars: u8, saved: bool, sec: WifiSecurity, state: WifiState| WifiNetwork {
            ssid: ssid.into(),
            ap_path: format!("/ap/{ssid}"),
            connection_path: saved.then(|| format!("/conn/{ssid}")),
            active_path: (state != WifiState::Idle).then(|| format!("/active/{ssid}")),
            bars,
            strength: bars * 25,
            security: sec,
            state,
        };
    st.apply(IslandCommand::OpenNetworks, t0);
    st.apply(
        IslandCommand::UpdateNetworkList(NetworkList {
            wifi_available: true,
            wifi_enabled: true,
            scanning: false,
            wired: None,
            wifi: vec![
                wifi("Casa 5G", 4, true, WifiSecurity::Psk, WifiState::Connected),
                wifi("Oficina", 3, true, WifiSecurity::Psk, WifiState::Idle),
                wifi("Cafetería", 3, false, WifiSecurity::Psk, WifiState::Idle),
                wifi("Invitados", 2, false, WifiSecurity::Open, WifiState::Idle),
                wifi(
                    "Universidad",
                    2,
                    false,
                    WifiSecurity::Enterprise,
                    WifiState::Idle,
                ),
            ],
        }),
        t0,
    );
    assert_snapshot("networks", &render(&mut st, t0, 1.0));

    // Inline password prompt with a few masked characters typed (via real click on the row).
    let row = st
        .hit_targets
        .iter()
        .find(|t| t.action == isle_core::state::HitAction::WifiRow(2))
        .expect("Cafe row hit target");
    st.apply(
        IslandCommand::LeftClick(row.x + row.width * 0.5, row.y + row.height * 0.5),
        t0,
    );
    st.apply(IslandCommand::TextInput("secreto1".into()), t0);
    assert_snapshot("networks-password", &render(&mut st, t0, 1.0));
}

#[test]
#[ignore = "goldens depend on local fonts; run with --ignored"]
fn snapshot_bluetooth() {
    use isle_core::{BluetoothDevice, BluetoothDeviceKind, BluetoothDeviceState, BluetoothList};
    let (mut st, t0) = frozen_state();
    let dev = |name: &str,
               kind: BluetoothDeviceKind,
               paired: bool,
               state: BluetoothDeviceState,
               battery: Option<u8>| BluetoothDevice {
        path: format!("/org/bluez/hci0/{name}"),
        name: name.into(),
        kind,
        paired,
        state,
        battery,
    };
    st.bluetooth = Some(isle_core::BluetoothStatus {
        powered: true,
        connected: vec!["WH-1000XM5".into()],
    });
    st.apply(IslandCommand::OpenTab(ExpandedTab::Control), t0);
    let _ = render(&mut st, t0, 1.0);
    let bt = st
        .hit_targets
        .iter()
        .find(|t| t.action == isle_core::state::HitAction::OpenBluetooth)
        .expect("Bluetooth tile hit target");
    st.apply(
        IslandCommand::LeftClick(bt.x + bt.width * 0.5, bt.y + bt.height * 0.5),
        t0,
    );
    st.apply(
        IslandCommand::UpdateBluetoothList(BluetoothList {
            available: true,
            powered: true,
            scanning: false,
            devices: vec![
                dev(
                    "WH-1000XM5",
                    BluetoothDeviceKind::Audio,
                    true,
                    BluetoothDeviceState::Connected,
                    Some(85),
                ),
                dev(
                    "MX Master 3S",
                    BluetoothDeviceKind::Mouse,
                    true,
                    BluetoothDeviceState::Idle,
                    None,
                ),
                dev(
                    "Keychron K2",
                    BluetoothDeviceKind::Keyboard,
                    true,
                    BluetoothDeviceState::Idle,
                    None,
                ),
                dev(
                    "JBL Flip 6",
                    BluetoothDeviceKind::Audio,
                    false,
                    BluetoothDeviceState::Idle,
                    None,
                ),
                dev(
                    "DualSense",
                    BluetoothDeviceKind::Gamepad,
                    true,
                    BluetoothDeviceState::Idle,
                    None,
                ),
            ],
        }),
        t0,
    );
    assert_snapshot("bluetooth", &render(&mut st, t0, 1.0));
}

fn clips() -> Vec<ClipboardEntry> {
    let items = [
        (ClipboardKind::Text, "https://kde.org/plasma-desktop"),
        (ClipboardKind::Text, "cargo test --workspace"),
        (ClipboardKind::Image, "Captura 1920×1080"),
        (ClipboardKind::Text, "#22AAFF"),
        (ClipboardKind::Files, "informe.pdf"),
        (ClipboardKind::Text, "Código postal"),
    ];
    let entry = |(i, (kind, text)): (usize, (ClipboardKind, &str))| ClipboardEntry {
        index: i as i32,
        kind,
        preview: text.into(),
        search: isle_core::clip::fold(text).into(),
        flavor: match kind {
            ClipboardKind::Text => isle_core::clip::flavor(text),
            _ => Default::default(),
        },
        pinned: i == 1,
        full: true,
    };
    items.into_iter().enumerate().map(entry).collect()
}
