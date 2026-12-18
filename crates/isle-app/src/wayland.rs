use crate::clipboard_wl::{CapturedClip, WaylandClipboardStore};
use crate::renderer::{
    Renderer, WORKSPACE_CANVAS_HEIGHT, WORKSPACE_CANVAS_WIDTH, WorkspaceFrame, WorkspaceHitKind, panel_blur_shapes, panel_shapes, status_pill_rect, workspace_pill_rect, STATUS_CANVAS_HEIGHT, STATUS_CANVAS_WIDTH, STATUS_PILL_CANVAS_HEIGHT, StatusFrame, StatusHitKind};
use crate::surface::{IslandSurface, SurfaceGlobals, SurfaceKind};
use chrono::Timelike;
use isle_core::storage::PinStore;
use isle_integrations::shortcut::Shortcut;
use isle_core::{
    FileCardOp,
    ClipOp,
    CANVAS_HEIGHT, CANVAS_WIDTH, Config, ControlAction, Desktop, ExpandedTab, KdeActivity,
    TrayAction, TrayMenu, WorkspaceView, IdleMode, RectI32, StatusView, IslandCommand, IslandMode, IslandState,
    LayerKind, PillRect, PositionAnchor, PositionConfig, ResolvedTheme, NotificationMutation, NotificationRecord, NotificationStore, TaskMutation, TaskStore,
    TransientEvent, load_local_ics_event_days, FileOp, PendingNotifAction, PermissionAnswer,
};
use isle_integrations::{
    AgyUsageController, AsyncPipeIo, AudioController, ClipboardController, ControlController, TrayController, EventSink, NotifyController,
    RecorderController, RuntimeMonitorOptions, SystemEvent, spawn_agy_usage_monitor,
    spawn_audio_monitor, spawn_runtime_monitors,
};
use smithay_client_toolkit::activation::{ActivationHandler, ActivationState, RequestData};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::data_device_manager::DataDeviceManagerState;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::channel::{self, Event as ChannelEvent};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::{Interest, Mode, PostAction};
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopHandle, RegistrationToken};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::pointer::{
    BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, PointerEvent, PointerEventKind, PointerHandler,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_activation, delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, registry_handlers,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{
    self, ExtBackgroundEffectManagerV1,
};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::{
    self, ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{
    self, ExtDataControlDeviceV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::{
    self, ExtDataControlManagerV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::{
    self, ExtDataControlOfferV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_source_v1::{
    self, ExtDataControlSourceV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use wayland_protocols_plasma::plasma_virtual_desktop::client::org_kde_plasma_virtual_desktop::{
    self, OrgKdePlasmaVirtualDesktop,
};
use wayland_protocols_plasma::plasma_virtual_desktop::client::org_kde_plasma_virtual_desktop_management::{
    self, OrgKdePlasmaVirtualDesktopManagement,
};
use wayland_protocols_plasma::plasma_window_management::client::org_kde_plasma_window::{
    self, OrgKdePlasmaWindow,
};
use wayland_protocols_plasma::plasma_window_management::client::org_kde_plasma_window_management::{
    self, OrgKdePlasmaWindowManagement,
};

// KDE plasma-window-management state bitflags
const PLASMA_STATE_ACTIVE: u32 = 1 << 0;
/// Shortest gap between two window-coverage passes while a window is dragged (~3 frames).
const COVERAGE_EVERY: Duration = Duration::from_millis(50);
const PLASMA_STATE_MINIMIZED: u32 = 1 << 1;
const PLASMA_STATE_FULLSCREEN: u32 = 1 << 3;
const PLASMA_STATE_ON_ALL_DESKTOPS: u32 = 1 << 6;
const PLASMA_STATE_DEMANDS_ATTENTION: u32 = 1 << 7;
/// One attention alert per window at most this often.
const ATTENTION_DEBOUNCE: Duration = Duration::from_secs(30);
/// A window's attention request is dropped when its app just sent a real notification.
const ATTENTION_AFTER_NOTIFICATION: Duration = Duration::from_secs(10);

#[derive(Debug, Default, Clone)]
struct TrackedWindow {
    active: bool,
    minimized: bool,
    fullscreen: bool,
    demands_attention: bool,
    on_all_desktops: bool,
    app_id: String,
    title: String,
    pid: Option<u32>,
    /// When it was last the active window, to prefer it among equals.
    last_active: Option<Instant>,
    last_attention_at: Option<Instant>,
    /// Global logical geometry (x, y, w, h), for window dodging.
    geometry: Option<(i32, i32, i32, i32)>,
    desktops: Vec<String>,
    activities: Vec<String>,
}

/// Longest wait for KWin's activation token before going on without it.
const ACTIVATION_WAIT: Duration = Duration::from_millis(200);

/// An app action waiting for the token that lets the app raise its window.
struct PendingInvoke {
    server_id: u32,
    key: String,
    deadline: Instant,
}

fn raise(win: &OrgKdePlasmaWindow) {
    win.set_state(
        PLASMA_STATE_ACTIVE | PLASMA_STATE_MINIMIZED,
        PLASMA_STATE_ACTIVE,
    );
}

/// What agy's terminal notification says when it asks for a permission.
const AGY_ASKS: &str = "Antigravity CLI needs tool confirmation";

/// An agent's hook waiting on its socket for the answer to a permission.
struct WaitingHook {
    id: u64,
    session: String,
    stream: std::os::unix::net::UnixStream,
    /// Notices the hook leaving: answered in its terminal, or the agent was stopped.
    watch: RegistrationToken,
    pids: Vec<u32>,
}

/// An agent's later reminder of a question already shown is dropped this long.
const ASKED_MEMORY: Duration = Duration::from_secs(130);

/// A copy shorter than this ends without an alert.
const LONG_JOB: Duration = Duration::from_secs(5);

// A child, to reach the private parts of `IsleApp`.
#[path = "drag.rs"]
mod drag;

pub struct IsleApp {
    /// When each running copy started, and when the last one ended.
    job_started: HashMap<u32, Instant>,
    last_job_end: Option<Instant>,
    waiting_hooks: Vec<WaitingHook>,
    next_permission_id: u64,
    /// The window each agent session was last written to from.
    session_windows: HashMap<String, u32>,
    /// Sessions whose question was shown, and when.
    asked: HashMap<String, Instant>,
    /// Agents (as they name themselves) whose hooks work: their terminal alerts repeat them.
    hooked_agents: Vec<&'static str>,
    activation: Option<ActivationState>,
    pending_invoke: Option<PendingInvoke>,
    /// Serial of the last click on the island, which authorizes the token.
    click_serial: Option<u32>,
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor_state: CompositorState,
    shm: Shm,

    /// The island pill surface (Phase 8 adds the workspace mini-pill beside it).
    island: IslandSurface,
    /// Status pill at the top-right corner (`[status_pill]`), drawn only on change.
    status: Option<IslandSurface>,
    /// What the status pill shows now, to skip identical redraws.
    status_drawn: Option<StatusView>,
    status_frame: StatusFrame,
    /// Hit under the pointer on the status surface (hover redraws only when it changes).
    status_hover: Option<StatusHitKind>,
    status_has_focus: bool,
    status_release_pending: bool,
    /// The island asked for keyboard focus (Exclusive) after opening without a click.
    island_grab_pending: bool,
    /// The status pill lost keyboard focus while the island was open without it: collapse
    /// at this time unless the click went into the island.
    collapse_check_at: Option<Instant>,
    /// Window coverage: when it was last worked out, and whether a geometry change since
    /// waits for the next slot (dragging a window sends dozens of changes a second).
    coverage_at: Option<Instant>,
    coverage_pending: bool,
    /// Set while a status pill click opens the island (its keyboard focus stays there).
    opening_from_status: bool,
    tray: TrayController,
    /// Invokes actions on notifications isle's own server handed out.
    notify: NotifyController,
    /// The first drive list arrived (later additions raise a notification).
    usb_seen: bool,
    /// Workspace pill at the top-left corner, only while there is something to switch.
    workspace: Option<IslandSurface>,
    workspace_drawn: Option<WorkspaceView>,
    workspace_frame: WorkspaceFrame,
    workspace_hover: Option<WorkspaceHitKind>,
    _desktop_mgmt: Option<OrgKdePlasmaVirtualDesktopManagement>,
    /// Virtual desktops in KWin's order.
    desktops: Vec<(OrgKdePlasmaVirtualDesktop, Desktop)>,
    layer_shell: LayerShell,
    viewporter: Option<WpViewporter>,
    fractional_mgr: Option<WpFractionalScaleManagerV1>,
    bg_effect_manager: Option<ExtBackgroundEffectManagerV1>,
    blur_capable: bool,

    _window_mgmt: Option<OrgKdePlasmaWindowManagement>,
    tracked_windows: HashMap<u32, (OrgKdePlasmaWindow, TrackedWindow)>,
    /// Output the island is on (window dodging compares window geometry against it).
    island_output: Option<wl_output::WlOutput>,
    /// Panel mode: the strip the pills melt into (reserves its height at the top).
    panel: Option<IslandSurface>,
    panel_drawn: Option<Vec<PillRect>>,
    /// Surfaces currently flush with the screen edge because their pill is tucked.
    island_flush: bool,
    status_flush: bool,
    workspace_flush: bool,
    next_window_key: u32,

    data_control_mgr: Option<ExtDataControlManagerV1>,
    data_control_dev: Option<ExtDataControlDeviceV1>,
    clip_store: WaylandClipboardStore,
    pin_store: Option<PinStore>,
    /// Urls of the files left in the tray.
    tray_files: Vec<String>,
    dnd: Option<drag::Dnd>,
    clip_tx: channel::Sender<CapturedClip>,

    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,
    has_keyboard_focus: bool,

    exit: bool,
    closed_by_compositor: bool,
    last_frame_instant: Instant,
    last_clock_key: (u32, u32),
    load: isle_integrations::load::LoadWatch,
    loop_handle: LoopHandle<'static, IsleApp>,
    timer_token: Option<RegistrationToken>,
    next_timer_deadline: Option<Instant>,
    pending_config_reload_at: Option<Instant>,

    pub state: IslandState,
    renderer: Renderer,
    clipboard: ClipboardController,
    audio: AudioController,
    control: ControlController,
    pipe_io: AsyncPipeIo,
    event_sink: EventSink,
    agy_usage: Option<AgyUsageController>,
    recorder: RecorderController,
    task_store: Option<TaskStore>,
    /// When the next reminder or put-off notification is due (Unix time).
    next_due: Option<i64>,
    notification_store: Option<NotificationStore>,
    /// Ids for notifications that could not be persisted (no store): negative, never clash.
    next_volatile_notification_id: i64,
    /// Accumulated wheel/touchpad delta; one step per 15 units (a wheel notch).
    scroll_accum: f64,
    /// Last real notification (when, app name, desktop entry), to skip a duplicate
    /// attention alert from the same app.
    last_notification: Option<(Instant, String, Option<String>)>,
}

pub fn run(config: Config, theme: ResolvedTheme) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init(&conn)?;
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh)?;
    let layer_shell = LayerShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);

    let bg_effect_manager = globals
        .bind::<ExtBackgroundEffectManagerV1, _, _>(&qh, 1..=1, ())
        .ok();
    if bg_effect_manager.is_some() {
        info!("bound ext_background_effect_manager_v1 (KWin native blur)");
    } else {
        warn!("ext_background_effect_manager_v1 not advertised; running without compositor blur");
    }

    let window_mgmt = globals
        .bind::<OrgKdePlasmaWindowManagement, _, _>(
            &qh,
            1..=OrgKdePlasmaWindowManagement::interface().version,
            (),
        )
        .ok();
    if window_mgmt.is_some() {
        info!("bound org_kde_plasma_window_management (fullscreen auto-hide)");
    } else {
        debug!("org_kde_plasma_window_management not bound; fullscreen auto-hide inactive");
    }

    let desktop_mgmt = globals
        .bind::<OrgKdePlasmaVirtualDesktopManagement, _, _>(&qh, 1..=2, ())
        .ok();

    let data_control_mgr = if config.modules.clipboard {
        let mgr = globals
            .bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ())
            .ok();
        if mgr.is_some() {
            info!("bound ext_data_control_manager_v1 (native Wayland image/file/text clipboard)");
        } else {
            debug!("ext_data_control_manager_v1 not available; falling back to Klipper text-only");
        }
        mgr
    } else {
        None
    };

    let fractional_mgr = globals
        .bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ())
        .ok();
    let viewporter = globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok();

    let target_layer = match config.general.layer {
        LayerKind::Overlay => Layer::Overlay,
        LayerKind::Top => Layer::Top,
    };

    let surface_globals = SurfaceGlobals {
        compositor: &compositor_state,
        layer_shell: &layer_shell,
        shm: &shm,
        viewporter: viewporter.as_ref(),
        fractional: fractional_mgr.as_ref(),
        bg_effect: bg_effect_manager.as_ref(),
        qh: &qh,
    };
    let island = IslandSurface::create(
        &surface_globals,
        SurfaceKind::Island,
        target_layer,
        "isle",
        CANVAS_WIDTH,
        CANVAS_HEIGHT,
    )?;
    apply_layer_position(
        &island.layer,
        &config.position,
        if config.general.window_mode == isle_core::WindowMode::Panel {
            -1
        } else {
            config.general.exclusive_zone
        },
        false,
    );
    island.layer.commit();

    let (sys_tx, sys_rx) = channel::channel::<SystemEvent>();
    let (clip_tx, clip_rx) = channel::channel::<CapturedClip>();
    let event_sink: EventSink = Arc::new(move |ev: SystemEvent| {
        let _ = sys_tx.send(ev);
    });

    let audio = spawn_audio_monitor(event_sink.clone());
    let agy_usage = if config.modules.usage {
        Some(spawn_agy_usage_monitor(event_sink.clone()))
    } else {
        None
    };
    let (clipboard, recorder, pipe_io, control, tray, notify) = spawn_runtime_monitors(
        RuntimeMonitorOptions {
            osd_enabled: config.modules.osd,
            notifications_enabled: config.modules.notifications,
            shortcut_enabled: config.modules.tasks || config.modules.clipboard,
            downloads_enabled: config.modules.notifications && config.notifications.downloads,
            clipboard_enabled: config.modules.clipboard,
            klipper_seed_only: data_control_mgr.is_some(),
            recorder: config.recorder.clone(),
        },
        event_sink.clone(),
    );

    let renderer = Renderer::new(&theme.font_family);
    let tasks_enabled = config.modules.tasks;
    let calendar_enabled = config.modules.calendar;
    let mut state = IslandState::new(config, theme);
    let task_store = if tasks_enabled {
        let store = TaskStore::open_default();
        if let Some(s) = &store {
            state.tasks = s.list();
        }
        store
    } else {
        None
    };
    if calendar_enabled {
        state.calendar_event_days = load_local_ics_event_days();
    }
    let mut clip_store = WaylandClipboardStore::new();
    let pin_store = (state.config.modules.clipboard)
        .then(PinStore::open_default)
        .flatten();
    match pin_store.as_ref().map(PinStore::list) {
        Some(Ok(pins)) => pins.into_iter().for_each(|pin| clip_store.restore(pin)),
        Some(Err(err)) => warn!("could not read the pinned clipboard: {err}"),
        None => {}
    }
    state.clipboard_items = clip_store.ui_entries();
    let tray_files = pin_store.as_ref().and_then(|s| s.tray().ok());
    let tray_files = tray_files.unwrap_or_default();
    let dnd = (state.config.modules.clipboard)
        .then(|| DataDeviceManagerState::bind(&globals, &qh).ok())
        .flatten()
        .map(drag::Dnd::new);
    let notification_store = if state.config.modules.notifications {
        let store = NotificationStore::open_default();
        if let Some(s) = &store {
            state.recent_notifications = s.list();
            state.dnd = s.dnd();
        }
        store
    } else {
        None
    };

    let mut event_loop: EventLoop<'static, IsleApp> = EventLoop::try_new()?;
    let loop_handle: LoopHandle<'static, IsleApp> = event_loop.handle();

    let mut app = IsleApp {
        registry_state: RegistryState::new(&globals),
        seat_state,
        output_state,
        compositor_state,
        shm,
        island,
        status: None,
        status_drawn: None,
        status_frame: StatusFrame::default(),
        status_hover: None,
        status_has_focus: false,
        status_release_pending: false,
        island_grab_pending: false,
        collapse_check_at: None,
        coverage_at: None,
        coverage_pending: false,
        opening_from_status: false,
        tray,
        notify,
        usb_seen: false,
        workspace: None,
        workspace_drawn: None,
        workspace_frame: WorkspaceFrame::default(),
        workspace_hover: None,
        _desktop_mgmt: desktop_mgmt,
        desktops: Vec::new(),
        layer_shell,
        viewporter,
        fractional_mgr,
        bg_effect_manager,
        blur_capable: false,
        _window_mgmt: window_mgmt,
        tracked_windows: HashMap::new(),
        island_output: None,
        panel: None,
        panel_drawn: None,
        island_flush: false,
        status_flush: false,
        workspace_flush: false,
        next_window_key: 1,
        data_control_mgr,
        data_control_dev: None,
        clip_store,
        pin_store,
        tray_files,
        dnd,
        clip_tx,
        pointer: None,
        keyboard: None,
        modifiers: Modifiers::default(),
        has_keyboard_focus: false,
        exit: false,
        closed_by_compositor: false,
        last_frame_instant: Instant::now(),
        last_clock_key: (99, 99),
        load: Default::default(),
        loop_handle: loop_handle.clone(),
        activation: ActivationState::bind(&globals, &qh).ok(),
        job_started: HashMap::new(),
        last_job_end: None,
        waiting_hooks: Vec::new(),
        next_permission_id: 1,
        session_windows: HashMap::new(),
        asked: HashMap::new(),
        hooked_agents: Vec::new(),
        pending_invoke: None,
        click_serial: None,
        timer_token: None,
        next_timer_deadline: None,
        pending_config_reload_at: None,
        state,
        renderer,
        clipboard,
        audio,
        control,
        pipe_io,
        event_sink,
        agy_usage,
        recorder,
        task_store,
        next_due: None,
        notification_store,
        next_volatile_notification_id: -1,
        scroll_accum: 0.0,
        last_notification: None,
    };

    if let Some(seat) = app.seat_state.seats().next() {
        app.ensure_data_control_device(&seat, &qh);
    }
    app.sync_status_surface(&qh);

    let qh_sys = qh.clone();
    let qh_clip = qh.clone();

    WaylandSource::new(conn.clone(), event_queue)
        .insert(loop_handle.clone())
        .map_err(|e| format!("failed to insert WaylandSource into calloop: {e}"))?;

    // Native Wayland captured clipboard payloads (images, files, text).
    loop_handle
        .insert_source(clip_rx, move |event, _, app| {
            if let ChannelEvent::Msg(captured) = event
                && app.clip_store.push_captured(captured)
            {
                let entries = app.clip_store.ui_entries();
                app.apply_command(IslandCommand::UpdateClipboard(entries), &qh_clip);
            }
        })
        .map_err(|e| format!("failed to insert clipboard capture channel: {e}"))?;

    // Zero-polling system event channel (PipeWire, PowerDevil, UPower, ConfigWatcher).
    loop_handle
        .insert_source(sys_rx, move |event, _, app| {
            if let ChannelEvent::Msg(sys_event) = event {
                app.handle_system_event(sys_event, &qh_sys);
            }
        })
        .map_err(|e| format!("failed to insert system event channel: {e}"))?;

    // `isle notify` socket: woken only when a client connects.
    match crate::ipc::bind() {
        Ok(listener) => {
            let qh_ipc = qh.clone();
            loop_handle
                .insert_source(
                    Generic::new(listener, Interest::READ, Mode::Level),
                    move |_, listener, app| {
                        while let Ok((stream, _)) = listener.accept() {
                            if let Some(req) = crate::ipc::read_request(&stream) {
                                if let Some(tab) = req.open.as_deref() {
                                    if tab == "scan" {
                                        app.run_control(ControlAction::ScanScreen);
                                    } else if tab == "files" {
                                        app.apply_command(IslandCommand::OpenFiles, &qh_ipc);
                                    } else if let Some(tab) = crate::ipc::tab_by_name(tab) {
                                        app.apply_command(IslandCommand::OpenTab(tab), &qh_ipc);
                                    }
                                    continue;
                                }
                                if let Some(text) = req.add {
                                    app.apply_command(
                                        if text.trim().is_empty() {
                                            IslandCommand::QuickAdd
                                        } else {
                                            IslandCommand::AddReminder(text)
                                        },
                                        &qh_ipc,
                                    );
                                    continue;
                                }
                                if req.agent.is_some() {
                                    app.on_agent(req, stream, &qh_ipc);
                                    continue;
                                }
                                app.push_notification(
                                    req.app.unwrap_or_else(|| "Terminal".to_string()),
                                    req.title,
                                    req.body,
                                    None,
                                    &qh_ipc,
                                );
                            }
                        }
                        Ok(PostAction::Continue)
                    },
                )
                .map_err(|e| format!("failed to insert isle.sock listener: {e}"))?;
            info!("listening for `isle notify` on $XDG_RUNTIME_DIR/isle.sock");
        }
        Err(err) => warn!("isle notify socket unavailable: {err}"),
    }

    // Exact-deadline adaptive maintenance timer: sleeps until the next minute when idle,
    // or tightens automatically for breathing pulse / transient expiry / Pomodoro 1Hz.
    app.refresh_next_due();
    let initial_delay = app.desired_maintenance_delay(Instant::now());
    app.arm_maintenance_timer(initial_delay, &qh);

    info!("isle event loop running on KWin Wayland");

    while !app.exit {
        event_loop.dispatch(None, &mut app)?;
    }
    if app.closed_by_compositor {
        return Err("the compositor closed the island surface".into());
    }
    Ok(())
}

fn apply_layer_position(
    layer: &LayerSurface,
    pos: &PositionConfig,
    configured_exclusive_zone: i32,
    flush_top: bool,
) {
    let anchor = match pos.anchor {
        PositionAnchor::TopCenter => Anchor::TOP,
        PositionAnchor::TopLeft => Anchor::TOP | Anchor::LEFT,
        PositionAnchor::TopRight => Anchor::TOP | Anchor::RIGHT,
        PositionAnchor::BottomCenter => Anchor::BOTTOM,
        PositionAnchor::BottomLeft => Anchor::BOTTOM | Anchor::LEFT,
        PositionAnchor::BottomRight => Anchor::BOTTOM | Anchor::RIGHT,
    };
    layer.set_anchor(anchor);

    // exclusive_zone = -1 tells KWin to ignore other panels' exclusive zones (e.g. Plasma top bar)
    // and anchor directly to the physical screen bezel.
    let zone = if pos.ignore_panels {
        -1
    } else {
        configured_exclusive_zone
    };
    layer.set_exclusive_zone(zone);

    let top = if pos.anchor.is_bottom() || flush_top {
        0
    } else {
        pos.offset_y
    };
    let bottom = if pos.anchor.is_bottom() {
        pos.offset_y
    } else {
        0
    };
    let left = if pos.anchor.is_left() {
        pos.offset_x
    } else {
        0
    };
    let right = if pos.anchor.is_right() {
        -pos.offset_x
    } else {
        0
    };
    layer.set_margin(top, right, bottom, left);
}

impl IsleApp {
    fn desired_maintenance_delay(&self, now: Instant) -> Duration {
        let mut delay = self.state.next_maintenance_delay(now);
        if let Some(due) = self.next_due {
            let left = due * 1000 - isle_core::clock::now().timestamp_millis();
            delay = delay.min(Duration::from_millis(left.max(0) as u64 + 5));
        }
        if let Some(at) = self.collapse_check_at {
            delay = delay.min(at.saturating_duration_since(now));
        }
        if self.coverage_pending
            && let Some(at) = self.coverage_at
        {
            delay = delay.min((at + COVERAGE_EVERY).saturating_duration_since(now));
        }
        if let Some(reload_at) = self.pending_config_reload_at {
            let rem = reload_at
                .saturating_duration_since(now)
                .max(Duration::from_millis(10));
            delay = delay.min(rem);
        }
        delay
    }

    fn arm_maintenance_timer(&mut self, delay: Duration, qh: &QueueHandle<Self>) {
        if let Some(tok) = self.timer_token.take() {
            self.loop_handle.remove(tok);
        }
        let qh_cb = qh.clone();
        self.next_timer_deadline = Some(Instant::now() + delay);
        match self
            .loop_handle
            .insert_source(Timer::from_duration(delay), move |_, _, app| {
                let now = Instant::now();
                app.on_maintenance_tick(now, &qh_cb);
                let next = app.desired_maintenance_delay(now);
                app.next_timer_deadline = Some(now + next);
                TimeoutAction::ToDuration(next)
            }) {
            Ok(tok) => self.timer_token = Some(tok),
            Err(err) => warn!("failed to arm maintenance timer: {err}"),
        }
    }

    fn ensure_timer_within(&mut self, now: Instant, qh: &QueueHandle<Self>) {
        let needed = self.desired_maintenance_delay(now);
        let desired_deadline = now + needed;
        let need_reschedule = match self.next_timer_deadline {
            Some(cur) => desired_deadline + Duration::from_millis(10) < cur,
            None => true,
        };
        if need_reschedule {
            self.arm_maintenance_timer(needed, qh);
        }
    }

    fn reload_config_and_theme(&mut self, now: Instant, qh: &QueueHandle<Self>) {
        let new_cfg = Config::load_or_create();
        let new_theme = ResolvedTheme::resolve(&new_cfg);
        if new_cfg == self.state.config && new_theme == self.state.theme {
            debug!("watched config/theme file changed with no effective delta; skipping reload");
            return;
        }
        info!("reloading isle config & theme");
        apply_layer_position(
            &self.island.layer,
            &new_cfg.position,
            if new_cfg.general.window_mode == isle_core::WindowMode::Panel {
                -1
            } else {
                new_cfg.general.exclusive_zone
            },
            self.island_flush,
        );
        if new_cfg.recorder != self.state.config.recorder {
            self.recorder.update_config(new_cfg.recorder.clone());
        }
        self.renderer.set_font_family(&new_theme.font_family);
        if new_cfg.modules.usage && self.agy_usage.is_none() {
            self.agy_usage = Some(spawn_agy_usage_monitor(self.event_sink.clone()));
        }
        if new_cfg.modules.tasks
            && self.task_store.is_none()
            && let Some(store) = TaskStore::open_default()
        {
            self.state.set_tasks(store.list());
            self.task_store = Some(store);
            self.refresh_next_due();
        }
        if new_cfg.modules.calendar && self.state.calendar_event_days.is_empty() {
            self.state.calendar_event_days = load_local_ics_event_days();
        }
        self.state.apply(
            IslandCommand::ReloadConfig(Box::new(new_cfg), Box::new(new_theme)),
            now,
        );
        self.island.invalidate_regions();
        self.schedule_draw(qh);
        self.status_drawn = None;
        self.sync_status_surface(qh);
        self.workspace_drawn = None;
        self.sync_workspace_surface(qh);
        self.sync_panel_surface(qh);
        self.recompute_coverage(qh);
        self.ensure_timer_within(now, qh);
    }

    fn handle_system_event(&mut self, event: SystemEvent, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        match event {
            SystemEvent::Network(status) => {
                self.apply_command(IslandCommand::UpdateNetwork(status), qh);
            }
            SystemEvent::NetworkList(list) => {
                self.apply_command(IslandCommand::UpdateNetworkList(list), qh);
            }
            SystemEvent::NetworkError {
                message,
                retry_password_for,
            } => {
                self.apply_command(
                    IslandCommand::NetworkError {
                        message,
                        retry_password_for,
                    },
                    qh,
                );
            }
            SystemEvent::AudioOutputs { outputs, default } => {
                let outputs = outputs
                    .into_iter()
                    .map(|(name, description)| isle_core::AudioOutput { name, description })
                    .collect();
                self.apply_command(IslandCommand::UpdateAudioOutputs(outputs, default), qh);
            }
            SystemEvent::KeyboardLayouts { layouts, current } => {
                self.state.keyboard_layouts = layouts;
                self.state.keyboard_layout = current;
                self.redraw_status_if_changed(qh);
            }
            SystemEvent::CameraInUse(in_use) => {
                self.apply_command(IslandCommand::SetCamera(in_use), qh);
                self.find_call(qh);
                self.redraw_status_if_changed(qh);
            }
            SystemEvent::BatteryTime(minutes) => {
                self.apply_command(IslandCommand::UpdateBatteryTime(minutes), qh);
            }
            SystemEvent::Phone(status) => {
                self.apply_command(IslandCommand::UpdatePhone(status), qh);
            }
            SystemEvent::Usb(drives) => {
                // A drive that was not there before: say so (not for the ones present at start).
                if self.usb_seen {
                    let new: Vec<String> = drives
                        .iter()
                        .filter(|d| !self.state.usb_drives.iter().any(|o| o.key == d.key))
                        .map(|d| d.label.clone())
                        .collect();
                    for label in new {
                        self.push_notification(
                            "USB".to_string(),
                            "Unidad conectada".to_string(),
                            format!("{label} · ábrela desde la píldora de estado"),
                            None,
                            qh,
                        );
                    }
                }
                self.usb_seen = true;
                self.state.usb_drives = drives;
                if self
                    .state
                    .tray_menu
                    .as_ref()
                    .is_some_and(|m| m.key == USB_MENU_KEY)
                {
                    self.state.tray_menu = usb_menu(&self.state.usb_drives);
                }
                self.redraw_status_if_changed(qh);
            }
            SystemEvent::Activities { list, current } => {
                self.state.workspaces.activities = list
                    .into_iter()
                    .map(|(id, name)| KdeActivity { id, name })
                    .collect();
                self.state.workspaces.current_activity = current;
                self.recompute_coverage(qh);
                self.sync_workspace_surface(qh);
                self.redraw_workspace_if_changed(qh);
            }
            SystemEvent::Tray(items) => {
                if let Some(menu) = &self.state.tray_menu
                    && !items.iter().any(|i| i.key == menu.key)
                {
                    self.state.tray_menu = None;
                }
                let sharing = items
                    .iter()
                    .find_map(|i| Some((i.key.clone(), i.sharing.clone()?)));
                self.state.tray_items = items;
                self.apply_command(IslandCommand::SetSharing(sharing), qh);
                self.redraw_status_if_changed(qh);
            }
            SystemEvent::TrayMenu { key, menu } => {
                match (menu, &mut self.state.tray_menu) {
                    (Some(root), Some(open)) if open.key == key => open.replace_root(root),
                    (Some(root), _) => {
                        let title = self
                            .state
                            .tray_items
                            .iter()
                            .find(|i| i.key == key)
                            .map(|i| i.title.clone())
                            .unwrap_or_default();
                        self.state.tray_menu = Some(TrayMenu::new(key, title, root));
                        self.state.animate_menu_in();
                    }
                    (None, _) => {
                        if self.state.tray_menu.as_ref().is_some_and(|m| m.key == key) {
                            self.state.tray_menu = None;
                        }
                    }
                }
                self.redraw_status_if_changed(qh);
            }
            SystemEvent::TrayAttention(title) => {
                self.push_notification(
                    title,
                    "Requiere tu atención".to_string(),
                    String::new(),
                    None,
                    qh,
                );
            }
            SystemEvent::Bluetooth(status) => {
                self.apply_command(IslandCommand::UpdateBluetooth(status), qh);
            }
            SystemEvent::BluetoothList(list) => {
                self.apply_command(IslandCommand::UpdateBluetoothList(list), qh);
            }
            SystemEvent::BluetoothError(message) => {
                self.apply_command(IslandCommand::BluetoothError(message), qh);
            }
            SystemEvent::NightLight(status) => {
                self.apply_command(IslandCommand::UpdateNightLight(status), qh);
            }
            SystemEvent::PowerProfile(status) => {
                self.apply_command(IslandCommand::UpdatePowerProfile(status), qh);
            }
            SystemEvent::ConfigOrThemeChanged => {
                // Trailing-edge 300ms debounce so Plasma/editor write bursts settle before reading.
                self.pending_config_reload_at = Some(now + Duration::from_millis(300));
                self.ensure_timer_within(now, qh);
            }
            SystemEvent::Volume {
                percent,
                muted,
                show_osd,
            } => {
                self.apply_command(
                    IslandCommand::UpdateVolume {
                        percent,
                        muted,
                        show_osd,
                    },
                    qh,
                );
            }
            SystemEvent::MicActive(app_name) => {
                self.apply_command(IslandCommand::SetMicActive(app_name), qh);
                self.find_call(qh);
            }
            SystemEvent::MicMute { muted, show_osd } => {
                self.apply_command(IslandCommand::UpdateMicMute { muted, show_osd }, qh);
            }
            SystemEvent::Brightness { percent, show_osd } => {
                self.apply_command(IslandCommand::UpdateBrightness { percent, show_osd }, qh);
            }
            SystemEvent::Battery { status, show_osd } => {
                self.apply_command(IslandCommand::UpdateBattery { status, show_osd }, qh);
            }
            SystemEvent::Notification {
                mut record,
                replaces,
            } => {
                if self.repeats_agent_alert(&record) {
                    if let Some(id) = record.server_id {
                        self.notify.close(id);
                    }
                    return;
                }
                if record.body.contains(AGY_ASKS) || record.summary.contains(AGY_ASKS) {
                    record.summary = "Antigravity".into();
                    record.body = "Necesita tu permiso".into();
                }
                self.last_notification = Some((
                    Instant::now(),
                    record.app.clone(),
                    record.desktop_entry.clone(),
                ));
                self.push_record(*record, replaces, qh);
            }
            SystemEvent::Job(job) => {
                self.job_started.entry(job.id).or_insert_with(Instant::now);
                self.apply_command(IslandCommand::UpdateJob(job), qh);
            }
            SystemEvent::JobEnded {
                id,
                cancelled,
                error,
            } => self.on_job_ended(id, cancelled, error, qh),
            SystemEvent::Downloaded(record) => {
                // With the browser's Plasma integration it was already shown as a job.
                let shown = !self.state.jobs.is_empty()
                    || self
                        .last_job_end
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(3));
                if !shown {
                    self.push_record(*record, false, qh);
                }
            }
            SystemEvent::Notice(record) => self.push_record(*record, false, qh),
            SystemEvent::Gadgets(gadgets) => {
                self.apply_command(IslandCommand::UpdateGadgets(gadgets), qh);
            }
            SystemEvent::KeepAwake(on) => {
                self.apply_command(IslandCommand::SetKeepAwake(on), qh);
                self.redraw_status_if_changed(qh);
            }
            SystemEvent::Shortcut(shortcut) => match shortcut {
                Shortcut::QuickAdd => self.apply_command(IslandCommand::QuickAdd, qh),
                Shortcut::Clipboard => {
                    self.apply_command(IslandCommand::OpenTab(ExpandedTab::Clipboard), qh);
                }
                Shortcut::Scan => self.run_control(ControlAction::ScanScreen),
                Shortcut::Files => self.apply_command(IslandCommand::OpenFiles, qh),
                Shortcut::Toggle => self.apply_command(IslandCommand::ToggleExpand, qh),
            },
            SystemEvent::FilesListed(files) => {
                self.apply_command(IslandCommand::UpdateFiles(files), qh);
            }
            SystemEvent::Dropped(list) => self.on_dropped(&list, qh),
            SystemEvent::Qr(qr) => self.apply_command(IslandCommand::ShowQr(qr), qh),
            SystemEvent::Scanned { text, code } => self.on_scanned(text, code, qh),
            SystemEvent::NotificationImage { server_id, image } => {
                self.apply_command(IslandCommand::SetNotificationImage(server_id, image), qh);
            }
            SystemEvent::NotificationGone { server_id, closed } => {
                self.apply_command(IslandCommand::NotificationGone { server_id, closed }, qh);
            }
            SystemEvent::LaunchFailed(id) => {
                self.apply_command(IslandCommand::ShowNotification(id), qh);
            }
            SystemEvent::ClipboardUpdated(items) => {
                // If native ext-data-control-v1 is active, only seed initial text from Klipper when empty
                // so binary images & files captured by Wayland are preserved faithfully.
                if self.data_control_mgr.is_some() {
                    if self.clip_store.seed_from_klipper_if_empty(&items) {
                        let entries = self.clip_store.ui_entries();
                        self.apply_command(IslandCommand::UpdateClipboard(entries), qh);
                    }
                } else {
                    self.apply_command(IslandCommand::UpdateClipboard(items), qh);
                }
            }
            SystemEvent::AgyUsageUpdated(usage) => {
                self.apply_command(IslandCommand::UpdateAgyUsage(usage), qh);
            }
            SystemEvent::InfoToast {
                title,
                failed,
                subtitle,
            } => {
                self.apply_command(
                    IslandCommand::TriggerTransient(
                        TransientEvent::Info {
                            title,
                            failed,
                            subtitle,
                        },
                        Duration::from_millis(2400),
                    ),
                    qh,
                );
            }
            SystemEvent::RecorderUpdated {
                recording,
                obs_connected,
                gsr_available,
            } => {
                self.apply_command(
                    IslandCommand::UpdateRecorderInfo {
                        recording,
                        obs_connected,
                        gsr_available,
                    },
                    qh,
                );
            }
        }
    }

    fn refresh_next_due(&mut self) {
        let tasks = self.task_store.as_ref().and_then(TaskStore::next_due);
        let snoozed = self
            .notification_store
            .as_ref()
            .and_then(NotificationStore::next_snooze);
        self.next_due = tasks.into_iter().chain(snoozed).min();
    }

    /// Alerts the reminders and put-off notifications whose time has come.
    fn ring_due(&mut self, qh: &QueueHandle<Self>) {
        let clock = isle_core::clock::now();
        let now = clock.timestamp();
        if self.next_due.is_none_or(|due| due > now) {
            return;
        }
        let tasks = self.task_store.as_ref().map(|s| s.take_due(now));
        let snoozed = self
            .notification_store
            .as_ref()
            .map(|s| s.take_snoozed(now));
        self.refresh_next_due();
        if self.next_due.is_some_and(|due| due <= now) {
            // The store cannot move them on: do not spin.
            warn!("could not update the reminders: {tasks:?} {snoozed:?}");
            self.next_due = Some(now + 60);
        }
        for task in tasks.and_then(Result::ok).unwrap_or_default() {
            let late = task.due.is_some_and(|due| now - due > 120);
            let when = task.when().unwrap_or_default();
            self.state.forget_reminder(task.id, Instant::now());
            let draft = NotificationRecord {
                app: "Recordatorio".into(),
                summary: task.title,
                body: if late { format!("Era: {when}") } else { when },
                urgent: true,
                task: Some(task.id),
                ..Default::default()
            };
            self.push_record(draft, false, qh);
        }
        for record in snoozed.and_then(Result::ok).unwrap_or_default() {
            // Still in the history: with its buttons, if the app lives.
            let live = self.state.recent_notifications.iter();
            match live.clone().find(|n| n.id == record.id).cloned() {
                Some(live) => {
                    let back = NotificationRecord {
                        urgent: true,
                        time_label: clock.format("%H:%M").to_string(),
                        ..live
                    };
                    self.apply_command(IslandCommand::PushNotification(back), qh);
                }
                None => {
                    let back = NotificationRecord {
                        urgent: true,
                        ..record
                    };
                    self.push_record(back, false, qh);
                }
            }
        }
        if let Some(store) = &self.task_store {
            self.state.set_tasks(store.list());
        }
        self.schedule_draw(qh);
    }

    fn snooze(&mut self, record: &NotificationRecord, time: isle_core::Snooze) {
        let until = time.until(isle_core::clock::now().naive_local());
        let due = isle_core::when::to_epoch(until);
        let moved = record
            .task
            .zip(self.task_store.as_ref())
            .is_some_and(|(task, store)| store.snooze(task, due).unwrap_or(false));
        if !moved
            && let Some(store) = &self.notification_store
            && let Err(err) = store.snooze(record, due)
        {
            warn!("SQLite snooze failed: {err}");
        }
        if let Some(store) = self.task_store.as_ref().filter(|_| moved) {
            self.state.set_tasks(store.list());
        }
        self.refresh_next_due();
    }

    fn on_maintenance_tick(&mut self, now: Instant, qh: &QueueHandle<Self>) {
        self.ring_due(qh);
        if self.coverage_pending
            && self
                .coverage_at
                .is_none_or(|at| now.duration_since(at) >= COVERAGE_EVERY)
        {
            self.recompute_coverage(qh);
        }
        if let Some(reload_at) = self.pending_config_reload_at
            && now >= reload_at
        {
            self.pending_config_reload_at = None;
            self.reload_config_and_theme(now, qh);
        }

        if self.collapse_check_at.is_some_and(|at| now >= at) {
            self.collapse_check_at = None;
            debug!(focus = self.has_keyboard_focus, "collapse check");
            if !self.has_keyboard_focus && self.state.mode == IslandMode::Expanded {
                self.apply_command(IslandCommand::Collapse, qh);
            }
        }

        let dt = now.duration_since(self.last_frame_instant).as_secs_f32();
        self.last_frame_instant = now;
        let dirty = self.state.tick(dt, now);
        let pulsing = self.state.has_ambient_pulse();

        let local = chrono::Local::now();
        let clock_key = (local.hour(), local.minute());
        let clock_changed = clock_key != self.last_clock_key;
        if clock_changed {
            self.last_clock_key = clock_key;
            self.check_power_off(qh);
            self.check_load(qh);
        }

        if dirty || clock_changed || pulsing || self.state.island_flush() != self.island_flush {
            self.schedule_draw(qh);
        }
        self.redraw_status_if_changed(qh);
        self.redraw_workspace_if_changed(qh);
    }

    fn apply_command(&mut self, cmd: IslandCommand, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        // Open = the keyboard is the island's: expanded, or writing a reply.
        let was_expanded = self.state.mode == IslandMode::Expanded || self.state.reply.is_some();
        if self.state.apply(cmd, now) {
            // First, so that whatever the command opens or focuses wins.
            if was_expanded && self.state.mode != IslandMode::Expanded && self.state.reply.is_none()
            {
                self.return_focus();
            }
            if let Some(clip_id) = self.state.pending_clipboard_select.take() {
                self.activate_clipboard_item(clip_id, qh);
            }
            if let Some(urls) = self.state.pending_drag.take() {
                self.drag_out(urls, qh);
            }
            for (urls, op) in std::mem::take(&mut self.state.pending_file_ops) {
                self.run_file_op(urls, op, qh);
            }
            if std::mem::take(&mut self.state.pending_files_list) {
                self.list_files();
            }
            for (id, op) in std::mem::take(&mut self.state.pending_clips) {
                self.run_clip_op(id, op);
            }
            if self.state.pending_clipboard_clear {
                self.state.pending_clipboard_clear = false;
                // Only clears Isle's shelf (never wipes KDE Klipper's global history!).
                self.clip_store.clear();
            }
            if let Some(force) = self.state.pending_agy_refresh.take() {
                if self.agy_usage.is_none() && self.state.config.modules.usage {
                    self.agy_usage = Some(spawn_agy_usage_monitor(self.event_sink.clone()));
                }
                if let Some(agy) = &self.agy_usage {
                    agy.request_refresh(force);
                }
            }
            if let Some(key) = self.state.pending_stop_sharing.take() {
                self.tray.send(TrayAction::Stop { key });
            }
            if let Some(key) = self.state.pending_call_window.take()
                && let Some((win, _)) = self.tracked_windows.get(&key)
            {
                raise(win);
            }
            if let Some(record) = self.state.pending_focus.take() {
                self.go_to_notification(&record, qh);
            }
            for (id, answer) in std::mem::take(&mut self.state.pending_permissions) {
                self.answer_permission(id, answer);
            }
            for server_id in std::mem::take(&mut self.state.pending_notif_close) {
                self.notify.close(server_id);
            }
            if let Some((record, action)) = self.state.pending_notif_action.take() {
                self.run_notification_action(record, action, qh);
            }
            if let Some(action) = self.state.pending_recorder_action.take() {
                self.recorder.send_action(action);
            }
            if !self.state.pending_task_mutations.is_empty() {
                let mutations: Vec<TaskMutation> =
                    std::mem::take(&mut self.state.pending_task_mutations);
                if let Some(store) = &self.task_store {
                    for m in mutations {
                        let res = match m {
                            TaskMutation::Add(reminder) => store.add_reminder(&reminder),
                            TaskMutation::Complete(id) => store.complete(id),
                            TaskMutation::Toggle(id) => store.toggle(id),
                            TaskMutation::Delete(id) => store.delete(id),
                            TaskMutation::ClearCompleted => store.clear_completed(),
                        };
                        if let Err(err) = res {
                            warn!("SQLite task mutation failed: {err}");
                        }
                    }
                    self.state.set_tasks(store.list());
                }
                self.refresh_next_due();
            }
            for (record, time) in std::mem::take(&mut self.state.pending_snoozes) {
                self.snooze(&record, time);
            }
            if !self.state.pending_notification_mutations.is_empty() {
                let mutations: Vec<NotificationMutation> =
                    std::mem::take(&mut self.state.pending_notification_mutations);
                if let Some(store) = &self.notification_store {
                    for m in &mutations {
                        if let Err(err) = store.apply(m) {
                            warn!("SQLite notification mutation failed: {err}");
                        }
                    }
                }
            }

            let is_expanded = self.state.mode == IslandMode::Expanded || self.state.reply.is_some();
            if was_expanded && !is_expanded {
                // Closed, the island never takes the keyboard, so clicking an alert does not
                // steal it.
                self.island_grab_pending = false;
                self.set_kbd_interactivity(KeyboardInteractivity::None);
                // Opened from the status pill: hand its keyboard focus back too.
                self.collapse_check_at = None;
                self.release_status_focus();
            } else if self.state.drop_hover {
                // Open only for a drag from another app, which keeps the keyboard.
            } else if is_expanded
                && !was_expanded
                && !self.has_keyboard_focus
                && !self.opening_from_status
            {
                // Take focus so Esc and a click elsewhere close it.
                self.island_grab_pending = true;
                self.set_kbd_interactivity(KeyboardInteractivity::Exclusive);
            } else if is_expanded && !self.island_grab_pending {
                self.set_kbd_interactivity(KeyboardInteractivity::OnDemand);
            }

            self.schedule_draw(qh);
            self.ensure_timer_within(now, qh);
        }
        for action in std::mem::take(&mut self.state.pending_controls) {
            self.run_control(action);
        }
        if let Some(isle_core::Offer::CloseApp(pid, start)) = self.state.pending_offer.take() {
            self.close_app(pid, start);
        }
        self.redraw_status_if_changed(qh);
        self.redraw_workspace_if_changed(qh);
    }

    /// Creates or removes the workspace pill: enabled and more than one desktop/activity.
    fn sync_workspace_surface(&mut self, qh: &QueueHandle<Self>) {
        let cfg = &self.state.config;
        let wanted = cfg.workspace_pill.enabled && self.state.workspaces.worth_showing();
        if !wanted {
            if self.workspace.take().is_some() {
                self.workspace_frame = WorkspaceFrame::default();
                self.workspace_drawn = None;
            }
            return;
        }
        if self.workspace.is_none() {
            let globals = SurfaceGlobals {
                compositor: &self.compositor_state,
                layer_shell: &self.layer_shell,
                shm: &self.shm,
                viewporter: self.viewporter.as_ref(),
                fractional: self.fractional_mgr.as_ref(),
                bg_effect: self.bg_effect_manager.as_ref(),
                qh,
            };
            let layer = match cfg.general.layer {
                LayerKind::Overlay => Layer::Overlay,
                LayerKind::Top => Layer::Top,
            };
            match IslandSurface::create(
                &globals,
                SurfaceKind::Workspace,
                layer,
                "isle-workspaces",
                WORKSPACE_CANVAS_WIDTH,
                WORKSPACE_CANVAS_HEIGHT,
            ) {
                Ok(surface) => self.workspace = Some(surface),
                Err(err) => {
                    warn!("workspace pill unavailable: {err}");
                    return;
                }
            }
        }
        let Some(ws) = &mut self.workspace else {
            return;
        };
        ws.layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        ws.layer
            .set_exclusive_zone(if cfg.position.ignore_panels || self.state.panel_mode() {
                -1
            } else {
                0
            });
        let top = if self.workspace_flush {
            0
        } else {
            cfg.position.offset_y
        };
        ws.layer.set_margin(top, 0, 0, cfg.workspace_pill.offset_x);
        ws.invalidate_regions();
        ws.layer.commit();
        self.workspace_drawn = None;
    }

    fn redraw_workspace_if_changed(&mut self, qh: &QueueHandle<Self>) {
        if self.workspace.is_some()
            && self.workspace_drawn.as_ref() != Some(&self.state.workspace_view())
        {
            self.draw_workspace(qh);
        }
    }

    fn draw_workspace(&mut self, qh: &QueueHandle<Self>) {
        let Some(ws) = &mut self.workspace else {
            return;
        };
        if !ws.configured {
            return;
        }
        if ws.frame_pending {
            ws.needs_redraw = true;
            return;
        }
        ws.needs_redraw = false;
        let view = self.state.workspace_view();
        let scale = ws.scale();
        let (buf_w, buf_h) = ws.buffer_size();
        let Some((buffer, canvas)) = ws.create_buffer() else {
            return;
        };
        let (frame, damage) =
            self.renderer
                .render_workspace(&view, &self.state.theme, canvas, buf_w, buf_h, scale);
        let shapes: Vec<PillRect> = frame.pill.into_iter().collect();
        let input: Vec<RectI32> = shapes
            .iter()
            .map(|p| dodge_input_rect(p, view.flush))
            .collect();
        ws.sync_input_region(&self.compositor_state, &input);
        let flush = view.flush;
        if flush != self.workspace_flush {
            self.workspace_flush = flush;
            let cfg = &self.state.config;
            let top = if flush { 0 } else { cfg.position.offset_y };
            ws.layer.set_margin(top, 0, 0, cfg.workspace_pill.offset_x);
        }
        let want_blur = self.blur_capable && self.state.theme.blur_enabled && view.merge < 500;
        ws.sync_blur_region(&self.compositor_state, &shapes, want_blur, false);
        ws.present(qh, buffer, damage, false);
        self.workspace_frame = frame;
        self.workspace_drawn = Some(view);
    }

    fn sync_desktops(&mut self, qh: &QueueHandle<Self>) {
        self.state.workspaces.desktops = self.desktops.iter().map(|(_, d)| d.clone()).collect();
        self.recompute_coverage(qh);
        self.sync_workspace_surface(qh);
        self.redraw_workspace_if_changed(qh);
    }

    fn workspace_pointer_event(&mut self, event: &PointerEvent, qh: &QueueHandle<Self>) {
        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
        let hit = self.workspace_frame.hit(x, y);
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                self.state.workspace_dodge.set_hovered(true, Instant::now());
                self.ensure_timer_within(Instant::now(), qh);
                if hit != self.workspace_hover || self.state.workspaces.pointer.is_none() {
                    self.workspace_hover = hit;
                    self.state.workspaces.pointer = Some((x as i32, y as i32));
                }
            }
            PointerEventKind::Leave { .. } => {
                self.state
                    .workspace_dodge
                    .set_hovered(false, Instant::now());
                self.ensure_timer_within(Instant::now(), qh);
                self.workspace_hover = None;
                self.state.workspaces.pointer = None;
            }
            PointerEventKind::Press {
                button: BTN_LEFT, ..
            } => match hit {
                Some(WorkspaceHitKind::Desktop(i)) => {
                    if let Some((proxy, _)) = self.desktops.get(i) {
                        proxy.request_activate();
                    }
                }
                Some(WorkspaceHitKind::Activity) => {
                    if let Some(next) = self.state.workspaces.next_activity() {
                        self.control
                            .send(ControlAction::SetActivity(next.id.clone()));
                    }
                }
                None => {}
            },
            PointerEventKind::Axis { vertical, .. } => {
                self.scroll_accum += vertical.absolute;
                while self.scroll_accum.abs() >= 15.0 {
                    let step = self.scroll_accum.signum() as i32;
                    self.scroll_accum -= step as f64 * 15.0;
                    let target = self
                        .state
                        .workspaces
                        .desktop_after(step)
                        .map(|d| d.id.clone());
                    if let Some(id) = target
                        && let Some((proxy, _)) = self.desktops.iter().find(|(_, d)| d.id == id)
                    {
                        proxy.request_activate();
                    }
                }
            }
            _ => {}
        }
        self.redraw_workspace_if_changed(qh);
    }

    /// Audio and settings run here; D-Bus toggles go to the `isle-runtime` thread.
    fn run_control(&mut self, action: ControlAction) {
        match action {
            ControlAction::SetVolume(p) => self.audio.set_volume(p),
            ControlAction::AdjustVolume(d) => self.audio.adjust_volume(d),
            ControlAction::SetAudioOutput(name) => self.audio.set_default_sink(name),
            ControlAction::ToggleMute => self.audio.toggle_mute(),
            ControlAction::ToggleMicMute => self.audio.toggle_mic_mute(),
            ControlAction::OpenSettings(module) => {
                // `setsid -f` detaches System Settings so it is never left as our zombie.
                if let Err(err) = std::process::Command::new("setsid")
                    .args(["-f", "systemsettings", module])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                {
                    warn!("cannot open System Settings ({module}): {err}");
                }
            }
            ControlAction::ScanScreen => {
                let sink = self.event_sink.clone();
                std::thread::spawn(move || isle_integrations::scan::scan_region(&sink));
            }
            other => self.control.send(other),
        }
    }

    /// Copies what was read from the screen; a link in a code can be opened right away.
    fn on_scanned(&mut self, text: String, code: bool, qh: &QueueHandle<Self>) {
        let copied =
            crate::clipboard_wl::text_clip(&text).is_some_and(|clip| self.copy_clip(clip, qh));
        if code && copied && isle_core::clip::flavor(&text) == isle_core::Flavor::Link {
            let draft = NotificationRecord {
                app: "Código QR".into(),
                summary: "Enlace copiado".into(),
                body: text.clone(),
                link: Some(text),
                ..Default::default()
            };
            return self.push_record(draft, false, qh);
        }
        let event = TransientEvent::Info {
            title: match (copied, code) {
                (false, _) => "No se pudo copiar",
                (true, true) => "Código copiado",
                (true, false) => "Texto copiado",
            }
            .to_string(),
            failed: !copied,
            subtitle: text.split_whitespace().collect::<Vec<_>>().join(" "),
        };
        self.apply_command(
            IslandCommand::TriggerTransient(event, Duration::from_millis(2400)),
            qh,
        );
    }

    fn list_files(&self) {
        let (tray, sink) = (self.tray_files.clone(), self.event_sink.clone());
        std::thread::spawn(move || isle_integrations::files::list(tray, &sink));
    }

    fn toast(&mut self, title: &str, subtitle: String, failed: bool, qh: &QueueHandle<Self>) {
        let event = TransientEvent::Info {
            title: title.to_string(),
            failed,
            subtitle,
        };
        let shown = Duration::from_millis(2400);
        self.apply_command(IslandCommand::TriggerTransient(event, shown), qh);
    }

    /// Carries out a button of a file card, or of the whole tray.
    fn run_file_op(&mut self, urls: Vec<String>, op: FileCardOp, qh: &QueueHandle<Self>) {
        match op {
            FileCardOp::Open => {
                for url in &urls {
                    spawn_detached(&["xdg-open", url]);
                }
            }
            FileCardOp::Phone => self.send_to_phone(isle_core::PhoneOp::Urls(urls)),
            FileCardOp::Folder => urls.into_iter().take(1).for_each(show_in_folder),
            FileCardOp::Copy => {
                let copied = match urls.as_slice() {
                    [url] => isle_core::file_url_path(url)
                        .is_some_and(|path| self.copy_file_to_clipboard(url, &path, qh)),
                    many => crate::clipboard_wl::file_clip(&many.join("\r\n"), None)
                        .is_some_and(|clip| self.copy_clip(clip, qh)),
                };
                let what = match urls.as_slice() {
                    [url] => drag::file_name(url),
                    many => format!("{} archivos", many.len()),
                };
                let title = if copied {
                    "Copiado"
                } else {
                    "No se pudo copiar"
                };
                self.toast(title, what, !copied, qh);
            }
            FileCardOp::Keep | FileCardOp::Release => {
                let keep = op == FileCardOp::Keep;
                self.tray_files.retain(|u| !urls.contains(u));
                for url in urls {
                    if let Some(Err(err)) =
                        self.pin_store.as_ref().map(|s| s.set_in_tray(&url, keep))
                    {
                        warn!("SQLite tray update failed: {err}");
                    }
                    if keep {
                        self.tray_files.insert(0, url);
                    }
                }
                self.list_files();
            }
        }
    }

    fn send_to_phone(&mut self, op: isle_core::PhoneOp) {
        if let Some(phone) = self.state.phone.clone() {
            self.run_control(ControlAction::Phone(phone, op));
        }
    }

    /// Carries out a button of a clipboard card.
    fn run_clip_op(&mut self, id: i32, op: ClipOp) {
        let Some(clip) = self.clip_store.get_by_id(id).cloned() else {
            return;
        };
        let text = clip.text().unwrap_or_default().trim().to_string();
        let sink = self.event_sink.clone();
        let stored = match op {
            ClipOp::Pin => {
                let now = self.clip_store.toggle_pin(id).map(|c| c.pinned);
                match (now, &self.pin_store, clip.payloads.first()) {
                    (Some(true), Some(pins), Some((mime, data))) => pins.add(clip.hash, mime, data),
                    (Some(false), Some(pins), _) => pins.remove(clip.hash),
                    _ => Ok(()),
                }
            }
            ClipOp::Delete => {
                self.clip_store.delete(id);
                match &self.pin_store {
                    Some(pins) if clip.pinned => pins.remove(clip.hash),
                    _ => Ok(()),
                }
            }
            ClipOp::Open if clip.kind == isle_core::ClipboardKind::Files => {
                let uris = clip.payloads.iter().find(|(m, _)| m == "text/uri-list");
                let uris = uris.map(|(_, b)| String::from_utf8_lossy(b).into_owned());
                let uris = uris.unwrap_or_default();
                if let Some(url) = uris.lines().find(|l| l.starts_with("file://")) {
                    show_in_folder(url.trim().to_string());
                }
                Ok(())
            }
            ClipOp::Open => {
                if isle_core::clip::flavor(&text) == isle_core::Flavor::Link {
                    spawn_detached(&["xdg-open", &text]);
                }
                Ok(())
            }
            ClipOp::Phone => {
                match crate::clipboard_wl::phone_op(&clip) {
                    Ok(op) => self.send_to_phone(op),
                    Err(why) => sink(SystemEvent::InfoToast {
                        title: "No se pudo enviar".into(),
                        failed: true,
                        subtitle: why,
                    }),
                }
                Ok(())
            }
            ClipOp::Qr => {
                std::thread::spawn(move || {
                    sink(match isle_integrations::scan::encode_qr(&text) {
                        Ok(qr) => SystemEvent::Qr(qr),
                        Err(why) => SystemEvent::InfoToast {
                            title: "Sin código QR".into(),
                            failed: true,
                            subtitle: why,
                        },
                    });
                });
                Ok(())
            }
            ClipOp::Scan => {
                let picture = clip.payloads.into_iter();
                if let Some((_, data)) = picture.into_iter().find(|(m, _)| m.starts_with("image/"))
                {
                    std::thread::spawn(move || isle_integrations::scan::scan_bytes(&data, &sink));
                }
                Ok(())
            }
        };
        if let Err(err) = stored {
            warn!("SQLite clipboard pin failed: {err}");
        }
        self.state.clipboard_items = self.clip_store.ui_entries();
    }

    /// Creates, moves or removes the status pill surface to match `[status_pill]`.
    fn sync_status_surface(&mut self, qh: &QueueHandle<Self>) {
        let cfg = &self.state.config;
        if !cfg.status_pill.enabled {
            if self.status.take().is_some() {
                info!("status pill disabled");
            }
            self.status_frame = StatusFrame::default();
            return;
        }
        if self.status.is_none() {
            let globals = SurfaceGlobals {
                compositor: &self.compositor_state,
                layer_shell: &self.layer_shell,
                shm: &self.shm,
                viewporter: self.viewporter.as_ref(),
                fractional: self.fractional_mgr.as_ref(),
                bg_effect: self.bg_effect_manager.as_ref(),
                qh,
            };
            let layer = match cfg.general.layer {
                LayerKind::Overlay => Layer::Overlay,
                LayerKind::Top => Layer::Top,
            };
            match IslandSurface::create(
                &globals,
                SurfaceKind::Status,
                layer,
                "isle-status",
                STATUS_CANVAS_WIDTH,
                STATUS_PILL_CANVAS_HEIGHT,
            ) {
                Ok(surface) => self.status = Some(surface),
                Err(err) => {
                    warn!("status pill unavailable: {err}");
                    return;
                }
            }
        }
        let Some(status) = &mut self.status else {
            return;
        };
        status.layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        status
            .layer
            .set_exclusive_zone(if cfg.position.ignore_panels || self.state.panel_mode() {
                -1
            } else {
                0
            });
        let top = if self.status_flush {
            0
        } else {
            cfg.position.offset_y
        };
        status.layer.set_margin(top, cfg.status_pill.offset_x, 0, 0);
        status.invalidate_regions();
        status.layer.commit();
        self.status_drawn = None;
    }

    fn redraw_status_if_changed(&mut self, qh: &QueueHandle<Self>) {
        if self.status.is_some() && self.status_drawn.as_ref() != Some(&self.state.status_view()) {
            self.draw_status(qh);
        }
    }

    fn draw_status(&mut self, qh: &QueueHandle<Self>) {
        let Some(status) = &mut self.status else {
            return;
        };
        if !status.configured {
            return;
        }
        if status.frame_pending {
            status.needs_redraw = true;
            return;
        }
        status.needs_redraw = false;
        let view = self.state.status_view();
        // Tall canvas only while a tray menu is open; the next configure redraws.
        let height = if view.tray_menu.is_some() {
            STATUS_CANVAS_HEIGHT
        } else {
            STATUS_PILL_CANVAS_HEIGHT
        };
        if status.height() != height {
            status.resize(&self.shm, STATUS_CANVAS_WIDTH, height);
            return;
        }
        let scale = status.scale();
        let (buf_w, buf_h) = status.buffer_size();
        let Some((buffer, canvas)) = status.create_buffer() else {
            return;
        };
        let (frame, damage) =
            self.renderer
                .render_status(&view, &self.state.theme, canvas, buf_w, buf_h, scale);
        let shapes: Vec<PillRect> = frame.pill.into_iter().chain(frame.menu).collect();
        let input: Vec<RectI32> = shapes
            .iter()
            .map(|p| dodge_input_rect(p, view.flush))
            .collect();
        status.sync_input_region(&self.compositor_state, &input);
        let flush = view.flush;
        if flush != self.status_flush {
            self.status_flush = flush;
            let cfg = &self.state.config;
            let top = if flush { 0 } else { cfg.position.offset_y };
            status.layer.set_margin(top, cfg.status_pill.offset_x, 0, 0);
        }
        let want_blur = self.blur_capable && self.state.theme.blur_enabled && view.merge < 500;
        status.sync_blur_region(&self.compositor_state, &shapes, want_blur, false);
        status.present(qh, buffer, damage, false);
        self.status_frame = frame;
        self.status_drawn = Some(view);
    }

    /// Persists a notification (when the history is enabled) and shows it in the island.
    fn push_notification(
        &mut self,
        app: String,
        summary: String,
        body: String,
        desktop_entry: Option<String>,
        qh: &QueueHandle<Self>,
    ) {
        let draft = NotificationRecord {
            app,
            summary,
            body,
            desktop_entry,
            ..Default::default()
        };
        self.push_record(draft, false, qh);
    }

    /// Persists `draft` (id and time are assigned here) and alerts; with `replaces`, updates
    /// the live record carrying the same server id instead, without a new alert.
    fn push_record(&mut self, draft: NotificationRecord, replaces: bool, qh: &QueueHandle<Self>) {
        if !self.state.config.modules.notifications {
            return;
        }
        if replaces
            && let Some(old) = self
                .state
                .recent_notifications
                .iter()
                .find(|n| n.server_id.is_some() && n.server_id == draft.server_id)
        {
            let news = !isle_core::is_progress_update(old, &draft);
            let updated = NotificationRecord {
                id: old.id,
                time_label: if news {
                    isle_core::clock::now().format("%H:%M").to_string()
                } else {
                    old.time_label.clone()
                },
                // The picture loads apart: keep the old one meanwhile.
                image: match draft.image {
                    isle_core::TrayIcon::None => old.image.clone(),
                    image => image,
                },
                ..draft
            };
            if news
                && let Some(store) = &self.notification_store
                && let Err(err) = store.update(updated.id, &updated.summary, &updated.body)
            {
                warn!("SQLite notification update failed: {err}");
            }
            self.apply_command(IslandCommand::UpdateNotification(updated), qh);
            return;
        }
        let stored = self.notification_store.as_ref().and_then(|store| {
            store
                .insert(
                    &draft.app,
                    &draft.summary,
                    &draft.body,
                    draft.desktop_entry.as_deref(),
                    &draft.urls,
                )
                .map_err(|err| warn!("SQLite notification insert failed: {err}"))
                .ok()
        });
        let record = match stored {
            Some(row) => NotificationRecord {
                id: row.id,
                time_label: row.time_label,
                ..draft
            },
            None => {
                let id = self.next_volatile_notification_id;
                self.next_volatile_notification_id -= 1;
                NotificationRecord {
                    id,
                    time_label: isle_core::clock::now().format("%H:%M").to_string(),
                    ..draft
                }
            }
        };
        self.apply_command(IslandCommand::PushNotification(record), qh);
    }

    /// Carries out a notification button: the app's action, or isle's file operations.
    fn run_notification_action(
        &mut self,
        record: NotificationRecord,
        action: PendingNotifAction,
        qh: &QueueHandle<Self>,
    ) {
        match action {
            PendingNotifAction::App { server_id, key } => {
                self.invoke_with_token(server_id, key, qh);
                // Not every app uses the token: raise its window too.
                self.focus_notification_window(&record);
            }
            PendingNotifAction::Reply { server_id, text } => self.notify.reply(server_id, text),
            PendingNotifAction::Link(url) => spawn_detached(&["xdg-open", &url]),
            PendingNotifAction::File { url, op } => {
                let Some(path) = isle_core::file_url_path(&url) else {
                    return;
                };
                match op {
                    FileOp::Copy => {
                        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                        let copied = self.copy_file_to_clipboard(&url, &path, qh);
                        self.apply_command(
                            IslandCommand::TriggerTransient(
                                TransientEvent::Info {
                                    title: if copied {
                                        "Copiado"
                                    } else {
                                        "No se pudo copiar"
                                    }
                                    .to_string(),
                                    failed: !copied,
                                    subtitle: name,
                                },
                                Duration::from_millis(2400),
                            ),
                            qh,
                        );
                    }
                    FileOp::Edit => spawn_detached(&["spectacle", "--edit-existing", &path]),
                    FileOp::Trash => {
                        let sink = self.event_sink.clone();
                        std::thread::spawn(move || {
                            let trashed = std::process::Command::new("gio")
                                .args(["trash", "--", &path])
                                .stdout(std::process::Stdio::null())
                                .stderr(std::process::Stdio::null())
                                .status()
                                .is_ok_and(|s| s.success());
                            sink(SystemEvent::InfoToast {
                                title: if trashed {
                                    "En la papelera"
                                } else {
                                    "No se pudo borrar"
                                }
                                .to_string(),
                                failed: !trashed,
                                subtitle: path.rsplit('/').next().unwrap_or(&path).to_string(),
                            });
                        });
                    }
                    FileOp::Open => spawn_detached(&["xdg-open", &url]),
                    FileOp::Folder => {
                        show_in_folder(url);
                    }
                }
            }
        }
    }

    /// Announces how a copy ended, unless it was too short to matter or the user cancelled.
    fn on_job_ended(
        &mut self,
        id: u32,
        cancelled: bool,
        error: Option<String>,
        qh: &QueueHandle<Self>,
    ) {
        self.last_job_end = Some(Instant::now());
        let long = self
            .job_started
            .remove(&id)
            .is_some_and(|at| at.elapsed() >= LONG_JOB);
        let job = self.state.jobs.iter().find(|j| j.id == id).cloned();
        self.apply_command(IslandCommand::EndJob(id), qh);
        let Some(job) = job.filter(|_| !cancelled && (long || error.is_some())) else {
            return;
        };
        let what = match job.title.as_str() {
            "" => "Trabajo con archivos",
            title => title,
        };
        let outcome = match error.as_deref() {
            None => format!("{what}: terminado"),
            Some("") => format!("{what}: falló"),
            Some(error) => format!("{what}: {error}"),
        };
        let draft = NotificationRecord {
            app: "Archivos".into(),
            summary: if job.detail.is_empty() {
                "Archivos".into()
            } else {
                job.detail
            },
            body: outcome,
            urls: job.dest.into_iter().collect(),
            icon: isle_core::TrayIcon::Named {
                name: "system-file-manager".into(),
                theme_path: String::new(),
            },
            ..Default::default()
        };
        self.push_record(draft, false, qh);
    }

    /// Puts an attached file on the clipboard (pixels too for images up to 12 MiB).
    fn copy_file_to_clipboard(&mut self, url: &str, path: &str, qh: &QueueHandle<Self>) -> bool {
        let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "webp" => Some("image/webp"),
            _ => None,
        };
        let image = match mime {
            Some(mime) => {
                let fits = std::fs::metadata(path)
                    .is_ok_and(|m| m.len() as usize <= crate::clipboard_wl::MAX_IMAGE_BYTES);
                if !fits {
                    return false;
                }
                match std::fs::read(path) {
                    Ok(bytes) => Some((mime, bytes)),
                    Err(err) => {
                        warn!("cannot read {path}: {err}");
                        return false;
                    }
                }
            }
            None => None,
        };
        let Some(clip) = crate::clipboard_wl::file_clip(url, image) else {
            return false;
        };
        self.copy_clip(clip, qh)
    }

    /// Makes `clip` the clipboard's content.
    fn copy_clip(
        &mut self,
        clip: crate::clipboard_wl::CapturedClip,
        qh: &QueueHandle<Self>,
    ) -> bool {
        if self.data_control_mgr.is_none() || self.data_control_dev.is_none() {
            return false;
        }
        self.clip_store.push_captured(clip);
        let Some(id) = self.clip_store.ui_entries().first().map(|e| e.index) else {
            return false;
        };
        self.activate_clipboard_item(id, qh);
        true
    }

    /// Invokes an app action once KWin hands out the token that lets the app come forward.
    fn invoke_with_token(&mut self, server_id: u32, key: String, qh: &QueueHandle<Self>) {
        self.finish_invoke(None);
        let (Some(activation), Some(serial), Some(seat)) = (
            &self.activation,
            self.click_serial,
            self.seat_state.seats().next(),
        ) else {
            self.notify.invoke(server_id, key, None);
            return;
        };
        activation.request_token(
            qh,
            RequestData {
                app_id: None,
                seat_and_serial: Some((seat, serial)),
                surface: Some(self.island.wl_surface().clone()),
            },
        );
        self.pending_invoke = Some(PendingInvoke {
            server_id,
            key,
            deadline: Instant::now() + ACTIVATION_WAIT,
        });
        let timer = Timer::from_duration(ACTIVATION_WAIT);
        let armed = self.loop_handle.insert_source(timer, |_, _, app| {
            // A later action has its own timer.
            if app
                .pending_invoke
                .as_ref()
                .is_some_and(|p| Instant::now() >= p.deadline)
            {
                app.finish_invoke(None);
            }
            TimeoutAction::Drop
        });
        if armed.is_err() {
            self.finish_invoke(None);
        }
    }

    fn finish_invoke(&mut self, token: Option<String>) {
        if let Some(p) = self.pending_invoke.take() {
            self.notify.invoke(p.server_id, p.key, token);
        }
    }

    /// Where a click on a notification without its own action leads: its window, else its
    /// app, else its full text.
    fn go_to_notification(&mut self, record: &NotificationRecord, qh: &QueueHandle<Self>) {
        if self.focus_notification_window(record) {
            return;
        }
        let entry = record
            .desktop_entry
            .as_deref()
            .and_then(crate::windows::valid_desktop_entry);
        let Some(entry) = entry.map(str::to_string) else {
            self.apply_command(IslandCommand::ShowNotification(record.id), qh);
            return;
        };
        let (sink, id) = (self.event_sink.clone(), record.id);
        std::thread::spawn(move || {
            let launched = app_command(&["gtk-launch", &entry])
                .status()
                .is_ok_and(|s| s.success());
            if !launched {
                sink(SystemEvent::LaunchFailed(id));
            }
        });
    }

    /// Looks for the window of the current call; once its service is known, it stays, as
    /// the title then changes with the tab.
    fn find_call(&mut self, qh: &QueueHandle<Self>) {
        let state = &self.state;
        if state
            .call
            .as_ref()
            .is_none_or(|c| c.place.service.is_some())
        {
            return;
        }
        let Some(app) = state.visible_mic_active().or(state.camera_app.as_deref()) else {
            return;
        };
        let found = self
            .tracked_windows
            .iter()
            .filter(|(_, (_, w))| crate::windows::same_app(&w.app_id, app))
            .map(|(key, (_, w))| (crate::windows::call_service(&w.title), w.last_active, *key))
            .max_by_key(|(call, active, key)| (call.is_some(), *active, *key));
        if let Some((call, _, key)) = found {
            let (service, title) = call.unzip();
            let place = isle_core::state::CallPlace {
                service: service.map(String::from),
                title: title.flatten(),
                window: Some(key),
            };
            self.apply_command(IslandCommand::SetCallPlace(place), qh);
        }
    }

    /// Raises (and unminimizes) the window that best matches a clicked notification.
    fn focus_notification_window(&mut self, record: &NotificationRecord) -> bool {
        let best = self
            .tracked_windows
            .iter()
            .map(|(key, (win, w))| {
                let score = crate::windows::match_score(
                    &w.app_id,
                    &w.title,
                    record.desktop_entry.as_deref(),
                    &record.app,
                );
                let rank = if record.sender_window == Some(*key) {
                    u8::MAX
                } else {
                    crate::windows::window_rank(w.pid, record.sender_pid, score)
                };
                (rank, w.last_active, *key, win)
            })
            .filter(|(rank, ..)| *rank > 0)
            .max_by_key(|(rank, active, key, _)| (*rank, *active, *key));
        match best {
            Some((.., win)) => {
                raise(win);
                true
            }
            None => {
                debug!(app = %record.app, "no window matches the clicked notification");
                false
            }
        }
    }

    /// The windows an agent may be in: the one you last wrote to it from, else those of the
    /// process it runs under. Empty when it cannot be told (tmux…).
    fn agent_windows(&self, session: &str, pids: &[u32]) -> Vec<u32> {
        if let Some(key) = self.session_windows.get(session)
            && self.tracked_windows.contains_key(key)
        {
            return vec![*key];
        }
        self.tracked_windows
            .iter()
            .filter(|(_, (_, w))| w.pid.is_some_and(|p| pids.contains(&p)))
            .map(|(key, _)| *key)
            .collect()
    }

    /// The one to go to: the last used of its windows, or of all terminals.
    fn agent_window(&self, session: &str, pids: &[u32]) -> Option<u32> {
        let own = self.agent_windows(session, pids);
        self.tracked_windows
            .iter()
            .filter(|(key, (_, w))| own.contains(key) || (own.is_empty() && is_terminal(&w.app_id)))
            .max_by_key(|(_, (_, w))| w.last_active)
            .map(|(key, _)| *key)
    }

    /// You are already looking at the agent: its window is active (or, if it cannot be
    /// told, any terminal is).
    fn agent_in_front(&self, session: &str, pids: &[u32]) -> bool {
        let own = self.agent_windows(session, pids);
        if own.is_empty() {
            return self.terminal_in_front();
        }
        own.iter().any(|key| self.tracked_windows[key].1.active)
    }

    /// You have just written to this session: remembers the active window as its own.
    fn remember_session(&mut self, session: String, pids: &[u32]) {
        let own = self.agent_windows("", pids);
        let active = self
            .tracked_windows
            .iter()
            .find(|(key, (_, w))| {
                w.active && (own.contains(key) || (own.is_empty() && is_terminal(&w.app_id)))
            })
            .map(|(key, _)| *key);
        if let Some(key) = active {
            let open = &self.tracked_windows;
            self.session_windows.retain(|_, k| open.contains_key(k));
            self.session_windows.insert(session, key);
        }
    }

    /// An alert or a permission from an agent's hook. Dropping `stream` is "no decision".
    fn on_agent(
        &mut self,
        req: crate::ipc::NotifyRequest,
        stream: std::os::unix::net::UnixStream,
        qh: &QueueHandle<Self>,
    ) {
        let Some(call) = req.agent else { return };
        let name = match req.app.as_deref() {
            Some("Claude Code") => Some("Claude Code"),
            Some("Codex") => Some("Codex"),
            Some("Antigravity") => Some("Antigravity"),
            _ => None,
        };
        if let Some(name) = name
            && !self.hooked_agents.contains(&name)
        {
            self.hooked_agents.push(name);
        }
        let reminder = !call.asking && req.body.contains("permiso");
        if !call.asking && !reminder {
            // The session moved on: what it asked was answered elsewhere, and Claude Code
            // leaves the hook of an answered question running.
            let answered: Vec<u64> = self
                .waiting_hooks
                .iter()
                .filter(|h| h.session == call.session)
                .map(|h| h.id)
                .collect();
            self.dismiss_permissions(&answered, qh);
        }
        if call.prompted {
            self.remember_session(call.session, &call.pids);
            return;
        }
        if self.agent_in_front(&call.session, &call.pids) {
            return;
        }
        let now = Instant::now();
        self.asked
            .retain(|_, at| now.duration_since(*at) < ASKED_MEMORY);
        if reminder && self.asked.contains_key(&call.session) {
            return;
        }
        let window = self.agent_window(&call.session, &call.pids);
        let icon = match window.map(|key| &self.tracked_windows[&key].1.app_id) {
            Some(app_id) if !app_id.is_empty() => isle_core::TrayIcon::Named {
                name: app_id.clone(),
                theme_path: String::new(),
            },
            _ => isle_core::TrayIcon::None,
        };
        let silenced = self.state.quiet()
            || (self.state.fullscreen_hidden && self.state.config.general.hide_on_fullscreen);
        if let Some(p) = call.permission {
            if silenced || !self.state.config.modules.notifications {
                return;
            }
            let id = self.next_permission_id;
            let Some(watch) = self.watch_hook(id, &stream, qh) else {
                return;
            };
            self.next_permission_id += 1;
            self.asked.insert(call.session.clone(), now);
            self.waiting_hooks.push(WaitingHook {
                id,
                session: call.session,
                stream,
                watch,
                pids: call.pids,
            });
            let ask = isle_core::PermissionAsk {
                id,
                title: req.title,
                verb: p.verb,
                detail: p.detail,
                complete: p.complete,
                icon,
            };
            self.apply_command(IslandCommand::AskPermission(ask), qh);
            return;
        }
        if call.asking && !silenced {
            self.asked.insert(call.session, now);
        }
        let draft = NotificationRecord {
            app: req.app.unwrap_or_default(),
            summary: req.title,
            body: req.body,
            sender_window: window,
            icon,
            ..Default::default()
        };
        self.push_record(draft, false, qh);
    }

    /// Withdraws permission `id` when its hook closes the connection.
    fn watch_hook(
        &self,
        id: u64,
        stream: &std::os::unix::net::UnixStream,
        qh: &QueueHandle<Self>,
    ) -> Option<RegistrationToken> {
        stream.set_nonblocking(true).ok()?;
        let source = Generic::new(stream.try_clone().ok()?, Interest::READ, Mode::Level);
        let qh = qh.clone();
        self.loop_handle
            .insert_source(source, move |_, _, app| {
                // The hook sends nothing more: readable means it is gone.
                app.waiting_hooks.retain(|h| h.id != id);
                app.apply_command(IslandCommand::WithdrawPermission(id), &qh);
                Ok(PostAction::Remove)
            })
            .ok()
    }

    fn answer_permission(&mut self, id: u64, answer: PermissionAnswer) {
        use std::io::Write;
        let Some(at) = self.waiting_hooks.iter().position(|h| h.id == id) else {
            return;
        };
        let mut hook = self.waiting_hooks.remove(at);
        self.loop_handle.remove(hook.watch);
        let word = match answer {
            PermissionAnswer::Allow => crate::ipc::ALLOW,
            PermissionAnswer::Deny => crate::ipc::DENY,
            PermissionAnswer::Terminal | PermissionAnswer::Dismiss => "",
        };
        if !word.is_empty()
            && let Err(err) = writeln!(hook.stream, "{word}")
        {
            warn!("the agent did not get the answer: {err}");
        }
        if answer == PermissionAnswer::Terminal {
            let target = NotificationRecord {
                sender_window: self.agent_window(&hook.session, &hook.pids),
                ..Default::default()
            };
            self.focus_notification_window(&target);
        }
    }

    /// Hands back to their terminals the permissions you are already looking at there, and
    /// all of them when a fullscreen window hides the island.
    fn release_permissions(&mut self, qh: &QueueHandle<Self>) {
        if self.waiting_hooks.is_empty() {
            return;
        }
        let hidden = self.state.fullscreen_hidden && self.state.config.general.hide_on_fullscreen;
        let seen: Vec<u64> = self
            .waiting_hooks
            .iter()
            .filter(|h| hidden || self.agent_in_front(&h.session, &h.pids))
            .map(|h| h.id)
            .collect();
        self.dismiss_permissions(&seen, qh);
    }

    fn dismiss_permissions(&mut self, ids: &[u64], qh: &QueueHandle<Self>) {
        for &id in ids {
            self.answer_permission(id, PermissionAnswer::Dismiss);
            self.apply_command(IslandCommand::WithdrawPermission(id), qh);
        }
    }

    /// A terminal's notification about an agent: noise while you look at that window, and
    /// when the agent's own hooks already tell the same. agy's prompts have no hook.
    fn repeats_agent_alert(&self, record: &NotificationRecord) -> bool {
        let sender = record.desktop_entry.as_deref().unwrap_or(&record.app);
        if !is_terminal(sender) {
            return false;
        }
        let text = format!("{} {}", record.summary, record.body);
        let Some(agent) = ["Claude Code", "Codex", "Antigravity"]
            .into_iter()
            .find(|a| text.contains(a))
        else {
            return false;
        };
        // With several windows in one process, which one it is cannot be told: show it.
        let windows = record
            .sender_pid
            .map(|pid| self.agent_windows("", &[pid]))
            .unwrap_or_default();
        let in_front = matches!(windows[..], [key] if self.tracked_windows[&key].1.active);
        in_front || (self.hooked_agents.contains(&agent) && !text.contains(AGY_ASKS))
    }

    /// A terminal (or an editor with one) is the active window: an agent's alert would tell
    /// you what you are already looking at.
    fn terminal_in_front(&self) -> bool {
        self.tracked_windows
            .values()
            .any(|(_, w)| w.active && is_terminal(&w.app_id))
    }

    /// A window started demanding attention: show it like a notification, unless the
    /// user excluded the app or the same app has just sent a real notification.
    /// Turning off on schedule: a warning one minute before, then the real thing.
    fn check_power_off(&mut self, qh: &QueueHandle<Self>) {
        let Some(at) = self.state.power_off_at else {
            return;
        };
        match (at - isle_core::clock::now()).num_seconds() {
            // It was asleep by then: not the moment any more.
            ..=-120 => self.state.power_off_at = None,
            -119..=0 => {
                self.state.power_off_at = None;
                self.run_control(ControlAction::Session(isle_core::SessionOp::PowerOff));
            }
            1..=60 => {
                let draft = NotificationRecord {
                    app: "Sistema".into(),
                    summary: "El equipo se apaga en un minuto".into(),
                    body: "Lo programaste desde la isla.".into(),
                    urgent: true,
                    offer: Some(isle_core::Offer::CancelPowerOff),
                    ..Default::default()
                };
                self.push_record(draft, false, qh);
            }
            _ => {}
        }
    }

    /// Looks for an app in the background using too much.
    fn check_load(&mut self, qh: &QueueHandle<Self>) {
        use isle_integrations::load::{Load, Windows};
        if !self.state.config.notifications.heavy_apps {
            return;
        }
        let tracked = || self.tracked_windows.values().map(|(_, w)| w);
        let windows = Windows {
            terminal: tracked()
                .filter_map(|w| Some((w.pid?, is_terminal(&w.app_id))))
                .collect(),
            active: tracked().find(|w| w.active).and_then(|w| w.pid),
        };
        for hog in self.load.check(&windows) {
            let mut open = self.tracked_windows.values().map(|(_, w)| w);
            let window = open.find(|w| w.pid == Some(hog.pid));
            let name = match window {
                Some(w) => crate::windows::pretty_app_name(&w.app_id, &w.title),
                None => hog.name.clone(),
            };
            let (summary, body) = match hog.load {
                Load::Cpu(cores) => (
                    format!("{name} usa mucha CPU"),
                    format!("{:.0} % desde hace 5 min", cores * 100.0),
                ),
                Load::Memory(bytes) => (
                    "Queda poca memoria".into(),
                    format!("{name} usa {:.1} GB", bytes as f64 / 1e9),
                ),
            };
            info!(pid = hog.pid, load = ?hog.load, "app using too much");
            let draft = NotificationRecord {
                app: "Sistema".into(),
                summary,
                body,
                desktop_entry: window.map(|w| w.app_id.clone()),
                // The computer is about to crawl.
                urgent: matches!(hog.load, Load::Memory(_)),
                offer: Some(isle_core::Offer::CloseApp(hog.pid, hog.start)),
                ..Default::default()
            };
            self.push_record(draft, false, qh);
        }
    }

    /// Closes its windows, so that it can ask about unsaved work; without any, `SIGTERM`.
    fn close_app(&self, pid: u32, start: u64) {
        if !isle_integrations::load::is_running(pid, start) {
            return;
        }
        let windows = self.tracked_windows.values();
        let mut closed = false;
        for (window, _) in windows.filter(|(_, w)| w.pid == Some(pid)) {
            window.close();
            closed = true;
        }
        if !closed {
            isle_integrations::load::terminate(pid, start);
        }
    }

    fn on_window_attention(&mut self, app_id: String, title: String, qh: &QueueHandle<Self>) {
        let cfg = &self.state.config.notifications;
        if !cfg.window_attention
            || (app_id.is_empty() && title.trim().is_empty())
            || cfg
                .attention_exclude
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&app_id))
        {
            return;
        }
        if let Some((at, app, entry)) = &self.last_notification
            && at.elapsed() < ATTENTION_AFTER_NOTIFICATION
            && crate::windows::match_score(&app_id, &title, entry.as_deref(), app) >= 2
        {
            return;
        }
        let app = crate::windows::pretty_app_name(&app_id, &title);
        let desktop_entry = (!app_id.is_empty()).then_some(app_id);
        self.push_notification(
            app,
            "Requiere tu atención".to_string(),
            title,
            desktop_entry,
            qh,
        );
    }

    fn ensure_data_control_device(&mut self, seat: &wl_seat::WlSeat, qh: &QueueHandle<Self>) {
        if self.data_control_dev.is_none()
            && let Some(mgr) = &self.data_control_mgr
        {
            let dev = mgr.get_data_device(seat, qh, ());
            self.data_control_dev = Some(dev);
            info!("attached ext_data_control_device_v1 to seat");
        }
    }

    fn activate_clipboard_item(&mut self, clip_id: i32, qh: &QueueHandle<Self>) {
        let Some(clip) = self.clip_store.get_by_id(clip_id).cloned() else {
            self.clipboard.select_item(clip_id);
            return;
        };

        if let Some(klipper_idx) = clip.klipper_fallback_idx {
            self.clipboard.select_item(klipper_idx);
            return;
        }

        if let (Some(mgr), Some(dev)) = (&self.data_control_mgr, &self.data_control_dev) {
            let source = mgr.create_data_source(qh, ());
            for (mime, _) in &clip.payloads {
                source.offer(mime.clone());
            }
            self.clip_store
                .active_sources
                .insert(source.id(), (clip.id, source.clone()));
            self.clip_store.mark_served(clip.id);
            dev.set_selection(Some(&source));
            debug!(
                id = clip.id,
                kind = ?clip.kind,
                mimes = clip.payloads.len(),
                "activated native Wayland clipboard selection"
            );
            let entries = self.clip_store.ui_entries();
            self.state.clipboard_items = entries;
        }
    }

    fn set_kbd_interactivity(&mut self, desired: KeyboardInteractivity) {
        self.island.set_kbd_interactivity(desired);
    }

    fn schedule_draw(&mut self, qh: &QueueHandle<Self>) {
        self.island.needs_redraw = true;
        if self.island.configured && !self.island.frame_pending {
            self.draw(qh);
        }
    }

    fn update_regions(&mut self, pill: PillRect) {
        // Clicks outside the pill pass through to KWin windows below.
        let autohide_strip = self.state.config.general.idle_mode == IdleMode::Autohide
            && !self.state.fullscreen_hidden;
        let input_rect = if self.state.island_flush() {
            // The line plus the strip above it, so hitting the screen edge reaches it.
            RectI32 {
                x: (pill.x - 12.0).floor() as i32,
                y: 0,
                width: (pill.width + 24.0).ceil() as i32,
                height: (pill.y + pill.height + 6.0).ceil() as i32,
            }
        } else {
            pill.input_rect(
                autohide_strip,
                self.state.config.position.anchor.is_bottom(),
            )
        };
        self.island
            .sync_input_region(&self.compositor_state, &[input_rect]);

        let want_blur = self.blur_capable && self.state.theme.blur_enabled && !pill.is_empty()
            // Melted into the panel: its blur is the panel's (twice would over-saturate).
            && !(self.state.panel_amount() > 0.5 && pill.height < 48.0);
        let animating = self.state.is_animating();
        self.island
            .sync_blur_region(&self.compositor_state, &[pill], want_blur, animating);
    }

    /// Windows not minimized, on the current desktop and activity.
    fn windows_in_view(&self) -> impl Iterator<Item = &(OrgKdePlasmaWindow, TrackedWindow)> {
        let desktop = self
            .desktops
            .iter()
            .find(|(_, d)| d.active)
            .map(|(_, d)| &d.id);
        let activity = &self.state.workspaces.current_activity;
        self.tracked_windows.values().filter(move |(_, w)| {
            !w.minimized
                && (w.on_all_desktops
                    || w.desktops.is_empty()
                    || desktop.is_none_or(|d| w.desktops.contains(d)))
                && (w.activities.is_empty()
                    || activity.is_empty()
                    || w.activities.contains(activity))
        })
    }

    /// Closing with the keyboard still here (Esc): KWin leaves it on the closed island, so
    /// the last window used on this desktop gets it back.
    fn return_focus(&self) {
        if !self.has_keyboard_focus && !self.status_has_focus {
            return;
        }
        let last = self
            .windows_in_view()
            .filter(|(_, w)| w.last_active.is_some())
            .max_by_key(|(_, w)| w.last_active);
        if let Some((win, _)) = last {
            win.set_state(PLASMA_STATE_ACTIVE, PLASMA_STATE_ACTIVE);
        }
    }

    fn recompute_fullscreen(&mut self, qh: &QueueHandle<Self>) {
        let any_active_fs = self
            .tracked_windows
            .values()
            .any(|(_, w)| w.active && w.fullscreen && !w.minimized);
        self.apply_command(IslandCommand::SetFullscreen(any_active_fs), qh);
    }

    /// Window dodging: which pills a visible window on this desktop and activity overlaps.
    /// For window moves and resizes: at most one coverage pass per `COVERAGE_EVERY`, the
    /// last change always applied (trailing pass from the maintenance timer).
    fn recompute_coverage_throttled(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        if self
            .coverage_at
            .is_some_and(|at| now.duration_since(at) < COVERAGE_EVERY)
        {
            self.coverage_pending = true;
            self.ensure_timer_within(now, qh);
            return;
        }
        self.recompute_coverage(qh);
    }

    fn recompute_coverage(&mut self, qh: &QueueHandle<Self>) {
        self.coverage_at = Some(Instant::now());
        self.coverage_pending = false;
        let Some(info) = self
            .island_output
            .as_ref()
            .and_then(|o| self.output_state.info(o))
        else {
            return;
        };
        let (ox, oy) = info.logical_position.unwrap_or((0, 0));
        let Some((ow, _)) = info.logical_size else {
            return;
        };
        let windows: Vec<RectI32> = self
            .windows_in_view()
            .filter_map(|(_, w)| w.geometry)
            .map(|(x, y, width, height)| RectI32 {
                x: x - ox,
                y: y - oy,
                width,
                height,
            })
            .collect();
        let overlaps = |r: Option<RectI32>| {
            r.is_some_and(|r| {
                windows.iter().any(|w| {
                    w.x < r.x + r.width
                        && r.x < w.x + w.width
                        && w.y < r.y + r.height
                        && r.y < w.y + w.height
                })
            })
        };
        // Panel mode: a window reaching the strip (maximized ones start right below it).
        let strip = self.state.config.general.panel_height + 2;
        let touch = windows
            .iter()
            .any(|w| w.y <= strip && w.y + w.height > 0 && w.x < ow && w.x + w.width > 0);

        let cfg = &self.state.config;
        let top = cfg.position.offset_y.max(0);
        // The island at rest: its idle size, plus a little room.
        let island = {
            let pill = PillRect::positioned(220.0, 40.0, 20.0, &cfg.position);
            let canvas_x = island_canvas_x(&cfg.position, ow);
            RectI32 {
                x: canvas_x + pill.x as i32,
                y: top,
                width: pill.width as i32,
                height: pill.height as i32,
            }
        };
        let to_screen = |p: PillRect, origin_x: i32| RectI32 {
            x: origin_x + p.x as i32,
            y: top,
            width: p.width as i32,
            height: p.height as i32,
        };
        let status = status_pill_rect(&self.state.status_view()).map(|p| {
            to_screen(
                p,
                ow - cfg.status_pill.offset_x - STATUS_CANVAS_WIDTH as i32,
            )
        });
        let workspace = workspace_pill_rect(&self.state.workspace_view())
            .map(|p| to_screen(p, cfg.workspace_pill.offset_x));

        let covered = (
            overlaps(Some(island)),
            overlaps(status),
            overlaps(workspace),
        );
        let before = (
            self.state.island_dodge.covered,
            self.state.status_dodge.covered,
            self.state.workspace_dodge.covered,
        );
        if covered != before || touch != self.state.panel_touch {
            self.state.island_dodge.covered = covered.0;
            self.state.status_dodge.covered = covered.1;
            self.state.workspace_dodge.covered = covered.2;
            self.state.panel_touch = touch;
            self.advance(qh);
        }
    }

    /// Exclusive zone for the pills: none of their own, and ignoring the panel's.
    fn island_zone(&self) -> i32 {
        if self.state.panel_mode() {
            -1
        } else {
            self.state.config.general.exclusive_zone
        }
    }

    fn output_width(&self) -> Option<i32> {
        self.island_output
            .as_ref()
            .and_then(|o| self.output_state.info(o))
            .and_then(|i| i.logical_size)
            .map(|(w, _)| w)
    }

    /// Creates, resizes or drops the panel strip to match the config and the output.
    fn sync_panel_surface(&mut self, qh: &QueueHandle<Self>) {
        let width = self.output_width();
        if !self.state.panel_mode() || width.is_none() {
            if self.panel.take().is_some() {
                info!("panel strip removed");
            }
            self.panel_drawn = None;
            return;
        }
        let width = width.unwrap_or(0).max(1) as u32;
        let height = self.state.config.general.panel_height.clamp(20, 64) as u32;
        if self.panel.is_none() {
            let globals = SurfaceGlobals {
                compositor: &self.compositor_state,
                layer_shell: &self.layer_shell,
                shm: &self.shm,
                viewporter: self.viewporter.as_ref(),
                fractional: self.fractional_mgr.as_ref(),
                bg_effect: self.bg_effect_manager.as_ref(),
                qh,
            };
            // Below the pills (Overlay), so the strip never covers them.
            match IslandSurface::create(
                &globals,
                SurfaceKind::Panel,
                Layer::Top,
                "isle-panel",
                width,
                height,
            ) {
                Ok(surface) => self.panel = Some(surface),
                Err(err) => {
                    warn!("panel strip unavailable: {err}");
                    return;
                }
            }
        }
        let Some(panel) = &mut self.panel else {
            return;
        };
        panel.resize(&self.shm, width, height);
        panel.layer.set_size(width, height);
        panel
            .layer
            .set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        panel.layer.set_exclusive_zone(height as i32);
        panel.layer.set_margin(0, 0, 0, 0);
        panel.sync_input_region(&self.compositor_state, &[]);
        panel.invalidate_regions();
        panel.layer.commit();
        self.panel_drawn = None;
    }

    /// The pills' rects in panel (screen) coordinates, left to right.
    fn panel_pills(&self) -> Vec<PillRect> {
        let Some(ow) = self.output_width() else {
            return Vec::new();
        };
        let cfg = &self.state.config;
        let mut pills = Vec::new();
        if let Some(p) = self.workspace_frame.pill {
            pills.push(PillRect {
                x: p.x + cfg.workspace_pill.offset_x as f32,
                ..p
            });
        }
        // The island as a resting pill, even while it is open over the panel.
        let island = if matches!(self.state.mode, IslandMode::Idle | IslandMode::Compact) {
            self.state.current_pill()
        } else {
            let mut p = PillRect::positioned(148.0, 28.0, 14.0, &cfg.position);
            p.y += self.state.island_lift();
            p
        };
        if !island.is_empty() {
            pills.push(PillRect {
                x: island.x + island_canvas_x(&cfg.position, ow) as f32,
                ..island
            });
        }
        if let Some(p) = self.status_frame.pill {
            let origin = ow - cfg.status_pill.offset_x - STATUS_CANVAS_WIDTH as i32;
            pills.push(PillRect {
                x: p.x + origin as f32,
                ..p
            });
        }
        pills
    }

    fn redraw_panel_if_changed(&mut self, qh: &QueueHandle<Self>) {
        let Some(panel) = &self.panel else {
            return;
        };
        let shapes = panel_shapes(
            &self.panel_pills(),
            panel.width() as f32,
            panel.height() as f32,
            self.state.panel_amount(),
        );
        if self.panel_drawn.as_ref() != Some(&shapes) {
            self.draw_panel(qh, shapes);
        }
    }

    fn draw_panel(&mut self, qh: &QueueHandle<Self>, shapes: Vec<PillRect>) {
        let Some(panel) = &mut self.panel else {
            return;
        };
        if !panel.configured {
            return;
        }
        if panel.frame_pending {
            panel.needs_redraw = true;
            return;
        }
        panel.needs_redraw = false;
        let scale = panel.scale();
        let (buf_w, buf_h) = panel.buffer_size();
        let Some((buffer, canvas)) = panel.create_buffer() else {
            return;
        };
        let damage =
            self.renderer
                .render_panel(&shapes, &self.state.theme, canvas, buf_w, buf_h, scale);
        let want_blur = self.blur_capable && self.state.theme.blur_enabled && !shapes.is_empty();
        panel.sync_blur_region(
            &self.compositor_state,
            &panel_blur_shapes(&shapes),
            want_blur,
            false,
        );
        panel.present(qh, buffer, damage, false);
        self.panel_drawn = Some(shapes);
    }

    /// Ticks the state outside the island's own frame loop (dodge timers and the side
    /// pills' springs) and redraws whatever changed.
    fn advance(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame_instant).as_secs_f32();
        self.last_frame_instant = now;
        if self.state.tick(dt, now) || self.state.island_flush() != self.island_flush {
            self.schedule_draw(qh);
        }
        self.redraw_status_if_changed(qh);
        self.redraw_workspace_if_changed(qh);
        self.redraw_panel_if_changed(qh);
        self.ensure_timer_within(now, qh);
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        if !self.island.configured {
            return;
        }
        if self.island.frame_pending {
            // The frame callback draws it.
            self.island.needs_redraw = true;
            return;
        }
        self.island.needs_redraw = false;

        let now = Instant::now();
        let dt = now.duration_since(self.last_frame_instant).as_secs_f32();
        self.last_frame_instant = now;
        let _ = self.state.tick(dt, now);

        let scale = self.island.scale();
        let (buf_w, buf_h) = self.island.buffer_size();
        let Some((buffer, canvas)) = self.island.create_buffer() else {
            return;
        };
        let (pill, damage) = self
            .renderer
            .render(&mut self.state, canvas, buf_w, buf_h, scale);
        let flush = self.state.island_flush();
        if flush != self.island_flush {
            // Applied with this frame's commit, so the line doesn't jump.
            self.island_flush = flush;
            apply_layer_position(
                &self.island.layer,
                &self.state.config.position,
                self.island_zone(),
                flush,
            );
        }
        self.update_regions(pill);

        // Request the next compositor frame callback ONLY while springs are actively moving.
        let animating = self.state.is_animating();
        self.island.present(qh, buffer, damage, animating);
        // Also right after an animation settles, so the side pills and the panel get its
        // final frame.
        self.redraw_status_if_changed(qh);
        self.redraw_workspace_if_changed(qh);
        self.redraw_panel_if_changed(qh);
    }
}

impl CompositorHandler for IsleApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(ws) = &mut self.workspace
            && ws.is(surface)
        {
            if !ws.has_viewport() {
                ws.scale_factor = new_factor.max(1) as f32;
                self.draw_workspace(qh);
            }
            return;
        }
        if let Some(status) = &mut self.status
            && status.is(surface)
        {
            if !status.has_viewport() {
                status.scale_factor = new_factor.max(1) as f32;
                self.draw_status(qh);
            }
            return;
        }
        if !self.island.has_viewport() {
            self.island.scale_factor = new_factor.max(1) as f32;
            self.schedule_draw(qh);
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        if let Some(status) = &mut self.status
            && status.is(surface)
        {
            status.frame_pending = false;
            if status.needs_redraw {
                self.draw_status(qh);
            } else if self.state.side_pills_animating() {
                self.advance(qh);
            }
            return;
        }
        if let Some(ws) = &mut self.workspace
            && ws.is(surface)
        {
            ws.frame_pending = false;
            if ws.needs_redraw {
                self.draw_workspace(qh);
            } else if self.state.side_pills_animating() {
                self.advance(qh);
            }
            return;
        }
        if let Some(panel) = &mut self.panel
            && panel.is(surface)
        {
            panel.frame_pending = false;
            if panel.needs_redraw || self.state.side_pills_animating() {
                self.advance(qh);
                if self.panel.as_ref().is_some_and(|p| p.needs_redraw) {
                    self.panel_drawn = None;
                    self.redraw_panel_if_changed(qh);
                }
            }
            return;
        }
        if !self.island.is(surface) {
            return;
        }
        self.island.frame_pending = false;
        if self.state.is_animating() || self.island.needs_redraw {
            self.draw(qh);
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if self.island.is(surface) {
            self.island_output = Some(output.clone());
            self.sync_panel_surface(qh);
            self.recompute_coverage(qh);
        }
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for IsleApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for IsleApp {
    fn closed(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, layer: &LayerSurface) {
        // KWin closes layer surfaces when their output goes away (suspend, TTY switch,
        // monitor changes). The pills are recreated on the next sync; losing the island
        // means starting over, so exit with an error and let systemd restart isle.
        if self.status.as_ref().is_some_and(|s| &s.layer == layer) {
            warn!("status pill closed by the compositor; recreating it");
            self.status = None;
            self.status_drawn = None;
            self.status_frame = StatusFrame::default();
            self.status_has_focus = false;
            self.status_release_pending = false;
            self.state.tray_menu = None;
            self.sync_status_surface(qh);
        } else if self.panel.as_ref().is_some_and(|p| &p.layer == layer) {
            self.panel = None;
            self.panel_drawn = None;
            self.sync_panel_surface(qh);
        } else if self.workspace.as_ref().is_some_and(|w| &w.layer == layer) {
            self.workspace = None;
            self.workspace_drawn = None;
            self.sync_workspace_surface(qh);
        } else {
            warn!("island closed by the compositor; exiting so systemd restarts isle");
            self.closed_by_compositor = true;
            self.exit = true;
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        debug!("layer surface configured: {:?}", configure.new_size);
        if let Some(panel) = &mut self.panel
            && &panel.layer == layer
        {
            panel.configured = true;
            self.panel_drawn = None;
            self.redraw_panel_if_changed(qh);
            return;
        }
        if let Some(ws) = &mut self.workspace
            && &ws.layer == layer
        {
            ws.configured = true;
            self.draw_workspace(qh);
            return;
        }
        if let Some(status) = &mut self.status
            && &status.layer == layer
        {
            if !status.configured {
                status.configured = true;
                status.set_kbd_interactivity(KeyboardInteractivity::OnDemand);
            }
            self.draw_status(qh);
            return;
        }
        self.island.configured = true;
        self.draw(qh);
    }
}

impl SeatHandler for IsleApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.ensure_data_control_device(&seat, qh);
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        self.ensure_data_control_device(&seat, qh);
        if let Some(dnd) = &mut self.dnd {
            dnd.attach(&seat, qh);
        }
        if capability == Capability::Pointer
            && self.pointer.is_none()
            && let Ok(pointer) = self.seat_state.get_pointer(qh, &seat)
        {
            self.pointer = Some(pointer);
        }
        if capability == Capability::Keyboard
            && self.keyboard.is_none()
            && let Ok(keyboard) = self.seat_state.get_keyboard(qh, &seat, None)
        {
            self.keyboard = Some(keyboard);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
        if capability == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for IsleApp {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if let Some(status) = &self.status
                && status.is(&event.surface)
            {
                self.status_pointer_event(event, qh);
                continue;
            }
            if let Some(ws) = &self.workspace
                && ws.is(&event.surface)
            {
                self.workspace_pointer_event(event, qh);
                continue;
            }
            if !self.island.is(&event.surface) {
                continue;
            }
            let (x, y) = (event.position.0 as f32, event.position.1 as f32);
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    self.apply_command(IslandCommand::PointerEnter(x, y), qh);
                }
                PointerEventKind::Leave { .. } => {
                    self.apply_command(IslandCommand::PointerLeave, qh);
                }
                PointerEventKind::Motion { .. } => {
                    self.apply_command(IslandCommand::PointerMove(x, y), qh);
                }
                PointerEventKind::Press { button, serial, .. } => {
                    self.click_serial = Some(serial);
                    if button == BTN_LEFT {
                        self.apply_command(IslandCommand::LeftClick(x, y), qh);
                    } else if button == BTN_RIGHT {
                        self.apply_command(IslandCommand::RightClick(x, y), qh);
                    }
                }
                PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                    self.apply_command(IslandCommand::LeftRelease, qh);
                }
                PointerEventKind::Axis { vertical, .. } => {
                    self.scroll_accum += vertical.absolute;
                    while self.scroll_accum.abs() >= 15.0 {
                        let step = self.scroll_accum.signum();
                        self.scroll_accum -= step * 15.0;
                        self.apply_command(IslandCommand::Scroll(step as f32), qh);
                    }
                }
                _ => {}
            }
        }
    }
}

impl IsleApp {
    fn status_pointer_event(&mut self, event: &PointerEvent, qh: &QueueHandle<Self>) {
        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
        let hit = self.status_frame.hit(x, y);
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                // Focus was handed back after the last click: accept it again only now that
                // the pointer is here (an OnDemand surface left idle gets focus back from KWin
                // on the next click anywhere else).
                if self.status_release_pending
                    && let Some(status) = &mut self.status
                {
                    self.status_release_pending = false;
                    status.set_kbd_interactivity(KeyboardInteractivity::OnDemand);
                    status.wl_surface().commit();
                }
                self.state.status_hovered = true;
                self.state.status_dodge.set_hovered(true, Instant::now());
                self.ensure_timer_within(Instant::now(), qh);
                if hit != self.status_hover {
                    self.status_hover = hit;
                    self.state.status_pointer = Some((x, y));
                }
            }
            PointerEventKind::Leave { .. } => {
                self.state.status_dodge.set_hovered(false, Instant::now());
                self.ensure_timer_within(Instant::now(), qh);
                self.state.status_hovered = false;
                self.state.status_pointer = None;
                self.status_hover = None;
            }
            PointerEventKind::Axis { vertical, .. } => {
                self.scroll_accum += vertical.absolute;
                while self.scroll_accum.abs() >= 15.0 {
                    let step = self.scroll_accum.signum();
                    self.scroll_accum -= step * 15.0;
                    match hit {
                        Some(StatusHitKind::Tray(i)) => {
                            if let Some(item) = self.state.status_view().tray.get(i) {
                                self.tray.send(TrayAction::Scroll {
                                    key: item.key.clone(),
                                    delta: if step > 0.0 { 120 } else { -120 },
                                });
                            }
                        }
                        Some(
                            StatusHitKind::Menu
                            | StatusHitKind::MenuRow(_)
                            | StatusHitKind::MenuBack,
                        ) => {
                            let visible = self.status_frame.menu_rows_visible;
                            if let Some(menu) = &mut self.state.tray_menu {
                                menu.scroll_by(step as i32, visible);
                            }
                        }
                        // Wheel over the rest of the pill: volume, like the Plasma tray.
                        _ => self.audio.adjust_volume(if step > 0.0 { -5 } else { 5 }),
                    }
                }
            }
            PointerEventKind::Press { button, .. } => self.status_click(hit, button, qh),
            _ => {}
        }
        self.redraw_status_if_changed(qh);
    }

    fn status_click(&mut self, hit: Option<StatusHitKind>, button: u32, qh: &QueueHandle<Self>) {
        let tray = self.state.status_view().tray;
        match hit {
            Some(StatusHitKind::Tray(i)) => {
                let Some(item) = tray.get(i) else { return };
                let key = item.key.clone();
                let menu_open = self.state.tray_menu.as_ref().is_some_and(|m| m.key == key);
                if menu_open {
                    self.close_tray_menu();
                } else if button == BTN_RIGHT || (button == BTN_LEFT && item.item_is_menu) {
                    self.close_tray_menu();
                    self.tray.send(TrayAction::OpenMenu { key, x: 0, y: 0 });
                    // Keep keyboard focus: clicking elsewhere closes the menu.
                    return;
                } else if button == BTN_LEFT {
                    self.close_tray_menu();
                    self.tray.send(TrayAction::Activate { key, x: 0, y: 0 });
                } else if button == BTN_MIDDLE {
                    self.tray
                        .send(TrayAction::SecondaryActivate { key, x: 0, y: 0 });
                }
            }
            Some(StatusHitKind::Layout) if button == BTN_LEFT => {
                let n = self.state.keyboard_layouts.len();
                if n > 1 {
                    let next = (self.state.keyboard_layout + 1) % n;
                    self.control
                        .send(ControlAction::SetKeyboardLayout(next as u32));
                }
            }
            Some(StatusHitKind::Usb) => {
                if self
                    .state
                    .tray_menu
                    .as_ref()
                    .is_some_and(|m| m.key == USB_MENU_KEY)
                {
                    self.state.tray_menu = None;
                } else {
                    self.close_tray_menu();
                    self.state.tray_menu = usb_menu(&self.state.usb_drives);
                    return;
                }
            }
            Some(StatusHitKind::MenuRow(id))
                if button == BTN_LEFT
                    && self
                        .state
                        .tray_menu
                        .as_ref()
                        .is_some_and(|m| m.key == USB_MENU_KEY) =>
            {
                // Odd ids open drive (id - 1) / 2, even ids eject it.
                let index = ((id - 1) / 2) as usize;
                if let Some(drive) = self.state.usb_drives.get(index) {
                    let key = drive.key.clone();
                    self.control.send(if id % 2 == 1 {
                        ControlAction::OpenUsb(key)
                    } else {
                        ControlAction::EjectUsb(key)
                    });
                }
                self.state.tray_menu = None;
            }
            Some(StatusHitKind::MenuRow(id)) if button == BTN_LEFT => {
                let Some(menu) = &mut self.state.tray_menu else {
                    return;
                };
                let key = menu.key.clone();
                if menu.enter(id) {
                    self.tray.send(TrayAction::MenuAboutToShow { key, id });
                    return;
                }
                self.tray.send(TrayAction::MenuClicked { key, id });
                self.state.tray_menu = None;
            }
            Some(StatusHitKind::MenuBack) if button == BTN_LEFT => {
                if let Some(menu) = &mut self.state.tray_menu {
                    menu.back();
                }
                return;
            }
            Some(StatusHitKind::Menu | StatusHitKind::MenuRow(_) | StatusHitKind::MenuBack) => {
                return;
            }
            Some(StatusHitKind::Network) if button == BTN_LEFT => {
                self.close_tray_menu();
                self.opening_from_status = true;
                self.apply_command(IslandCommand::OpenNetworks, qh);
                self.opening_from_status = false;
                if self.state.mode == IslandMode::Expanded {
                    return;
                }
            }
            Some(StatusHitKind::Network) if button == BTN_RIGHT => {
                self.close_tray_menu();
                self.run_control(ControlAction::OpenSettings("kcm_networkmanagement"));
            }
            Some(StatusHitKind::Pill) if button == BTN_LEFT => {
                self.close_tray_menu();
                self.opening_from_status = true;
                self.apply_command(IslandCommand::OpenTab(ExpandedTab::Control), qh);
                self.opening_from_status = false;
                // Keep keyboard focus on the pill while the island is open: a click anywhere
                // else (but the island) then closes it, and Esc works.
                if self.state.mode == IslandMode::Expanded {
                    return;
                }
            }
            _ => {}
        }
        self.release_status_focus();
    }

    fn close_tray_menu(&mut self) {
        if let Some(menu) = self.state.tray_menu.take()
            && menu.key != USB_MENU_KEY
        {
            self.tray.send(TrayAction::MenuClosed);
        }
    }

    /// Hands keyboard focus back to the previous window after a status pill click.
    fn release_status_focus(&mut self) {
        if let Some(status) = &mut self.status
            && self.status_has_focus
        {
            status.set_kbd_interactivity(KeyboardInteractivity::None);
            status.wl_surface().commit();
            self.status_release_pending = true;
        }
    }
}

impl KeyboardHandler for IsleApp {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        if self.island.is(surface) {
            self.has_keyboard_focus = true;
            debug!("keyboard focus entered isle");
            self.collapse_check_at = None;
            if self.island_grab_pending {
                // Focus taken: go back to OnDemand so a click elsewhere collapses it.
                self.island_grab_pending = false;
                self.set_kbd_interactivity(KeyboardInteractivity::OnDemand);
                self.island.wl_surface().commit();
            }
        } else if self.status.as_ref().is_some_and(|s| s.is(surface)) {
            debug!("keyboard focus entered status pill");
            self.status_has_focus = true;
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self.island.is(surface) {
            self.has_keyboard_focus = false;
            self.state.task_input_focused = false;
            debug!("keyboard focus left isle (click outside)");
            if self.state.mode == IslandMode::Expanded || self.state.reply.is_some() {
                self.apply_command(IslandCommand::Collapse, qh);
            }
        } else if let Some(status) = &mut self.status
            && status.is(surface)
        {
            debug!("keyboard focus left status pill");
            self.status_has_focus = false;
            // Clicked somewhere else: close the tray menu, and the island if the click did
            // not go into it (its keyboard enter follows right after this leave).
            self.close_tray_menu();
            if self.state.mode == IslandMode::Expanded && !self.has_keyboard_focus {
                self.collapse_check_at = Some(Instant::now() + Duration::from_millis(150));
                self.ensure_timer_within(Instant::now(), qh);
            }
            self.redraw_status_if_changed(qh);
        }
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        match event.keysym {
            Keysym::Escape if self.status_has_focus => {
                if self.state.tray_menu.is_none() && self.state.mode == IslandMode::Expanded {
                    self.apply_command(IslandCommand::Escape, qh);
                }
                self.close_tray_menu();
                if self.state.mode != IslandMode::Expanded {
                    self.release_status_focus();
                }
                self.redraw_status_if_changed(qh);
            }
            Keysym::Escape => {
                self.apply_command(IslandCommand::Escape, qh);
            }
            Keysym::BackSpace => {
                self.apply_command(IslandCommand::Backspace, qh);
            }
            Keysym::Left => self.apply_command(IslandCommand::Arrow(-1, 0), qh),
            Keysym::Right => self.apply_command(IslandCommand::Arrow(1, 0), qh),
            Keysym::Up => self.apply_command(IslandCommand::Arrow(0, -1), qh),
            Keysym::Down => self.apply_command(IslandCommand::Arrow(0, 1), qh),
            Keysym::Tab => self.apply_command(IslandCommand::StepTab(1), qh),
            Keysym::ISO_Left_Tab => self.apply_command(IslandCommand::StepTab(-1), qh),
            Keysym::Delete => self.apply_command(IslandCommand::DeleteFocused, qh),
            Keysym::_1
            | Keysym::_2
            | Keysym::_3
            | Keysym::_4
            | Keysym::_5
            | Keysym::_6
            | Keysym::_7
                if self.modifiers.ctrl =>
            {
                let tab = ExpandedTab::ALL[(event.keysym.raw() - Keysym::_1.raw()) as usize];
                if self.state.mode == IslandMode::Expanded {
                    self.apply_command(IslandCommand::SelectTab(tab), qh);
                }
            }
            Keysym::v | Keysym::V
                if self.modifiers.ctrl
                    && self.state.mode == IslandMode::Expanded
                    && self.state.network_password.is_some() =>
            {
                if let Some(text) = self
                    .clip_store
                    .ui_entries()
                    .first()
                    .and_then(|e| self.clip_store.get_by_id(e.index))
                    .and_then(|c| c.text())
                {
                    let clean = text.trim_end_matches(['\r', '\n']).to_string();
                    if !clean.is_empty() {
                        self.apply_command(IslandCommand::TextInput(clean), qh);
                    }
                }
            }
            Keysym::Return | Keysym::KP_Enter => {
                self.apply_command(IslandCommand::SubmitInput, qh);
            }
            _ => {
                if !self.modifiers.ctrl
                    && !self.modifiers.alt
                    && let Some(text) = event.utf8
                {
                    self.apply_command(IslandCommand::TextInput(text), qh);
                }
            }
        }
    }

    fn release_key(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        // Enter on a button works like the mouse: some act on release, or need holding.
        if matches!(event.keysym, Keysym::Return | Keysym::KP_Enter) {
            self.apply_command(IslandCommand::LeftRelease, qh);
        }
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl ActivationHandler for IsleApp {
    type RequestData = RequestData;

    fn new_token(&mut self, token: String, _: &RequestData) {
        self.finish_invoke(Some(token));
    }
}

impl ShmHandler for IsleApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for IsleApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

// Protocol Dispatch impls for KWin ext_background_effect_v1, wp_fractional_scale_v1,
// wp_viewporter & org_kde_plasma_window_management.

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for IsleApp {
    fn event(
        state: &mut Self,
        _proxy: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            let capable = match flags {
                WEnum::Value(cap) => {
                    cap.contains(ext_background_effect_manager_v1::Capability::Blur)
                }
                WEnum::Unknown(raw) => (raw & 1) != 0,
            };
            debug!("ext_background_effect_manager_v1 blur capability = {capable}");
            if state.blur_capable != capable {
                state.blur_capable = capable;
                state.island.invalidate_regions();
                state.schedule_draw(qh);
            }
        }
    }
}

impl Dispatch<ExtBackgroundEffectSurfaceV1, ()> for IsleApp {
    fn event(
        _state: &mut Self,
        _proxy: &ExtBackgroundEffectSurfaceV1,
        _event: ext_background_effect_surface_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpFractionalScaleManagerV1, ()> for IsleApp {
    fn event(
        _state: &mut Self,
        _proxy: &WpFractionalScaleManagerV1,
        _event: wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpFractionalScaleV1, SurfaceKind> for IsleApp {
    fn event(
        state: &mut Self,
        _proxy: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        kind: &SurfaceKind,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let next = (scale as f32 / 120.0).clamp(1.0, 4.0);
            match kind {
                SurfaceKind::Island => {
                    if (state.island.scale_factor - next).abs() > 0.001 {
                        debug!("fractional scale changed to {next:.3}");
                        state.island.scale_factor = next;
                        state.schedule_draw(qh);
                    }
                }
                SurfaceKind::Workspace => {
                    if let Some(ws) = &mut state.workspace
                        && (ws.scale_factor - next).abs() > 0.001
                    {
                        ws.scale_factor = next;
                        state.draw_workspace(qh);
                    }
                }
                SurfaceKind::Panel => {
                    if let Some(panel) = &mut state.panel
                        && (panel.scale_factor - next).abs() > 0.001
                    {
                        panel.scale_factor = next;
                        state.panel_drawn = None;
                        state.redraw_panel_if_changed(qh);
                    }
                }
                SurfaceKind::Status => {
                    if let Some(status) = &mut state.status
                        && (status.scale_factor - next).abs() > 0.001
                    {
                        status.scale_factor = next;
                        state.draw_status(qh);
                    }
                }
            }
        }
    }
}

impl Dispatch<WpViewporter, ()> for IsleApp {
    fn event(
        _state: &mut Self,
        _proxy: &WpViewporter,
        _event: wayland_protocols::wp::viewporter::client::wp_viewporter::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpViewport, ()> for IsleApp {
    fn event(
        _state: &mut Self,
        _proxy: &WpViewport,
        _event: wayland_protocols::wp::viewporter::client::wp_viewport::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgKdePlasmaVirtualDesktopManagement, ()> for IsleApp {
    fn event(
        state: &mut Self,
        proxy: &OrgKdePlasmaVirtualDesktopManagement,
        event: org_kde_plasma_virtual_desktop_management::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            org_kde_plasma_virtual_desktop_management::Event::DesktopCreated {
                desktop_id,
                position,
            } => {
                let desktop = proxy.get_virtual_desktop(desktop_id.clone(), qh, desktop_id.clone());
                let at = (position as usize).min(state.desktops.len());
                state.desktops.insert(
                    at,
                    (
                        desktop,
                        Desktop {
                            id: desktop_id.clone(),
                            name: desktop_id,
                            active: false,
                        },
                    ),
                );
            }
            org_kde_plasma_virtual_desktop_management::Event::DesktopRemoved { desktop_id } => {
                state.desktops.retain(|(_, d)| d.id != desktop_id);
                state.sync_desktops(qh);
            }
            org_kde_plasma_virtual_desktop_management::Event::Done => state.sync_desktops(qh),
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaVirtualDesktop, String> for IsleApp {
    fn event(
        state: &mut Self,
        _proxy: &OrgKdePlasmaVirtualDesktop,
        event: org_kde_plasma_virtual_desktop::Event,
        id: &String,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some((_, desktop)) = state.desktops.iter_mut().find(|(_, d)| &d.id == id) else {
            return;
        };
        match event {
            org_kde_plasma_virtual_desktop::Event::Name { name } => desktop.name = name,
            org_kde_plasma_virtual_desktop::Event::Activated => desktop.active = true,
            org_kde_plasma_virtual_desktop::Event::Deactivated => desktop.active = false,
            org_kde_plasma_virtual_desktop::Event::Done => state.sync_desktops(qh),
            org_kde_plasma_virtual_desktop::Event::Removed => {
                state.desktops.retain(|(_, d)| &d.id != id);
                state.sync_desktops(qh);
            }
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaWindowManagement, ()> for IsleApp {
    fn event(
        state: &mut Self,
        proxy: &OrgKdePlasmaWindowManagement,
        event: org_kde_plasma_window_management::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            org_kde_plasma_window_management::Event::WindowWithUuid { uuid, .. } => {
                let key = state.next_window_key;
                state.next_window_key = state.next_window_key.wrapping_add(1);
                let win = proxy.get_window_by_uuid(uuid, qh, key);
                state
                    .tracked_windows
                    .insert(key, (win, TrackedWindow::default()));
            }
            org_kde_plasma_window_management::Event::Window { id } => {
                let key = state.next_window_key;
                state.next_window_key = state.next_window_key.wrapping_add(1);
                let win = proxy.get_window(id, qh, key);
                state
                    .tracked_windows
                    .insert(key, (win, TrackedWindow::default()));
            }
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaWindow, u32> for IsleApp {
    fn event(
        state: &mut Self,
        _proxy: &OrgKdePlasmaWindow,
        event: org_kde_plasma_window::Event,
        window_key: &u32,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            org_kde_plasma_window::Event::StateChanged { flags } => {
                let mut attention = None;
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.active = (flags & PLASMA_STATE_ACTIVE) != 0;
                    if tracked.active {
                        tracked.last_active = Some(Instant::now());
                    }
                    tracked.minimized = (flags & PLASMA_STATE_MINIMIZED) != 0;
                    tracked.fullscreen = (flags & PLASMA_STATE_FULLSCREEN) != 0;
                    tracked.on_all_desktops = (flags & PLASMA_STATE_ON_ALL_DESKTOPS) != 0;
                    let demands = (flags & PLASMA_STATE_DEMANDS_ATTENTION) != 0;
                    let now = Instant::now();
                    if demands
                        && !tracked.demands_attention
                        && !tracked.active
                        && tracked
                            .last_attention_at
                            .is_none_or(|at| now.duration_since(at) >= ATTENTION_DEBOUNCE)
                    {
                        tracked.last_attention_at = Some(now);
                        attention = Some((tracked.app_id.clone(), tracked.title.clone()));
                    }
                    tracked.demands_attention = demands;
                }
                state.recompute_fullscreen(qh);
                state.recompute_coverage(qh);
                state.release_permissions(qh);
                if let Some((app_id, title)) = attention {
                    state.on_window_attention(app_id, title, qh);
                }
            }
            org_kde_plasma_window::Event::AppIdChanged { app_id } => {
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.app_id = app_id;
                }
            }
            org_kde_plasma_window::Event::PidChanged { pid } => {
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.pid = (pid != 0).then_some(pid);
                }
            }
            org_kde_plasma_window::Event::TitleChanged { title } => {
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.title = title;
                }
                state.find_call(qh);
            }
            org_kde_plasma_window::Event::Unmapped => {
                if let Some((win, _)) = state.tracked_windows.remove(window_key) {
                    win.destroy();
                }
                state.recompute_fullscreen(qh);
                state.recompute_coverage(qh);
            }
            org_kde_plasma_window::Event::Geometry {
                x,
                y,
                width,
                height,
            } => {
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.geometry = Some((x, y, width as i32, height as i32));
                }
                state.recompute_coverage_throttled(qh);
            }
            org_kde_plasma_window::Event::VirtualDesktopEntered { id } => {
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.desktops.push(id);
                }
                state.recompute_coverage(qh);
            }
            org_kde_plasma_window::Event::VirtualDesktopLeft { is: id } => {
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.desktops.retain(|d| *d != id);
                }
                state.recompute_coverage(qh);
            }
            org_kde_plasma_window::Event::ActivityEntered { id } => {
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.activities.push(id);
                }
                state.recompute_coverage(qh);
            }
            org_kde_plasma_window::Event::ActivityLeft { id } => {
                if let Some((_, tracked)) = state.tracked_windows.get_mut(window_key) {
                    tracked.activities.retain(|a| *a != id);
                }
                state.recompute_coverage(qh);
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for IsleApp {
    fn event(
        _state: &mut Self,
        _proxy: &ExtDataControlManagerV1,
        _event: ext_data_control_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for IsleApp {
    fn event(
        state: &mut Self,
        _proxy: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _data: &(),
        conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::DataOffer { id } => {
                state.clip_store.register_offer(&id);
            }
            ext_data_control_device_v1::Event::Selection { id: Some(offer) } => {
                let tx = state.clip_tx.clone();
                state
                    .clip_store
                    .begin_capture(offer, &state.pipe_io, move |clip| {
                        let _ = tx.send(clip);
                    });
                // Flush receive() request immediately so the source app starts writing to our pipe.
                let _ = conn.flush();
            }
            // The app it was copied from closed: keep it available, as Klipper did.
            ext_data_control_device_v1::Event::Selection { id: None } => {
                if let Some(id) = state.clip_store.orphaned() {
                    state.activate_clipboard_item(id, qh);
                }
            }
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                let _ = state.clip_store.take_offer_mimes(&offer);
                offer.destroy();
            }
            ext_data_control_device_v1::Event::Finished => {
                state.data_control_dev = None;
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(IsleApp, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for IsleApp {
    fn event(
        state: &mut Self,
        proxy: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            state.clip_store.add_offer_mime(proxy, mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for IsleApp {
    fn event(
        state: &mut Self,
        proxy: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                state
                    .clip_store
                    .handle_send(&proxy.id(), &mime_type, fd, &state.pipe_io);
            }
            ext_data_control_source_v1::Event::Cancelled => {
                state.clip_store.handle_cancelled(&proxy.id());
            }
            _ => {}
        }
    }
}

delegate_compositor!(IsleApp);
delegate_output!(IsleApp);
delegate_activation!(IsleApp);
delegate_shm!(IsleApp);
delegate_seat!(IsleApp);
delegate_keyboard!(IsleApp);
delegate_pointer!(IsleApp);
delegate_layer!(IsleApp);
delegate_registry!(IsleApp);

/// Key of the drives menu, which isle handles itself instead of sending to an app.
const USB_MENU_KEY: &str = "isle:usb";

/// "Abrir/Expulsar" rows per drive (ids 2i+1 and 2i+2), or `None` with no drives.
fn usb_menu(drives: &[isle_core::UsbDrive]) -> Option<TrayMenu> {
    use isle_core::{MenuNode, MenuToggle};
    if drives.is_empty() {
        return None;
    }
    let row = |id: i32, label: String, separator: bool| MenuNode {
        id,
        label,
        enabled: true,
        visible: true,
        separator,
        toggle: MenuToggle::None,
        children: Vec::new(),
    };
    let mut children = Vec::new();
    for (i, drive) in drives.iter().enumerate() {
        let i = i as i32;
        if i > 0 {
            children.push(row(1000 + i, String::new(), true));
        }
        children.push(row(2 * i + 1, format!("Abrir «{}»", drive.label), false));
        children.push(row(2 * i + 2, format!("Expulsar «{}»", drive.label), false));
    }
    let mut root = row(0, String::new(), false);
    root.children = children;
    Some(TrayMenu::new(
        USB_MENU_KEY.to_string(),
        "Unidades USB".to_string(),
        root,
    ))
}

/// Input region for a side pill: while a window covers it (surface flush with the edge),
/// the pill plus the strip above it, so the pointer reaches it by hitting the screen edge.
fn dodge_input_rect(p: &PillRect, flush: bool) -> RectI32 {
    if flush {
        RectI32 {
            x: (p.x - 8.0).floor() as i32,
            y: 0,
            width: (p.width + 16.0).ceil() as i32,
            height: (p.y + p.height + 6.0).ceil() as i32,
        }
    } else {
        RectI32 {
            x: p.x.floor() as i32,
            y: p.y.floor() as i32,
            width: p.width.ceil() as i32,
            height: p.height.ceil() as i32,
        }
    }
}

/// X of the island's canvas on the output, from its anchor.
fn island_canvas_x(pos: &PositionConfig, output_w: i32) -> i32 {
    match pos.anchor {
        PositionAnchor::TopLeft | PositionAnchor::BottomLeft => pos.offset_x,
        PositionAnchor::TopRight | PositionAnchor::BottomRight => {
            output_w - CANVAS_WIDTH as i32 + pos.offset_x
        }
        _ => (output_w - CANVAS_WIDTH as i32) / 2,
    }
}

/// Terminals, and editors that have one.
fn is_terminal(app_id: &str) -> bool {
    const TERMINALS: [&str; 12] = [
        "kitty",
        "konsole",
        "alacritty",
        "foot",
        "wezterm",
        "ghostty",
        "yakuake",
        "terminator",
        "tilix",
        "xterm",
        "code",
        "cursor",
    ];
    let id = app_id.to_ascii_lowercase();
    let tail = id.rsplit('.').next().unwrap_or(&id);
    TERMINALS
        .iter()
        .any(|t| tail == *t || tail.starts_with(&format!("{t}-")))
}

/// A command in its own systemd scope: an app opened from the island must not live in
/// isle's service, or restarting isle would close it.
fn app_command(args: &[&str]) -> std::process::Command {
    let mut cmd = std::process::Command::new("systemd-run");
    cmd.args(["--user", "--scope", "--quiet", "--collect", "--"])
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd
}

/// Opens something outside isle, off the UI thread.
fn spawn_detached(args: &[&str]) {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    std::thread::spawn(move || {
        // `setsid -f`: do not wait for a browser that stays in the foreground.
        let args: Vec<&str> = ["setsid", "-f"]
            .into_iter()
            .chain(args.iter().map(String::as_str))
            .collect();
        match app_command(&args).status() {
            Ok(status) if status.success() => {}
            other => warn!("cannot run {args:?}: {other:?}"),
        }
    });
}

/// Shows a file in the file manager, selected.
fn show_in_folder(url: String) {
    let Some(path) = isle_core::file_url_path(&url) else {
        return;
    };
    let parent = std::path::Path::new(&path)
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "/".to_string());
    // Off the UI thread: activating the file manager can take seconds.
    std::thread::spawn(move || {
        let shown = std::process::Command::new("dbus-send")
            .args([
                "--session",
                "--print-reply",
                "--reply-timeout=5000",
                "--dest=org.freedesktop.FileManager1",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1.ShowItems",
                &format!("array:string:{url}"),
                "string:",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !shown {
            spawn_detached(&["xdg-open", &parent]);
        }
    });
}
