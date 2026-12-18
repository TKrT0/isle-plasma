use crate::TrayIcon;
use crate::clip::{Flavor, QrCode, fold};
use crate::config::{Config, IdleMode, WindowMode};
use crate::control::{
    AudioOutput, BluetoothDeviceState, BluetoothList, BluetoothStatus, ControlAction, ControlTile,
    Gadget, Job, JobOp, NetworkList, NightLightStatus, PhoneOp, PhoneStatus, PowerProfileStatus,
    SessionOp, Slider, UsbDrive, WifiPasswordPrompt, WifiSecurity, WifiState, next_audio_output,
    slider_percent,
};
use crate::dodge::Dodge;
use crate::geometry::PillRect;
use crate::motion::Spring1D;
use crate::storage::TaskItem;
use crate::theme::ResolvedTheme;
use crate::tray::{TrayItem, TrayMenu, TrayStatus};
use crate::when::{Reminder, when_label};
use crate::workspace::WorkspaceView;
use chrono::{Datelike, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// How long the charging / live-mic orb breathes after its cause appears before it
/// settles into a still glow (recording and pointer hover keep it breathing).
const PULSE_SETTLE: Duration = Duration::from_secs(8);
/// Seconds the breathing amplitude takes to ease in or out.
const PULSE_FADE_SECS: f32 = 1.2;
/// Notifications kept in memory and in the SQLite history.
/// How long the expanded content takes to fade out before the island shrinks.
pub const CLOSE_FADE: Duration = Duration::from_millis(110);
pub const NOTIFICATION_HISTORY: usize = 50;
/// Notification cards visible at once on the Notifications page (the rest scroll).
pub const NOTIFICATION_PAGE_ROWS: usize = 2;
/// Network rows visible at once in the Control → Networks subview.
pub const NETWORK_ROWS: usize = 4;
/// Bluetooth device rows visible at once in the Control → Bluetooth subview.
pub const BLUETOOTH_ROWS: usize = 4;
/// Maximum characters accepted in the inline Wi-Fi password field (WPA-PSK hex max is 64).
const MAX_WIFI_PASS_CHARS: usize = 64;
/// Notifications arriving closer than this are folded into one "N nuevas" alert.
const NOTIFICATION_BURST_WINDOW: Duration = Duration::from_millis(2500);
const NOTIFICATION_PEEK: Duration = Duration::from_millis(4500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandMode {
    Idle,
    Compact,
    Transient,
    Expanded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandedTab {
    Control,
    Notifications,
    Overview,
    Tasks,
    Clipboard,
    Calendar,
    Usage,
    /// Only during a call, before the others (see `IslandState::tabs`).
    Call,
}

impl ExpandedTab {
    pub const ALL: [Self; 7] = [
        Self::Control,
        Self::Notifications,
        Self::Overview,
        Self::Tasks,
        Self::Clipboard,
        Self::Calendar,
        Self::Usage,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Control => "Control",
            Self::Notifications => "Notificaciones",
            Self::Overview => "Temporizador",
            Self::Tasks => "Recordatorios",
            Self::Clipboard => "Portapapeles",
            Self::Calendar => "Calendario",
            Self::Usage => "Uso IA",
            Self::Call => "Llamada",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardFilter {
    All,
    Pinned,
    /// Files: the tray and the latest downloads and captures.
    Shelf,
    Text,
    Image,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryChargeState {
    Charging,
    Discharging,
    Full,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatteryStatus {
    pub percent: u8,
    pub state: BatteryChargeState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkKind {
    Disconnected,
    Wifi,
    Wired,
    /// VPN, mobile broadband, bridges…
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkStatus {
    pub kind: NetworkKind,
    /// Wi-Fi signal, 1-4 bars (0 when not on Wi-Fi).
    pub bars: u8,
    /// SSID or connection name.
    pub name: String,
    pub wifi_enabled: bool,
}

/// Everything the status pill shows; it redraws only when this changes.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusView {
    /// Tray icons to show (passive and hidden ones filtered out).
    pub tray: Vec<TrayItem>,
    pub tray_menu: Option<TrayMenu>,
    /// Short name of the keyboard layout, only with more than one.
    pub layout: Option<String>,
    /// Some app has the camera open.
    pub camera: bool,
    /// Removable drives plugged in.
    pub usb: usize,
    /// Pointer over the status surface, for hover feedback.
    pub pointer: Option<(f32, f32)>,
    pub network: Option<NetworkStatus>,
    pub volume: Option<(u8, bool)>,
    pub battery: Option<BatteryStatus>,
    pub dnd: bool,
    pub keep_awake: bool,
    pub hovered: bool,
    pub hidden: bool,
    /// Window dodging: tuck progress in ‰ (0 shown, 1000 a line) and how far down the
    /// line sits while the surface is flush with the screen edge.
    pub tuck: i32,
    pub lift: i32,
    /// Tray menu entrance progress in ‰.
    pub menu_in: i32,
    /// Surface flush with the screen edge (window dodging or panel mode).
    pub flush: bool,
    /// Panel mode: melted into the panel, in ‰ (the capsule fades as it rises).
    pub merge: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardKind {
    Text,
    Image,
    Files,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardEntry {
    pub index: i32,
    pub kind: ClipboardKind,
    pub preview: String,
    /// Folded text a search looks in.
    pub search: std::sync::Arc<str>,
    pub flavor: Flavor,
    pub pinned: bool,
    /// isle holds its content, not just a preview (Klipper's older items).
    pub full: bool,
}

/// A file in the files view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCard {
    pub url: String,
    pub name: String,
    pub detail: String,
    /// Left in the tray by the user, to be taken somewhere else later.
    pub tray: bool,
    pub image: TrayIcon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileCardOp {
    Open,
    Copy,
    Folder,
    /// Into the tray.
    Keep,
    /// Out of the tray; the file itself is untouched.
    Release,
    /// Send it to the phone.
    Phone,
}

/// What can be done with a clipboard item besides copying it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipOp {
    Pin,
    Delete,
    /// Open the link, or show the files in their folder.
    Open,
    /// Show it as a QR code.
    Qr,
    /// Copy the text in the picture.
    Scan,
    /// Send it to the phone.
    Phone,
}

impl ClipboardEntry {
    /// What its card offers, besides pinning and deleting it.
    pub fn ops(&self) -> &'static [ClipOp] {
        match (self.kind, self.flavor) {
            _ if !self.full => &[],
            (ClipboardKind::Files, _) => &[ClipOp::Open],
            (ClipboardKind::Image, _) => &[ClipOp::Scan],
            (_, Flavor::Link) => &[ClipOp::Open, ClipOp::Qr],
            (_, Flavor::Color(_)) => &[],
            // Longer, a QR code is too dense to read off a screen.
            _ if self.search.len() > 280 => &[],
            _ => &[ClipOp::Qr],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotificationRecord {
    /// SQLite row id (negative for records that were not persisted).
    pub id: i64,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub time_label: String,
    /// `desktop-entry` hint or app id, used to focus the app's window on click.
    pub desktop_entry: Option<String>,
    /// Attached files (`x-kde-urls`, `file://` only); persisted.
    pub urls: Vec<String>,
    /// App actions as (key, label); in memory only, live while the sender is.
    pub actions: Vec<(String, String)>,
    /// Id isle's notification server gave it; `None` once the app is gone.
    pub server_id: Option<u32>,
    // The rest is in memory only, as the app sent it.
    /// Critical urgency: alerts through Do Not Disturb and stays until handled.
    pub urgent: bool,
    /// The phone is ringing: its buttons show without the pointer.
    pub call: bool,
    /// How long the alert stays up, when the app asked for something specific.
    pub timeout: Option<Duration>,
    /// Carries a progress value: updates never alert again.
    pub progress: bool,
    /// First web link of the body.
    pub link: Option<String>,
    pub icon: crate::tray::TrayIcon,
    /// Thumbnail of the attached picture.
    pub image: crate::tray::TrayIcon,
    /// The app accepts an inline reply; the hint to show in its empty field.
    pub reply_placeholder: Option<String>,
    /// Process that sent it, to find its exact window.
    pub sender_pid: Option<u32>,
    /// Its exact window, when isle knows it (agents).
    pub sender_window: Option<u32>,
    /// The reminder that rang.
    pub task: Option<i64>,
    /// What isle itself offers to do about it.
    pub offer: Option<Offer>,
}

/// An app using the microphone or the camera.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub since: chrono::DateTime<chrono::Local>,
    pub place: CallPlace,
}

impl Call {
    pub fn minutes(&self) -> u32 {
        let passed = crate::clock::now() - self.since;
        passed.num_minutes().clamp(0, 6000) as u32
    }
}

/// Where a call is, as far as window titles tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallPlace {
    /// `Meet`, `Zoom`…
    pub service: Option<String>,
    /// Name or code of the meeting.
    pub title: Option<String>,
    pub window: Option<u32>,
}

/// The same meeting again within this time goes on with its clock.
const CALL_RESUME: Duration = Duration::from_secs(30 * 60);

/// Button of one of isle's own notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Process id and its start time, as ids are reused.
    CloseApp(u32, u64),
    CancelPowerOff,
}

/// An AI agent waiting for a permission, shown until someone decides.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PermissionAsk {
    pub id: u64,
    /// Agent and project: `Claude Code · isle`.
    pub title: String,
    /// What it wants to do: `Quiere ejecutar`.
    pub verb: String,
    /// The command or file, literal.
    pub detail: String,
    /// `detail` is all of it; otherwise it cannot be approved from here.
    pub complete: bool,
    pub icon: crate::tray::TrayIcon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionAnswer {
    Allow,
    Deny,
    /// Leave it to the terminal, and go there.
    Terminal,
    /// Leave it to the terminal.
    Dismiss,
}

/// Columns and lines of a permission alert, and its logical width.
const PERMISSION_COLS: usize = 56;
pub const PERMISSION_LINES: usize = 8;
const PERMISSION_W: f32 = 460.0;
/// A permission alert ignores clicks this long after it changes: it may appear right
/// under a click meant for something else.
const PERMISSION_GUARD: Duration = Duration::from_millis(500);

/// Breaks `text` into lines of `cols` without altering it: spaces stay, and whatever
/// could hide part of a command (control, bidirectional or zero-width characters) is
/// spelled out.
pub fn wrap_literal(text: &str, cols: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for c in text.chars() {
        let hidden = c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e0fff}');
        let piece = match c {
            '\n' => "¶".to_string(),
            _ if hidden => format!("\\u{{{:x}}}", c as u32),
            _ => c.to_string(),
        };
        // Other scripts may be twice as wide: count them so nothing runs off the pill.
        let width: usize = piece
            .chars()
            .map(|c| if c < '\u{250}' { 1 } else { 2 })
            .sum();
        if used + width > cols && used > 0 {
            lines.push(String::new());
            used = 0;
        }
        lines.last_mut().expect("never empty").push_str(&piece);
        used += width;
        if c == '\n' {
            lines.push(String::new());
            used = 0;
        }
    }
    if lines.len() > 1 && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// What isle itself can do with a notification's attached file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOp {
    Copy,
    Open,
    Folder,
    /// Open a picture in Spectacle's editor.
    Edit,
    /// Move to the trash.
    Trash,
}

/// For how long a notification is put off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snooze {
    TenMinutes,
    Hour,
    /// At 9:00.
    Tomorrow,
}

impl Snooze {
    const ALL: [(&str, Self); 3] = [
        ("10 min", Self::TenMinutes),
        ("1 h", Self::Hour),
        ("Mañana", Self::Tomorrow),
    ];

    pub fn until(self, now: chrono::NaiveDateTime) -> chrono::NaiveDateTime {
        match self {
            Self::TenMinutes => now + chrono::Duration::minutes(10),
            Self::Hour => now + chrono::Duration::hours(1),
            Self::Tomorrow => (now.date() + chrono::Days::new(1))
                .and_hms_opt(9, 0, 0)
                .unwrap_or(now),
        }
    }
}

/// How long a button that ends the session has to be held.
const POWER_HOLD: Duration = Duration::from_secs(1);

/// Each right click on the power button: 30 min, 1 h, 2 h, never.
fn next_power_off(
    at: Option<chrono::DateTime<chrono::Local>>,
    now: chrono::DateTime<chrono::Local>,
) -> Option<chrono::DateTime<chrono::Local>> {
    let left = at.map_or(0, |at| (at - now).num_minutes());
    let minutes = match left {
        _ if at.is_none() => 30,
        ..30 => 60,
        30..60 => 120,
        _ => return None,
    };
    // On the minute, when the clock wakes isle up anyway.
    let secs = chrono::Duration::seconds(now.second().into());
    Some(now + chrono::Duration::minutes(minutes) - secs)
}

fn snooze_buttons(id: i64) -> impl Iterator<Item = NotifButton> {
    Snooze::ALL
        .into_iter()
        .map(move |(label, time)| NotifButton {
            label: label.to_string(),
            action: HitAction::Snooze(id, time),
        })
}

/// One button of a notification (on the alert or its history card).
#[derive(Debug, Clone, PartialEq)]
pub struct NotifButton {
    pub label: String,
    pub action: HitAction,
}

/// A notification button the user pressed, for the app to carry out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingNotifAction {
    App { server_id: u32, key: String },
    File { url: String, op: FileOp },
    Link(String),
    Reply { server_id: u32, text: String },
}

/// How far a pressed file must move to be dragged (px).
const DRAG_START: f32 = 8.0;
/// Clipboard cards shown at once.
pub const CLIP_CARDS: usize = 4;
/// Reminders shown at once, above the field to write a new one.
pub const TASK_ROWS: usize = 4;
const MAX_TASK_CHARS: usize = 160;

/// At most this many buttons on one notification.
const MAX_NOTIF_BUTTONS: usize = 4;
/// Time an alert stays up after the pointer leaves it, at least.
const NOTIFICATION_HOVER_GRACE: Duration = Duration::from_millis(1500);
/// Urgent alerts have no deadline; a far one keeps the timer arithmetic plain.
const NOTIFICATION_URGENT: Duration = Duration::from_secs(365 * 24 * 3600);
/// Body lines of a hovered alert, at most.
const ALERT_BODY_LINES: usize = 5;
/// Height of one body line of an alert.
pub const ALERT_LINE_H: f32 = 15.0;
/// Columns and visible lines of a notification opened on its tab.
const OPEN_COLS: usize = 70;
pub const OPEN_LINES: usize = 4;
/// Longest inline reply, in characters.
const MAX_REPLY_CHARS: usize = 500;

/// Breaks `text` into at most `max_lines` lines of `max_chars`, at spaces when possible;
/// text left out is marked with `…`.
pub fn wrap_words(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let max_chars = max_chars.max(2);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut len = 0;
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        if len > 0 && len + 1 + word.len() > max_chars {
            lines.push(std::mem::take(&mut line));
            len = 0;
        }
        while word.len() > max_chars {
            lines.push(word.drain(..max_chars).collect());
        }
        if lines.len() > max_lines {
            break;
        }
        if len > 0 {
            line.push(' ');
            len += 1;
        }
        len += word.len();
        line.extend(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let kept: String = last.chars().take(max_chars - 1).collect();
            *last = format!("{}…", kept.trim_end());
        }
    }
    lines
}

/// An update that only moves a progress forward (same text but for its digits).
pub fn is_progress_update(old: &NotificationRecord, new: &NotificationRecord) -> bool {
    fn fixed(r: &NotificationRecord) -> impl Iterator<Item = char> + '_ {
        r.summary
            .chars()
            .chain(std::iter::once('\n'))
            .chain(r.body.chars())
            .filter(|c| !c.is_ascii_digit())
    }
    new.progress || fixed(old).eq(fixed(new))
}

/// Local path of a `file://` URL, percent-decoded (`%20` → space, UTF-8 sequences).
/// A `%` not followed by two hex digits is kept as is.
pub fn file_url_path(url: &str) -> Option<String> {
    let raw = url.strip_prefix("file://")?.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let hex = raw
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (raw[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// `file://` URL of a local path, percent-encoded.
pub fn path_file_url(path: &str) -> String {
    let mut url = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

/// A picture isle can show and Spectacle can edit, by its extension.
pub fn is_picture(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp")
}

/// The single attached local file, if any: file buttons need exactly one.
fn single_file(record: &NotificationRecord) -> Option<&str> {
    match record.urls.as_slice() {
        [url] => url.strip_prefix("file://").map(|_| url.as_str()),
        _ => None,
    }
}

/// App actions (except `"default"`, which is the click on the body) and then the file
/// buttons, capped at `MAX_NOTIF_BUTTONS` by dropping trailing app actions.
/// `file_exists` gets the local path.
pub fn notification_buttons(
    record: &NotificationRecord,
    file_exists: impl Fn(&str) -> bool,
) -> Vec<NotifButton> {
    if record.task.is_some() {
        let done = NotifButton {
            label: "Hecho".to_string(),
            action: HitAction::ReminderDone(record.id),
        };
        return std::iter::once(done)
            .chain(snooze_buttons(record.id))
            .collect();
    }
    if let Some(offer) = record.offer {
        let label = match offer {
            Offer::CloseApp(..) => "Cerrar",
            Offer::CancelPowerOff => "Cancelar",
        };
        return vec![NotifButton {
            label: label.to_string(),
            action: HitAction::Offer(record.id, offer),
        }];
    }
    let mut files = Vec::new();
    if let Some(path) = single_file(record).and_then(file_url_path)
        && file_exists(&path)
    {
        let ops: &[(&str, FileOp)] = if is_picture(&path) {
            &[
                ("Copiar", FileOp::Copy),
                ("Editar", FileOp::Edit),
                ("Carpeta", FileOp::Folder),
                ("Borrar", FileOp::Trash),
            ]
        } else {
            &[
                ("Copiar", FileOp::Copy),
                ("Abrir", FileOp::Open),
                ("Carpeta", FileOp::Folder),
            ]
        };
        for &(label, op) in ops {
            files.push(NotifButton {
                label: label.to_string(),
                action: HitAction::NotificationFile(record.id, op),
            });
        }
    }
    let mut buttons = Vec::new();
    if record.server_id.is_some() && record.reply_placeholder.is_some() {
        buttons.push(NotifButton {
            label: "Responder".to_string(),
            action: HitAction::NotificationReply(record.id),
        });
    }
    let link = record.link.is_some().then(|| NotifButton {
        label: "Abrir enlace".to_string(),
        action: HitAction::NotificationLink(record.id),
    });
    if record.server_id.is_some() {
        let room =
            MAX_NOTIF_BUTTONS.saturating_sub(buttons.len() + files.len() + link.iter().len());
        buttons.extend(
            record
                .actions
                .iter()
                .enumerate()
                .filter(|(_, (key, _))| key != "default" && key != "inline-reply")
                .map(|(i, (_, label))| NotifButton {
                    label: match label.chars().count() {
                        0..=18 => label.clone(),
                        _ => format!("{}…", label.chars().take(17).collect::<String>()),
                    },
                    action: HitAction::NotificationAction(record.id, i),
                })
                .take(room),
        );
    }
    buttons.extend(link);
    buttons.extend(files);
    buttons.truncate(MAX_NOTIF_BUTTONS);
    buttons
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    pub label: String,
    pub used_percent: f32,
    pub reset_time_rfc3339: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsagePool {
    pub id: String,
    pub name: String,
    pub plan: String,
    pub windows: Vec<UsageWindow>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgyUsageState {
    pub pools: Vec<UsagePool>,
    pub updated_label: String,
    pub updated_epoch_secs: i64,
    pub loading: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderAction {
    ToggleStartStop,
    TogglePause,
    SaveReplay,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordingStatus {
    pub backend: String,
    pub label: String,
    pub elapsed_secs: u64,
    pub paused: bool,
    pub can_pause: bool,
    pub replay_active: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransientEvent {
    Volume {
        percent: u8,
        muted: bool,
    },
    Brightness {
        percent: u8,
    },
    MicMute {
        muted: bool,
    },
    Battery {
        percent: u8,
        state: BatteryChargeState,
    },
    Notification {
        app: String,
        summary: String,
        body: String,
        /// History record the alert shows; `None` for folded summaries ("N nuevas").
        record_id: Option<i64>,
    },
    /// The first of `permissions`.
    Permission,
    Info {
        title: String,
        /// Something didn't happen (cancelled, an error): drawn with ✕ instead of ✓.
        failed: bool,
        subtitle: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PomodoroState {
    pub work_mins: u32,
    pub break_mins: u32,
    pub remaining_secs: u32,
    pub total_secs: u32,
    pub running: bool,
    pub is_break: bool,
}

impl Default for PomodoroState {
    fn default() -> Self {
        Self {
            work_mins: 25,
            break_mins: 5,
            remaining_secs: 25 * 60,
            total_secs: 25 * 60,
            running: false,
            is_break: false,
        }
    }
}

impl PomodoroState {
    pub fn adjust_work(&mut self, delta: i32) {
        if self.running {
            return;
        }
        self.work_mins = (self.work_mins as i32 + delta).clamp(5, 90) as u32;
        if !self.is_break {
            self.total_secs = self.work_mins * 60;
            self.remaining_secs = self.total_secs;
        }
    }

    pub fn adjust_break(&mut self, delta: i32) {
        if self.running {
            return;
        }
        self.break_mins = (self.break_mins as i32 + delta).clamp(1, 30) as u32;
        if self.is_break {
            self.total_secs = self.break_mins * 60;
            self.remaining_secs = self.total_secs;
        }
    }

    pub fn reset_keeping_lengths(&mut self) {
        self.running = false;
        self.is_break = false;
        self.total_secs = self.work_mins * 60;
        self.remaining_secs = self.total_secs;
    }

    pub fn formatted(&self) -> String {
        let mins = self.remaining_secs / 60;
        let secs = self.remaining_secs % 60;
        format!("{mins:02}:{secs:02}")
    }

    pub fn progress(&self) -> f32 {
        if self.total_secs == 0 {
            return 0.0;
        }
        1.0 - (self.remaining_secs as f32 / self.total_secs as f32).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Activity {
    /// File copies: the first of `jobs`.
    Jobs,
    Pomodoro,
    Camera,
    MicActive {
        app_name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationMutation {
    Delete(i64),
    Clear,
    SetDnd(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskMutation {
    Add(Reminder),
    /// Done, from its alert.
    Complete(i64),
    Toggle(i64),
    Delete(i64),
    ClearCompleted,
}

#[derive(Debug, Clone)]
pub enum IslandCommand {
    PointerEnter(f32, f32),
    PointerMove(f32, f32),
    PointerLeave,
    LeftClick(f32, f32),
    RightClick(f32, f32),
    Escape,
    /// Unconditionally closes the island (e.g. click outside / focus lost).
    Collapse,
    TextInput(String),
    Backspace,
    SubmitInput,
    ToggleExpand,
    SelectTab(ExpandedTab),
    /// Expands the island on `tab`, or collapses it when it already shows that tab.
    OpenTab(ExpandedTab),
    /// Opens the reminders ready to write one (or closes them, if they are).
    QuickAdd,
    AddReminder(String),
    UpdateNetwork(NetworkStatus),
    UpdateNetworkList(NetworkList),
    /// Network action failed; optionally re-opens the password bar for that SSID.
    NetworkError {
        message: String,
        retry_password_for: Option<(String, String, WifiSecurity)>,
    },
    /// Opens Control directly on the Networks subview, or collapses if already showing it.
    OpenNetworks,
    UpdateBluetooth(Option<BluetoothStatus>),
    UpdateBluetoothList(BluetoothList),
    BluetoothError(String),
    UpdateAudioOutputs(Vec<AudioOutput>, String),
    UpdateNightLight(Option<NightLightStatus>),
    UpdatePowerProfile(Option<PowerProfileStatus>),
    UpdatePhone(Option<PhoneStatus>),
    UpdateBatteryTime(Option<u32>),
    /// Left button released (ends a slider drag).
    LeftRelease,
    PomodoroToggle,
    PomodoroReset,
    TriggerTransient(TransientEvent, Duration),
    UpdateVolume {
        percent: u8,
        muted: bool,
        show_osd: bool,
    },
    UpdateBrightness {
        percent: u8,
        show_osd: bool,
    },
    UpdateBattery {
        status: BatteryStatus,
        show_osd: bool,
    },
    PushNotification(NotificationRecord),
    /// Same record id, new content (`replaces_id`): no new alert.
    UpdateNotification(NotificationRecord),
    /// The app behind this server id is gone: its action buttons no longer work.
    NotificationGone {
        server_id: u32,
        /// The app (or isle) closed it, rather than the app leaving the bus: a
        /// `notify-send` exits right away and its alert must stay.
        closed: bool,
    },
    /// Shows one notification's full text on the Notifications tab.
    ShowNotification(i64),
    AskPermission(PermissionAsk),
    UpdateJob(Job),
    EndJob(u32),
    SetKeepAwake(bool),
    /// Decided elsewhere (its terminal), or the agent is gone.
    WithdrawPermission(u64),
    /// Thumbnail for the notification with this server id.
    SetNotificationImage(u32, crate::tray::TrayIcon),
    SetNotifications(Vec<NotificationRecord>),
    /// Mouse wheel over the island (positive = down).
    Scroll(f32),
    UpdateClipboard(Vec<ClipboardEntry>),
    ShowQr(QrCode),
    UpdateFiles(Vec<FileCard>),
    /// Opens the files view, or closes it if it is open.
    OpenFiles,
    /// Files are being dragged over the island, or no longer.
    DropHover(bool),
    /// Arrow keys: previous or next item.
    Move(i32),
    /// Arrow keys (x, y): along the cards, or to the nearest button that way.
    Arrow(i32, i32),
    /// Next or previous tab.
    StepTab(i32),
    /// Deletes what the keyboard is on.
    DeleteFocused,
    UpdateGadgets(Vec<Gadget>),
    SetTasks(Vec<TaskItem>),
    CalendarStepMonth(i32),
    CalendarResetToday,
    SetMicActive(Option<String>),
    /// Program that has the camera open.
    SetCamera(Option<String>),
    SetCallPlace(CallPlace),
    SetSharing(Option<(String, String)>),
    UpdateMicMute {
        muted: bool,
        show_osd: bool,
    },
    SetRecording(Option<RecordingStatus>),
    UpdateRecorderInfo {
        recording: Option<RecordingStatus>,
        obs_connected: bool,
        gsr_available: bool,
    },
    UpdateAgyUsage(AgyUsageState),
    SetFullscreen(bool),
    ReloadConfig(Box<Config>, Box<ResolvedTheme>),
}

/// Clickable button hit-box recorded in logical canvas coordinates during layout/render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitAction {
    SelectTab(ExpandedTab),
    PomodoroToggle,
    PomodoroReset,
    PomodoroWorkDelta(i32),
    PomodoroBreakDelta(i32),
    SelectClipboardItem(i32),
    Clip(i32, ClipOp),
    ScanScreen,
    CloseQr,
    /// Index into `files`. `Open` also starts dragging it.
    File(usize, FileCardOp),
    /// Drags everything in the tray at once, or copies it.
    TrayAll,
    ClearTray,
    SetClipboardFilter(ClipboardFilter),
    ClearClipboard,
    ClearNotifications,
    DismissNotification(i64),
    FocusNotification(i64),
    /// (record id, index into `record.actions`).
    NotificationAction(i64, usize),
    NotificationFile(i64, FileOp),
    NotificationLink(i64),
    /// Shows for how long the notification can be put off.
    SnoozeMenu(i64),
    Snooze(i64, Snooze),
    ReminderDone(i64),
    /// Opens the reply field on the notification's alert.
    NotificationReply(i64),
    SendReply,
    /// Answer to the permission with this id.
    Permission(u64, PermissionAnswer),
    /// Back from one notification's full text to the list.
    CloseNotification,
    ToggleDnd,
    FocusTaskInput,
    ToggleTask(i64),
    DeleteTask(i64),
    ClearCompletedTasks,
    CalendarPrevMonth,
    CalendarNextMonth,
    CalendarToday,
    SelectCalendarDay(u32),
    SelectUsagePool(usize),
    RefreshAgyUsage,
    RecordingToggle,
    RecordingPause,
    RecordingSaveReplay,
    Collapse,
    ControlTile(ControlTile),
    /// Opens the Networks subview inside Control.
    OpenNetworks,
    /// Returns from the Networks subview to Control.
    CloseNetworks,
    /// Triggers a manual Wi-Fi scan.
    ScanNetworks,
    /// Opens KDE System Settings network page from the Networks header.
    OpenNetworkSettings,
    /// Connects to (or prompts password for) `network_list.wifi[index]`.
    WifiRow(usize),
    /// Disconnects `network_list.wifi[index]`.
    WifiDisconnect(usize),
    /// Forgets (deletes) the saved profile of `network_list.wifi[index]`.
    WifiForget(usize),
    /// Disconnects the active wired connection.
    WiredDisconnect,
    /// Toggles showing the Wi-Fi password in plain text.
    WifiPasswordReveal,
    /// Submits the inline Wi-Fi password.
    WifiPasswordSubmit,
    /// Cancels the inline Wi-Fi password prompt.
    WifiPasswordCancel,
    /// Opens the Bluetooth subview inside Control.
    OpenBluetooth,
    /// Returns from the Bluetooth subview to Control.
    CloseBluetooth,
    /// Triggers a manual Bluetooth discovery scan.
    ScanBluetooth,
    /// Opens KDE System Settings Bluetooth page from the Bluetooth header.
    OpenBluetoothSettings,
    /// Connects (or pairs + connects) `bluetooth_list.devices[index]`.
    BluetoothRow(usize),
    /// Disconnects `bluetooth_list.devices[index]`.
    BluetoothDisconnect(usize),
    /// Forgets (removes) `bluetooth_list.devices[index]`.
    BluetoothForget(usize),
    Slider(Slider),
    ToggleMute,
    ToggleMicMute,
    GoToCall,
    StopSharing,
    RingPhone,
    NextAudioOutput,
    Job(u32, JobOp),
    /// Shows or hides the power buttons.
    PowerMenu,
    Session(SessionOp),
    /// (record id, what to do).
    Offer(i64, Offer),
}

#[derive(Debug, Clone, Copy)]
pub struct HitTarget {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub action: HitAction,
}

impl HitTarget {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }
}

pub struct IslandState {
    pub config: Config,
    pub theme: ResolvedTheme,
    pub mode: IslandMode,
    pub active_tab: ExpandedTab,
    /// Tab shown before the last switch and the switch's progress (0 → 100), so the tab
    /// highlight can slide and the page cross in.
    pub prev_tab: ExpandedTab,
    pub tab_anim: Spring1D,
    /// Closing the expanded island: its content fades out (1 → 0) before the pill shrinks.
    pub close_fade: f32,
    close_fade_since: Option<Instant>,
    shown_mode: IslandMode,
    /// Latest `now` seen by `apply`/`tick`, for code paths without one.
    last_now: Instant,
    pub hovered: bool,
    pub hover_since: Option<Instant>,
    pub pointer_pos: Option<(f32, f32)>,
    pub fullscreen_hidden: bool,

    pub pomodoro: PomodoroState,
    pub mic_active: Option<String>,
    pub mic_muted: bool,
    pub recording_active: Option<RecordingStatus>,
    pub obs_connected: bool,
    pub gsr_available: bool,
    pub pending_recorder_action: Option<RecorderAction>,
    pub anim_time: f32,
    pub volume_percent: Option<u8>,
    pub volume_muted: bool,
    pub brightness_percent: Option<u8>,
    pub battery: Option<BatteryStatus>,
    pub network: Option<NetworkStatus>,
    pub status_hovered: bool,
    /// Window dodging for each pill (see `dodge`).
    pub island_dodge: Dodge,
    pub status_dodge: Dodge,
    pub workspace_dodge: Dodge,
    /// Panel mode: a window reaches the reserved strip (set by the app).
    pub panel_touch: bool,
    /// Panel mode: the pills melting into the panel, 0 (pills) → 100 (panel).
    pub panel_merge: Spring1D,
    /// Tray menu entrance, 0 → 100 (fade and a short drop).
    pub menu_anim: Spring1D,
    /// `island_tucked()` as of the last target sync, to notice when it flips.
    island_tucked_applied: bool,
    pub status_pointer: Option<(f32, f32)>,
    pub tray_items: Vec<TrayItem>,
    /// Desktops and activities (the workspace pill reads them with `fullscreen_hidden`).
    pub workspaces: WorkspaceView,
    /// Keyboard layouts (short names) and the current index.
    pub keyboard_layouts: Vec<String>,
    pub keyboard_layout: usize,
    /// Program that has the camera open.
    pub camera_app: Option<String>,
    /// The screen is being shared: tray item that says so, and its title.
    pub sharing: Option<(String, String)>,
    pub pending_stop_sharing: Option<String>,
    pub phone: Option<PhoneStatus>,
    /// Minutes to empty or to full (see `battery`), rounded to 5.
    pub battery_minutes: Option<u32>,
    pub usb_drives: Vec<UsbDrive>,
    pub tray_menu: Option<TrayMenu>,
    pub bluetooth: Option<BluetoothStatus>,
    pub audio_outputs: Vec<AudioOutput>,
    /// Default output's sink name.
    pub audio_default: String,
    pub night_light: Option<NightLightStatus>,
    pub power_profile: Option<PowerProfileStatus>,
    /// Control actions for the app layer to carry out.
    pub pending_controls: Vec<ControlAction>,
    /// Slider being dragged: which one and its track (x, width).
    slider_drag: Option<(Slider, f32, f32)>,
    pub clipboard_items: Vec<ClipboardEntry>,
    pub clipboard_filter: ClipboardFilter,
    pub clip_query: String,
    /// First card shown.
    pub clip_scroll: usize,
    /// Card chosen with the arrow keys.
    pub clip_cursor: Option<usize>,
    pub clip_qr: Option<QrCode>,
    pub pending_clips: Vec<(i32, ClipOp)>,
    pub files: Vec<FileCard>,
    pub drop_hover: bool,
    /// Files pressed and where: a drag if the pointer moves, else a click.
    file_press: Option<(HitAction, f32, f32)>,
    pub pending_file_ops: Vec<(Vec<String>, FileCardOp)>,
    /// Files to start dragging out.
    pub pending_drag: Option<Vec<String>>,
    pub pending_files_list: bool,
    pub recent_notifications: Vec<NotificationRecord>,
    pub unread_notifications: usize,
    /// Do Not Disturb: notifications are kept but never pop an alert.
    pub dnd: bool,
    pub notif_scroll: usize,
    pub pending_notification_mutations: Vec<NotificationMutation>,
    /// Notification whose app window should be focused (resolved by the Wayland layer).
    pub pending_focus: Option<NotificationRecord>,
    /// Server ids the user dismissed, to tell their apps.
    pub pending_notif_close: Vec<u32>,
    /// File copies and the like in progress, oldest first.
    pub jobs: Vec<Job>,
    /// The screen is kept on.
    pub keep_awake: bool,
    /// Agents waiting for a permission, the one shown first.
    pub permissions: std::collections::VecDeque<PermissionAsk>,
    /// First line shown of a long permission.
    pub permission_scroll: usize,
    /// When the permission alert last changed, for `PERMISSION_GUARD`.
    permission_shown_at: Option<Instant>,
    /// Answers given, for the app to send.
    pub pending_permissions: Vec<(u64, PermissionAnswer)>,
    /// Urgent notifications not handled yet, oldest first.
    urgent: Vec<i64>,
    /// Notification whose full text the Notifications tab shows instead of the list.
    pub notif_open: Option<i64>,
    /// Inline reply being written: record id and text.
    pub reply: Option<(i64, String)>,
    pub pending_notif_action: Option<(NotificationRecord, PendingNotifAction)>,
    /// Time left on a notification alert while the pointer rests on it.
    transient_paused: Option<Duration>,
    burst_count: u32,
    burst_until: Option<Instant>,
    queued_while_hidden: u32,
    /// Notifications kept quiet during the current meeting.
    queued_in_meeting: u32,
    pub call: Option<Call>,
    /// The last one and when it ended: some apps let go of the microphone when muted.
    last_call: Option<(Call, Instant)>,
    /// Window of the call to raise.
    pub pending_call_window: Option<u32>,
    /// When the pill's microphone button was last pressed: the pill itself shows the change.
    mic_clicked: Option<Instant>,
    pub pending_clipboard_select: Option<i32>,
    pub pending_clipboard_clear: bool,
    pub clear_confirm_until: Option<Instant>,
    /// The power buttons are showing.
    pub power_menu: bool,
    /// Control tab is showing the Networks subview instead of the main grid.
    pub network_view: bool,
    pub network_list: NetworkList,
    pub network_scroll: usize,
    pub network_password: Option<WifiPasswordPrompt>,
    pub network_error: Option<String>,
    /// Control tab is showing the Bluetooth subview instead of the main grid.
    pub bluetooth_view: bool,
    pub bluetooth_list: BluetoothList,
    pub bluetooth_scroll: usize,
    pub bluetooth_error: Option<String>,
    /// Restarting or shutting down needs the button held: which one and since when.
    power_hold: Option<(SessionOp, Instant)>,
    /// When the computer turns itself off.
    pub power_off_at: Option<chrono::DateTime<chrono::Local>>,
    pub pending_offer: Option<Offer>,
    /// Where the arrow keys are. It acts as the pointer, so things light up as if hovered.
    pub key_nav: Option<(f32, f32)>,
    pub gadgets: Vec<Gadget>,
    pub tasks: Vec<TaskItem>,
    pub task_input: String,
    pub task_input_focused: bool,
    pub task_scroll: usize,
    /// Opened just to write one reminder: Enter saves it and closes.
    quick_add: bool,
    /// Notification whose buttons are the times it can be put off.
    snoozing: Option<i64>,
    pub pending_snoozes: Vec<(NotificationRecord, Snooze)>,
    pub pending_task_mutations: Vec<TaskMutation>,
    pub calendar_year: i32,
    pub calendar_month: u32,
    pub calendar_selected_day: Option<u32>,
    pub calendar_event_days: HashSet<(i32, u32, u32)>,
    pub agy_usage: AgyUsageState,
    pub usage_pool_index: usize,
    pub pending_agy_refresh: Option<bool>,
    pub transient: Option<(TransientEvent, Instant)>,

    pub width_spring: Spring1D,
    pub height_spring: Spring1D,
    pub radius_spring: Spring1D,
    pub opacity_spring: Spring1D,

    pub hit_targets: Vec<HitTarget>,
    pub hover_cards: Vec<(f32, f32, f32, f32)>,
    last_hover_sig: (Option<usize>, Option<usize>),
    last_second_tick: Instant,
    /// (charging, live mic) seen on the last tick, to detect a new pulse cause.
    pulse_sig: (bool, bool),
    pulse_window_until: Option<Instant>,
    pulse_window_open: bool,
    /// Breathing amplitude in 0..=1 (0 = still glow).
    pulse_amp: f32,
}

impl IslandState {
    pub fn new(config: Config, theme: ResolvedTheme) -> Self {
        let today = crate::clock::now().date_naive();
        let mut state = Self {
            config,
            theme,
            mode: IslandMode::Idle,
            active_tab: ExpandedTab::Overview,
            prev_tab: ExpandedTab::Overview,
            // Critically damped, settles in ~0.2 s.
            tab_anim: Spring1D::new(100.0, 400.0, 40.0),
            close_fade: 0.0,
            close_fade_since: None,
            shown_mode: IslandMode::Idle,
            last_now: Instant::now(),
            hovered: false,
            hover_since: None,
            pointer_pos: None,
            fullscreen_hidden: false,
            pomodoro: PomodoroState::default(),
            mic_active: None,
            mic_muted: false,
            recording_active: None,
            obs_connected: false,
            gsr_available: false,
            pending_recorder_action: None,
            anim_time: 0.0,
            volume_percent: None,
            volume_muted: false,
            brightness_percent: None,
            battery: None,
            network: None,
            status_hovered: false,
            island_dodge: Dodge::default(),
            status_dodge: Dodge::default(),
            workspace_dodge: Dodge::default(),
            menu_anim: Spring1D::new(100.0, 500.0, 44.7),
            panel_touch: false,
            // Critically damped, ~0.3 s.
            panel_merge: Spring1D::new(0.0, 180.0, 26.8),
            island_tucked_applied: false,
            status_pointer: None,
            tray_items: Vec::new(),
            workspaces: WorkspaceView::default(),
            keyboard_layouts: Vec::new(),
            keyboard_layout: 0,
            camera_app: None,
            sharing: None,
            pending_stop_sharing: None,
            queued_in_meeting: 0,
            call: None,
            last_call: None,
            pending_call_window: None,
            mic_clicked: None,
            phone: None,
            battery_minutes: None,
            usb_drives: Vec::new(),
            tray_menu: None,
            bluetooth: None,
            audio_outputs: Vec::new(),
            audio_default: String::new(),
            night_light: None,
            power_profile: None,
            pending_controls: Vec::new(),
            slider_drag: None,
            clipboard_items: Vec::new(),
            clipboard_filter: ClipboardFilter::All,
            clip_query: String::new(),
            clip_scroll: 0,
            clip_cursor: None,
            clip_qr: None,
            pending_clips: Vec::new(),
            files: Vec::new(),
            drop_hover: false,
            file_press: None,
            pending_file_ops: Vec::new(),
            pending_drag: None,
            pending_files_list: false,
            recent_notifications: Vec::new(),
            unread_notifications: 0,
            dnd: false,
            notif_scroll: 0,
            pending_notification_mutations: Vec::new(),
            pending_focus: None,
            pending_notif_close: Vec::new(),
            jobs: Vec::new(),
            keep_awake: false,
            permissions: Default::default(),
            permission_scroll: 0,
            permission_shown_at: None,
            pending_permissions: Vec::new(),
            urgent: Vec::new(),
            notif_open: None,
            reply: None,
            pending_notif_action: None,
            transient_paused: None,
            burst_count: 0,
            burst_until: None,
            queued_while_hidden: 0,
            pending_clipboard_select: None,
            pending_clipboard_clear: false,
            clear_confirm_until: None,
            power_menu: false,
            network_view: false,
            network_list: NetworkList::default(),
            network_scroll: 0,
            network_password: None,
            network_error: None,
            bluetooth_view: false,
            bluetooth_list: BluetoothList::default(),
            bluetooth_scroll: 0,
            bluetooth_error: None,
            power_hold: None,
            power_off_at: None,
            pending_offer: None,
            key_nav: None,
            gadgets: Vec::new(),
            tasks: Vec::new(),
            task_input: String::new(),
            task_input_focused: false,
            task_scroll: 0,
            quick_add: false,
            snoozing: None,
            pending_snoozes: Vec::new(),
            pending_task_mutations: Vec::new(),
            calendar_year: today.year(),
            calendar_month: today.month(),
            calendar_selected_day: None,
            calendar_event_days: HashSet::new(),
            agy_usage: AgyUsageState::default(),
            usage_pool_index: 0,
            pending_agy_refresh: None,
            transient: None,
            width_spring: Spring1D::island(148.0),
            height_spring: Spring1D::island(28.0),
            radius_spring: Spring1D::gentle(14.0),
            opacity_spring: Spring1D::new(1.0, 260.0, 28.0),
            hit_targets: Vec::new(),
            hover_cards: Vec::new(),
            last_hover_sig: (None, None),
            last_second_tick: Instant::now(),
            pulse_sig: (false, false),
            pulse_window_until: None,
            pulse_window_open: false,
            pulse_amp: 0.0,
        };
        let (w, h, r, op) = state.target_metrics();
        state.width_spring.snap(w);
        state.height_spring.snap(h);
        state.radius_spring.snap(r);
        state.opacity_spring.snap(op);
        state
    }

    /// Returns the active microphone app that should be displayed on the compact pill.
    /// OBS keeps its PipeWire mic stream open even while idle, so we suppress OBS here until
    /// an actual recording/stream is active (then the Recording pill shows OBS + mic + pulse).
    pub fn visible_mic_active(&self) -> Option<&str> {
        let app = self.mic_active.as_deref()?;
        if self.recording_active.is_none() && app.to_ascii_lowercase().contains("obs") {
            return None;
        }
        Some(app)
    }

    /// The app in a call. OBS only records.
    fn call_app(&self) -> Option<&str> {
        self.visible_mic_active()
            .filter(|app| !app.to_ascii_lowercase().contains("obs"))
            .or(self.camera_app.as_deref().filter(|app| *app != "obs"))
            .or((self.recording_active.is_none() && self.screen_shared()).then_some("screen"))
    }

    /// What to call the call: its service, or the app that holds the microphone.
    pub fn call_name(&self) -> &str {
        let service = self.call.as_ref().and_then(|c| c.place.service.as_deref());
        service
            .or(self.visible_mic_active())
            .unwrap_or(if self.camera_live() {
                "Cámara en uso"
            } else {
                "Pantalla"
            })
    }

    pub fn queued_in_meeting(&self) -> u32 {
        self.queued_in_meeting
    }

    pub fn tabs(&self) -> Vec<ExpandedTab> {
        let call = self.call.as_ref().map(|_| ExpandedTab::Call);
        call.into_iter().chain(ExpandedTab::ALL).collect()
    }

    /// Opening the island during a call shows it first.
    fn start_on_call(&mut self) {
        if self.call.is_some() {
            self.active_tab = ExpandedTab::Call;
        }
    }

    /// The camera is on. Like its microphone, OBS's does not count until it records.
    pub fn camera_live(&self) -> bool {
        self.camera_app
            .as_deref()
            .is_some_and(|app| self.recording_active.is_some() || app != "obs")
    }

    /// An app sees the screen. OBS again only counts while it records.
    pub fn screen_shared(&self) -> bool {
        self.sharing.as_ref().is_some_and(|(_, with)| {
            self.recording_active.is_some() || !with.to_ascii_lowercase().contains("obs")
        })
    }

    /// Someone may be listening or watching.
    pub fn in_meeting(&self) -> bool {
        self.visible_mic_active().is_some() || self.camera_live() || self.screen_shared()
    }

    /// Only urgent alerts may show.
    pub fn quiet(&self) -> bool {
        self.dnd || (self.in_meeting() && self.config.notifications.quiet_in_meetings)
    }

    /// After the microphone, the camera or the recording changed: once the meeting is
    /// over, tells what it kept quiet.
    fn after_meeting(&mut self, now: Instant) {
        match (self.call_app().is_some(), self.call.take()) {
            (true, None) => {
                self.call = Some(Call {
                    since: crate::clock::now(),
                    place: CallPlace::default(),
                });
            }
            (false, Some(call)) => {
                self.last_call = Some((call, now));
                if self.active_tab == ExpandedTab::Call {
                    self.active_tab = ExpandedTab::Control;
                }
            }
            (_, same) => self.call = same,
        }
        if self.in_meeting() {
            return;
        }
        let queued = std::mem::take(&mut self.queued_in_meeting);
        if self.fullscreen_hidden && self.config.general.hide_on_fullscreen {
            self.queued_while_hidden += queued;
        } else {
            self.show_missed(queued, "Llegaron durante la reunión", now);
        }
    }

    /// One alert for the notifications that were not shown.
    fn show_missed(&mut self, count: u32, why: &str, now: Instant) {
        if count == 0 || self.dnd || self.mode == IslandMode::Expanded {
            return;
        }
        // Do not cover what is being written or decided.
        if self.reply.is_some() || self.permission_visible() {
            return;
        }
        self.transient = Some((
            TransientEvent::Notification {
                app: "Notificaciones".to_string(),
                summary: if count == 1 {
                    "1 nueva".to_string()
                } else {
                    format!("{count} nuevas")
                },
                body: why.to_string(),
                record_id: None,
            },
            now + NOTIFICATION_PEEK,
        ));
        self.transient_paused = None;
        self.mode = IslandMode::Transient;
        self.sync_mode_and_targets();
    }

    pub fn has_activity(&self) -> bool {
        self.recording_active.is_some()
            || self.pomodoro.running
            || !self.jobs.is_empty()
            || self.in_meeting()
    }

    pub fn is_charging(&self) -> bool {
        self.battery
            .is_some_and(|b| b.state == BatteryChargeState::Charging)
    }

    /// True while the breathing orb must keep redrawing: its cause is visible and it is
    /// still breathing (recording, hovered, recently started) or easing to rest.
    /// A settled orb is drawn still, so an idle pill does not wake up 20 times a second.
    pub fn has_ambient_pulse(&self) -> bool {
        self.ambient_cause() && (self.pulse_wants_motion() || self.pulse_amp > 0.0)
    }

    /// Breathing amplitude for the renderer: 0 draws the orb still, 1 fully breathing.
    pub fn pulse_amp(&self) -> f32 {
        if self.theme.reduced_motion {
            0.0
        } else {
            self.pulse_amp
        }
    }

    fn pulse_wants_motion(&self) -> bool {
        self.recording_active.is_some() || self.hovered || self.pulse_window_open
    }

    /// True while a breathing orb (charging, live mic, or recording) is visible.
    fn ambient_cause(&self) -> bool {
        if self.theme.reduced_motion
            || (self.fullscreen_hidden && self.config.general.hide_on_fullscreen)
            || self.mode == IslandMode::Expanded
            || (self.mode == IslandMode::Idle
                && self.config.general.idle_mode == IdleMode::Autohide
                && !self.hovered)
        {
            return false;
        }
        self.is_charging()
            || self.recording_active.is_some()
            || (self.visible_mic_active().is_some() && !self.mic_muted)
    }

    pub fn active_activity(&self) -> Option<Activity> {
        if !self.jobs.is_empty() {
            Some(Activity::Jobs)
        } else if let Some(app) = self.visible_mic_active() {
            Some(Activity::MicActive {
                app_name: app.to_string(),
            })
        } else if self.camera_live() || self.screen_shared() {
            Some(Activity::Camera)
        } else if self.pomodoro.running {
            Some(Activity::Pomodoro)
        } else {
            None
        }
    }

    /// Moves a slider: shown at once (it follows the pointer) and sent to the service.
    fn set_slider(&mut self, slider: Slider, percent: u8) {
        match slider {
            Slider::Volume => {
                if self.volume_percent != Some(percent) {
                    self.volume_percent = Some(percent);
                    self.pending_controls
                        .push(ControlAction::SetVolume(percent));
                }
            }
            Slider::Brightness => {
                if self.brightness_percent != Some(percent) {
                    self.brightness_percent = Some(percent);
                    self.pending_controls
                        .push(ControlAction::SetBrightness(percent));
                }
            }
        }
    }

    fn control_tile_clicked(&mut self, tile: ControlTile, now: Instant) {
        let action = match tile {
            ControlTile::Wifi => self.network.as_ref().map(|_| ControlAction::ToggleWifi),
            ControlTile::Bluetooth => self
                .bluetooth
                .as_ref()
                .map(|_| ControlAction::ToggleBluetooth),
            ControlTile::Dnd => {
                self.handle_hit_action(HitAction::ToggleDnd, now);
                None
            }
            ControlTile::NightLight => self.night_light.map(|n| {
                if n.enabled {
                    ControlAction::SetNightLightInhibited(!n.inhibited)
                } else {
                    ControlAction::OpenSettings("kcm_nightlight")
                }
            }),
            ControlTile::Power => self
                .power_profile
                .as_ref()
                .map(|p| ControlAction::SetPowerProfile(p.next())),
            ControlTile::KeepAwake => Some(ControlAction::KeepAwake(!self.keep_awake)),
        };
        if let Some(action) = action {
            // It takes you out of the island.
            if matches!(action, ControlAction::OpenSettings(_)) {
                self.mode = IslandMode::Idle;
                self.sync_mode_and_targets();
            }
            self.pending_controls.push(action);
        }
    }

    pub fn status_view(&self) -> StatusView {
        let hidden = &self.config.status_pill.tray_hidden;
        StatusView {
            tray: self
                .tray_items
                .iter()
                .filter(|i| i.status != TrayStatus::Passive && !hidden.contains(&i.id))
                .cloned()
                .collect(),
            tray_menu: self.tray_menu.clone(),
            layout: (self.keyboard_layouts.len() > 1)
                .then(|| self.keyboard_layouts.get(self.keyboard_layout).cloned())
                .flatten(),
            camera: self.camera_app.is_some(),
            usb: self.usb_drives.len(),
            pointer: self.status_pointer,
            network: self.network.clone(),
            volume: self.volume_percent.map(|p| (p, self.volume_muted)),
            battery: self.battery,
            dnd: self.dnd,
            keep_awake: self.keep_awake,
            hovered: self.status_hovered,
            hidden: self.fullscreen_hidden,
            tuck: (self.status_dodge.amount() * 1000.0).round() as i32,
            lift: self.side_lift(self.status_dodge.covered && self.tray_menu.is_none()),
            flush: self.panel_mode()
                || self.side_lift(self.status_dodge.covered && self.tray_menu.is_none()) > 0,
            merge: (self.panel_amount() * 1000.0).round() as i32,
            menu_in: (self.menu_anim.value * 10.0).round() as i32,
        }
    }

    pub fn workspace_view(&self) -> WorkspaceView {
        WorkspaceView {
            hidden: self.fullscreen_hidden,
            tuck: (self.workspace_dodge.amount() * 1000.0).round() as i32,
            lift: self.side_lift(self.workspace_dodge.covered),
            flush: self.panel_mode() || self.side_lift(self.workspace_dodge.covered) > 0,
            merge: (self.panel_amount() * 1000.0).round() as i32,
            ..self.workspaces.clone()
        }
    }

    pub fn current_pill(&self) -> PillRect {
        if self.opacity_spring.value <= 0.02 {
            return PillRect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
                radius: 0.0,
            };
        }
        let mut pill = PillRect::positioned(
            self.width_spring.value,
            self.height_spring.value,
            self.radius_spring.value,
            &self.config.position,
        );
        pill.y += self.island_lift();
        pill
    }

    fn dodge_enabled(&self) -> bool {
        self.config.general.window_mode == WindowMode::Dodge && !self.fullscreen_hidden
    }

    pub fn panel_mode(&self) -> bool {
        self.config.general.window_mode == WindowMode::Panel
    }

    /// How far the pills have melted into the panel, 0.0 … 1.0.
    pub fn panel_amount(&self) -> f32 {
        (self.panel_merge.value / 100.0).clamp(0.0, 1.0)
    }

    /// Where a pill (28 px) sits inside its flush surface: at its usual distance from the
    /// edge, moving to the middle of the strip as it melts into the panel.
    fn panel_pill_y(&self) -> f32 {
        let rest = self.config.position.offset_y.max(0) as f32;
        let centred = ((self.config.general.panel_height as f32 - 28.0) * 0.5).max(0.0);
        rest + (centred - rest) * self.panel_amount()
    }

    /// The island is (becoming) a line: only when idle or showing a live activity, never over
    /// an alert, the open island or a recording.
    pub fn island_tucked(&self) -> bool {
        self.island_dodge
            .wants_tuck(self.island_dodge_enabled(), self.island_held())
    }

    fn island_dodge_enabled(&self) -> bool {
        self.dodge_enabled() && !self.config.position.anchor.is_bottom()
    }

    fn island_held(&self) -> bool {
        !matches!(self.mode, IslandMode::Idle | IslandMode::Compact)
            || self.recording_active.is_some()
    }

    /// While a window covers a pill (tucked or peeking), its surface sits flush with the
    /// screen edge, so the pointer reaches it by hitting the edge and stays on it while it
    /// peeks, and draws everything this far down instead.
    pub fn island_flush(&self) -> bool {
        (self.panel_mode() && !self.config.position.anchor.is_bottom())
            || (self.island_dodge_enabled() && self.island_dodge.covered && !self.island_held())
    }

    pub fn island_lift(&self) -> f32 {
        if self.panel_mode() && !self.config.position.anchor.is_bottom() {
            self.panel_pill_y()
        } else if self.island_dodge_enabled() && self.island_dodge.covered && !self.island_held() {
            self.config.position.offset_y.max(0) as f32
        } else {
            0.0
        }
    }

    fn side_lift(&self, covered: bool) -> i32 {
        if self.panel_mode() {
            self.panel_pill_y().round() as i32
        } else if covered && self.dodge_enabled() {
            self.config.position.offset_y.max(0)
        } else {
            0
        }
    }

    /// The status or workspace pill is mid tuck/peek.
    pub fn side_pills_animating(&self) -> bool {
        self.status_dodge.is_animating()
            || self.workspace_dodge.is_animating()
            || !self.menu_anim.is_settled()
            || !self.panel_merge.is_settled()
    }

    /// Starts the tray menu's entrance animation.
    pub fn animate_menu_in(&mut self) {
        self.menu_anim.snap(0.0);
        self.menu_anim.set_target(100.0, self.theme.reduced_motion);
    }

    /// Pointer over the island's line (or the pill itself), counted from the screen edge.
    fn island_dodge_zone(&self, x: f32, y: f32) -> bool {
        let pill = self.current_pill();
        x >= pill.x - 12.0 && x <= pill.x + pill.width + 12.0 && y <= pill.y + pill.height + 6.0
    }

    pub fn is_animating(&self) -> bool {
        !self.width_spring.is_settled()
            || !self.height_spring.is_settled()
            || !self.radius_spring.is_settled()
            || !self.opacity_spring.is_settled()
            || !self.tab_anim.is_settled()
            || self.close_fade_since.is_some()
            || !self.panel_merge.is_settled()
            || self.power_hold.is_some()
    }

    /// How far the held power button is, 0.0 → 1.0.
    pub fn power_hold_progress(&self, op: SessionOp) -> f32 {
        match self.power_hold {
            Some((held, since)) if held == op => {
                self.last_now.duration_since(since).as_secs_f32() / POWER_HOLD.as_secs_f32()
            }
            _ => 0.0,
        }
    }

    /// Ends the session, or asks for what `op` is.
    fn run_session_op(&mut self, op: SessionOp) {
        self.power_off_at = None;
        self.power_hold = None;
        self.pending_controls.push(ControlAction::Session(op));
        self.mode = IslandMode::Idle;
        self.sync_mode_and_targets();
    }

    /// The button the arrow keys are on.
    fn key_target(&self) -> Option<&HitTarget> {
        let (x, y) = self.key_nav?;
        self.hit_targets.iter().find(|t| t.contains(x, y))
    }

    fn leave_keys(&mut self) {
        if self.key_nav.take().is_some() {
            self.pointer_pos = None;
        }
    }

    /// Moves to the nearest button in that direction. Works on what is drawn, so every
    /// page gets it for free. Not the header: Tab is for that, and a stray Enter must
    /// not start recording.
    fn navigate(&mut self, dx: i32, dy: i32, now: Instant) -> bool {
        let centers: Vec<(f32, f32)> = self
            .hit_targets
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                !matches!(
                    t.action,
                    HitAction::SelectTab(_) | HitAction::Slider(_) | HitAction::RecordingToggle
                )
            })
            .map(|(i, t)| (i, (t.x + t.width * 0.5, t.y + t.height * 0.5)))
            // Covered in the middle by another button: a click there would be that one's.
            .filter(|(i, (x, y))| {
                self.hit_targets.iter().position(|t| t.contains(*x, *y)) == Some(*i)
            })
            .map(|(_, c)| c)
            .collect();
        let next = match self.key_nav {
            None => centers
                .iter()
                .copied()
                .min_by(|a, b| (a.0 + a.1 * 2.0).total_cmp(&(b.0 + b.1 * 2.0))),
            Some((x, y)) => {
                let (dx, dy) = (dx as f32, dy as f32);
                let cost = |c: &(f32, f32)| {
                    let (vx, vy) = (c.0 - x, c.1 - y);
                    let along = vx * dx + vy * dy;
                    let across = (vx * dy).abs() + (vy * dx).abs();
                    (along > 2.0).then_some(along + across * 2.5)
                };
                centers
                    .iter()
                    .filter_map(|c| Some((cost(c)?, *c)))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, c)| c)
            }
        };
        let Some(at) = next else {
            return dy != 0 && self.apply(IslandCommand::Scroll(dy as f32), now);
        };
        self.task_input_focused = false;
        self.clip_cursor = None;
        self.key_nav = Some(at);
        self.pointer_pos = Some(at);
        true
    }

    /// Progress of the last tab switch, 0.0 → 1.0.
    pub fn tab_progress(&self) -> f32 {
        (self.tab_anim.value / 100.0).clamp(0.0, 1.0)
    }

    fn hover_signature(&self, x: f32, y: f32) -> (Option<usize>, Option<usize>) {
        let hit = self.hit_targets.iter().position(|t| t.contains(x, y));
        let card = self
            .hover_cards
            .iter()
            .position(|&(cx, cy, cw, ch)| x >= cx && x <= cx + cw && y >= cy && y <= cy + ch);
        (hit, card)
    }

    /// Computes the exact optimal duration until the next maintenance event
    /// (breathing pulse, transient expiry, hover-expand dwell, Pomodoro 1Hz, or clock tick).
    pub fn next_maintenance_delay(&self, now: Instant) -> Duration {
        if self.has_ambient_pulse() {
            // ~20 Hz breathing pulse for charging / live mic / recording orbs
            return Duration::from_millis(50);
        }

        let local = crate::clock::now();
        let subsec_ms = u64::from(local.timestamp_subsec_millis()).min(999);

        // Both Idle and Expanded headers render HH:MM (minute precision); Pomodoro and live
        // recording schedule their own 1Hz / pulse wakeups below.
        let secs_left = u64::from(60u32.saturating_sub(local.second().min(59)));
        let ms = secs_left.saturating_mul(1000).saturating_sub(subsec_ms) + 25;
        let mut next = Duration::from_millis(ms.clamp(50, 60_050));

        if let Some((_, expires_at)) = &self.transient {
            let rem = expires_at
                .saturating_duration_since(now)
                .saturating_add(Duration::from_millis(5));
            next = next.min(rem.max(Duration::from_millis(16)));
        }

        if let Some(until) = self.clear_confirm_until {
            let rem = until
                .saturating_duration_since(now)
                .saturating_add(Duration::from_millis(5));
            next = next.min(rem.max(Duration::from_millis(16)));
        }

        if self.config.general.expand_on_hover
            && self.hovered
            && self.mode != IslandMode::Expanded
            && !self.notification_hovered()
            && !self.permission_visible()
            && let Some(since) = self.hover_since
        {
            let target = since + Duration::from_millis(self.config.general.hover_expand_ms);
            let rem = target
                .saturating_duration_since(now)
                .saturating_add(Duration::from_millis(5));
            next = next.min(rem.max(Duration::from_millis(16)));
        }

        for deadline in [
            self.island_dodge.deadline(),
            self.status_dodge.deadline(),
            self.workspace_dodge.deadline(),
        ]
        .into_iter()
        .flatten()
        {
            let rem = deadline
                .saturating_duration_since(now)
                .saturating_add(Duration::from_millis(5));
            next = next.min(rem.max(Duration::from_millis(16)));
        }

        if self.pomodoro.running {
            let target = self.last_second_tick + Duration::from_secs(1);
            let rem = target
                .saturating_duration_since(now)
                .saturating_add(Duration::from_millis(5));
            next = next.min(rem.max(Duration::from_millis(16)));
        }

        next
    }

    /// Recomputes target `(width, height, radius, visibility_opacity)` from priority rules.
    pub fn target_metrics(&self) -> (f32, f32, f32, f32) {
        if self.fullscreen_hidden && self.config.general.hide_on_fullscreen {
            return (120.0, 8.0, 4.0, 0.0);
        }
        if self.close_fade_since.is_some() {
            // Hold the open size while the content fades out.
            return (600.0, 216.0, self.theme.expanded_radius, 1.0);
        }
        if self.island_tucked() {
            return (
                crate::dodge::SLIVER_W * 1.5,
                crate::dodge::SLIVER_H,
                crate::dodge::SLIVER_H * 0.5,
                1.0,
            );
        }

        match self.mode {
            // Exact zickrian/isle EXPANDED_WIDTH=600, HEADER(46) + PAGE(150) + BOTTOM(20) = 216, RADIUS=32
            IslandMode::Expanded => (600.0, 216.0, self.theme.expanded_radius, 1.0),
            // Exact zickrian/isle Peek alerts: HEIGHT = 32 + 2*9 = 50, full pill radius = 25
            IslandMode::Transient => match self.transient.as_ref().map(|(e, _)| e) {
                Some(TransientEvent::Notification { .. }) => {
                    let buttons = self.transient_buttons();
                    let extra = self.alert_body_lines().len().saturating_sub(1) as f32;
                    let row = if buttons.is_empty() && self.reply.is_none() {
                        0.0
                    } else {
                        36.0
                    };
                    // Wide enough for its buttons (about 7.2 px per character).
                    let w = buttons
                        .iter()
                        .map(|b| b.label.chars().count() as f32 * 7.2 + 28.0)
                        .sum::<f32>()
                        + 16.0;
                    let h = 52.0 + extra * ALERT_LINE_H + row;
                    (w.clamp(340.0, 560.0), h, 26.0, 1.0)
                }
                Some(TransientEvent::Permission) => {
                    let lines = self.permission_lines().len().min(PERMISSION_LINES) as f32;
                    let h = 52.0 + lines * ALERT_LINE_H + 40.0;
                    (PERMISSION_W, h, 26.0, 1.0)
                }
                Some(TransientEvent::Battery { .. }) => (286.0, 50.0, 25.0, 1.0),
                Some(TransientEvent::MicMute { .. }) => (258.0, 50.0, 25.0, 1.0),
                _ => (272.0, 50.0, 25.0, 1.0),
            },
            IslandMode::Compact => {
                let hover_bump = if self.hovered { 6.0 } else { 0.0 };
                let charging_bump = if self.is_charging() { 14.0 } else { 0.0 };
                let rec_bump = if let Some(rec) = &self.recording_active {
                    let mic_slot = if self.mic_active.is_some() || rec.backend == "OBS" {
                        20.0
                    } else {
                        0.0
                    };
                    (if rec.can_pause { 44.0 } else { 22.0 }) + mic_slot
                } else {
                    0.0
                };
                let call_bump = if rec_bump + self.jobs.len() as f32 == 0.0 && self.call.is_some() {
                    26.0 + if self.screen_shared() { 18.0 } else { 0.0 }
                } else {
                    0.0
                };
                let jobs_bump = if self.recording_active.is_none() && !self.jobs.is_empty() {
                    56.0
                } else {
                    0.0
                };
                (
                    204.0 + hover_bump + charging_bump + rec_bump + jobs_bump + call_bump,
                    28.0,
                    14.0,
                    1.0,
                )
            }
            IslandMode::Idle => {
                if self.config.general.idle_mode == IdleMode::Autohide && !self.hovered {
                    (120.0, 6.0, 3.0, 0.0)
                } else {
                    let hover_bump = if self.hovered { 6.0 } else { 0.0 };
                    let charging_bump = if self.is_charging() { 14.0 } else { 0.0 };
                    (148.0 + hover_bump + charging_bump, 28.0, 14.0, 1.0)
                }
            }
        }
    }

    /// The pointer rests on a notification alert.
    fn notification_hovered(&self) -> bool {
        self.hovered
            && self.mode == IslandMode::Transient
            && matches!(
                self.transient,
                Some((TransientEvent::Notification { .. }, _))
            )
    }

    /// Record behind the current alert, unless it is a folded summary.
    fn transient_record(&self) -> Option<&NotificationRecord> {
        let Some((
            TransientEvent::Notification {
                record_id: Some(id),
                ..
            },
            _,
        )) = &self.transient
        else {
            return None;
        };
        self.recent_notifications.iter().find(|n| n.id == *id)
    }

    /// Record id of the reply being written on the current alert.
    fn replying(&self) -> Option<i64> {
        let id = self.reply.as_ref()?.0;
        (self.transient_record()?.id == id).then_some(id)
    }

    /// Record behind the current alert, for its icon and picture.
    pub fn alert_record(&self) -> Option<&NotificationRecord> {
        self.transient_record()
    }

    /// Body of the current notification alert: one line, or all of it while hovered.
    pub fn alert_body_lines(&self) -> Vec<String> {
        let Some((TransientEvent::Notification { app, body, .. }, _)) = &self.transient else {
            return Vec::new();
        };
        let text = if body.trim().is_empty() { app } else { body };
        let picture = self
            .transient_record()
            .is_some_and(|r| r.image != crate::tray::TrayIcon::None);
        let cols = if picture { 31 } else { 38 };
        let open = self.notification_hovered() || self.reply.is_some();
        wrap_words(text, cols, if open { ALERT_BODY_LINES } else { 1 })
    }

    /// The notification opened on its tab and all the lines of its text.
    pub fn open_notification(&self) -> Option<(&NotificationRecord, Vec<String>)> {
        let id = self.notif_open?;
        let record = self.recent_notifications.iter().find(|n| n.id == id)?;
        Some((record, wrap_words(&record.body, OPEN_COLS, usize::MAX)))
    }

    /// Furthest scroll position of the Notifications tab.
    fn notif_scroll_max(&self) -> usize {
        match self.open_notification() {
            Some((_, lines)) => lines.len().saturating_sub(OPEN_LINES),
            None => self
                .recent_notifications
                .len()
                .saturating_sub(NOTIFICATION_PAGE_ROWS),
        }
    }

    /// Puts `id` on the alert, urgent ones without a deadline.
    fn raise_alert(&mut self, id: i64) {
        let Some(r) = self.recent_notifications.iter().find(|n| n.id == id) else {
            return;
        };
        let ttl = if r.urgent {
            NOTIFICATION_URGENT
        } else {
            r.timeout.unwrap_or(NOTIFICATION_PEEK)
        };
        let event = TransientEvent::Notification {
            app: r.app.clone(),
            summary: r.summary.clone(),
            body: r.body.clone(),
            record_id: Some(id),
        };
        self.transient = Some((event, self.last_now + ttl));
        // A new alert under a resting pointer pauses afresh.
        self.transient_paused = None;
        self.mode = IslandMode::Transient;
    }

    fn permission_visible(&self) -> bool {
        matches!(self.transient, Some((TransientEvent::Permission, _)))
    }

    /// All the lines of the permission on screen.
    pub fn permission_lines(&self) -> Vec<String> {
        self.permissions
            .front()
            .map(|p| wrap_literal(&p.detail, PERMISSION_COLS))
            .unwrap_or_default()
    }

    /// The permission can be granted: its whole text exists and has been scrolled to the end.
    pub fn permission_allowable(&self) -> bool {
        self.permissions.front().is_some_and(|p| p.complete)
            && self.permission_scroll + PERMISSION_LINES >= self.permission_lines().len()
    }

    /// Takes a permission off the queue and the screen.
    fn drop_permission(&mut self, id: u64) -> bool {
        let before = self.permissions.len();
        let front = self.permissions.front().is_some_and(|p| p.id == id);
        self.permissions.retain(|p| p.id != id);
        if front && self.permission_visible() {
            self.transient = None;
            if self.mode == IslandMode::Transient {
                self.mode = IslandMode::Idle;
            }
        }
        self.sync_mode_and_targets();
        self.permissions.len() != before
    }

    /// Brings back what an OSD or another alert covered: the reply being written, then
    /// the permission an agent waits for, then urgent notifications nobody handled.
    fn raise_waiting(&mut self) {
        if self.transient.is_some()
            || self.mode == IslandMode::Expanded
            || (self.fullscreen_hidden && self.config.general.hide_on_fullscreen)
        {
            return;
        }
        let known = &self.recent_notifications;
        self.urgent.retain(|id| known.iter().any(|n| n.id == *id));
        let reply = self.reply.as_ref().map(|(id, _)| *id);
        if reply.is_none() && !self.permissions.is_empty() {
            self.transient = Some((
                TransientEvent::Permission,
                self.last_now + NOTIFICATION_URGENT,
            ));
            self.transient_paused = None;
            self.permission_shown_at = Some(self.last_now);
            self.permission_scroll = 0;
            self.mode = IslandMode::Transient;
            return;
        }
        if let Some(id) = reply.or(self.urgent.last().copied()) {
            self.raise_alert(id);
        }
    }

    /// Removes the alert of `id`, if it is the one on screen.
    fn drop_alert(&mut self, id: i64) {
        self.urgent.retain(|u| *u != id);
        if self.reply.as_ref().is_some_and(|(r, _)| *r == id) {
            self.reply = None;
        }
        if self.transient_record().is_some_and(|r| r.id == id) {
            self.transient = None;
        }
    }

    /// Counts and alerts a notification that just arrived (or came back with news).
    fn alert_notification(&mut self, id: i64, now: Instant) -> bool {
        let Some(r) = self.recent_notifications.iter().find(|n| n.id == id) else {
            return false;
        };
        let (app, summary, urgent) = (r.app.clone(), r.summary.clone(), r.urgent);
        if self.mode == IslandMode::Expanded {
            if self.active_tab == ExpandedTab::Notifications {
                self.notif_scroll = 0;
                return true;
            }
            self.unread_notifications = (self.unread_notifications + 1).min(9);
            if urgent {
                self.urgent.push(id);
            }
            return true;
        }
        self.unread_notifications = (self.unread_notifications + 1).min(9);
        if self.quiet() && !urgent {
            self.queued_in_meeting += u32::from(!self.dnd);
            return false;
        }
        if urgent {
            self.urgent.retain(|u| *u != id);
            self.urgent.push(id);
        }
        if self.fullscreen_hidden && self.config.general.hide_on_fullscreen {
            self.queued_while_hidden += u32::from(!urgent);
            return false;
        }
        // Do not cover what is being written or decided; the history has it.
        if self.reply.is_some() || self.permission_visible() {
            return true;
        }
        if urgent {
            self.raise_alert(id);
            self.sync_mode_and_targets();
            return true;
        }
        let in_burst = self.burst_until.is_some_and(|until| now < until)
            && matches!(
                self.transient,
                Some((TransientEvent::Notification { .. }, _))
            );
        self.burst_count = if in_burst { self.burst_count + 1 } else { 1 };
        self.burst_until = Some(now + NOTIFICATION_BURST_WINDOW);
        if self.burst_count >= 3 {
            let event = TransientEvent::Notification {
                app: "Notificaciones".to_string(),
                summary: format!("{} nuevas", self.burst_count),
                body: if summary.is_empty() {
                    app
                } else {
                    format!("{app} · {summary}")
                },
                record_id: None,
            };
            self.transient = Some((event, now + NOTIFICATION_PEEK));
            self.transient_paused = None;
            self.mode = IslandMode::Transient;
        } else {
            self.raise_alert(id);
        }
        self.sync_mode_and_targets();
        true
    }

    /// Opens the Notifications tab, on one notification's full text if given.
    fn open_notifications(&mut self, id: Option<i64>, now: Instant) {
        self.apply(IslandCommand::SelectTab(ExpandedTab::Notifications), now);
        self.notif_open = id;
        self.notif_scroll = 0;
        self.unread_notifications = 0;
        self.urgent.clear();
        self.mode = IslandMode::Expanded;
        self.sync_mode_and_targets();
    }

    /// Buttons of the alert under the pointer (none when not hovered or folded).
    pub fn transient_buttons(&self) -> Vec<NotifButton> {
        if self.replying().is_some() {
            return Vec::new();
        }
        self.transient_record()
            .filter(|r| r.call || self.notification_hovered())
            .map(|r| self.buttons_of(r))
            .unwrap_or_default()
    }

    /// Buttons of a notification: its own, or the times to put it off once asked.
    pub fn buttons_of(&self, record: &NotificationRecord) -> Vec<NotifButton> {
        if self.snoozing == Some(record.id) {
            return snooze_buttons(record.id).collect();
        }
        notification_buttons(record, |p| std::path::Path::new(p).exists())
    }

    /// Takes down the alert of a reminder that was just handled in the list.
    fn drop_reminder_alert(&mut self, task: i64) {
        let rang = self.recent_notifications.iter();
        let ids: Vec<i64> = rang
            .filter(|n| n.task == Some(task))
            .map(|n| n.id)
            .collect();
        for id in ids {
            self.drop_alert(id);
        }
    }

    /// Saves what was written; false if it was empty.
    fn add_reminder(&mut self, text: &str, toast: bool, now: Instant) -> bool {
        let at = crate::clock::now().naive_local();
        let reminder = Reminder::parse(text.trim(), at);
        if reminder.title.is_empty() {
            return false;
        }
        if toast {
            let when = reminder
                .due
                .map(|due| when_label(due, reminder.repeat, at))
                .unwrap_or_else(|| "Guardado".to_string());
            self.transient = Some((
                TransientEvent::Info {
                    title: when,
                    failed: false,
                    subtitle: reminder.title.clone(),
                },
                now + Duration::from_millis(2400),
            ));
            self.transient_paused = None;
            self.mode = IslandMode::Transient;
            self.sync_mode_and_targets();
        }
        self.pending_task_mutations
            .push(TaskMutation::Add(reminder));
        true
    }

    /// Back to the first card, after what is listed changed.
    fn restart_clips(&mut self) {
        self.clip_scroll = 0;
        self.clip_cursor = None;
        self.clip_qr = None;
    }

    /// Clipboard items that match the filter and the search.
    pub fn visible_clips(&self) -> Vec<&ClipboardEntry> {
        let query = fold(self.clip_query.trim());
        self.clipboard_items
            .iter()
            .filter(|e| match self.clipboard_filter {
                ClipboardFilter::All => true,
                ClipboardFilter::Pinned => e.pinned,
                ClipboardFilter::Shelf => false,
                ClipboardFilter::Text => e.kind == ClipboardKind::Text,
                ClipboardFilter::Image => e.kind == ClipboardKind::Image,
                ClipboardFilter::Files => e.kind == ClipboardKind::Files,
            })
            .filter(|e| query.split_whitespace().all(|word| e.search.contains(word)))
            .collect()
    }

    /// Files that match the search, with their index in `files`.
    pub fn visible_files(&self) -> Vec<(usize, &FileCard)> {
        let query = fold(self.clip_query.trim());
        self.files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                let name = fold(&f.name);
                query.split_whitespace().all(|word| name.contains(word))
            })
            .collect()
    }

    /// Cards in the clipboard tab, whichever view it shows.
    fn card_count(&self) -> usize {
        match self.clipboard_filter {
            ClipboardFilter::Shelf => self.visible_files().len(),
            _ => self.visible_clips().len(),
        }
    }

    /// Files a press on `action` would take along.
    fn files_of(&self, action: HitAction) -> Vec<String> {
        self.files
            .iter()
            .enumerate()
            .filter(|(i, f)| match action {
                HitAction::File(at, _) => at == *i,
                _ => f.tray,
            })
            .map(|(_, f)| f.url.clone())
            .collect()
    }

    fn show_files(&mut self, now: Instant) {
        self.apply(IslandCommand::SelectTab(ExpandedTab::Clipboard), now);
        self.mode = IslandMode::Expanded;
        self.clip_query.clear();
        self.restart_clips();
        self.clipboard_filter = ClipboardFilter::Shelf;
        self.pending_files_list = true;
        self.sync_mode_and_targets();
    }

    fn on_clips(&self) -> bool {
        self.mode == IslandMode::Expanded && self.active_tab == ExpandedTab::Clipboard
    }

    /// A reminder rings again: its earlier alert and history card go.
    pub fn forget_reminder(&mut self, task: i64, now: Instant) {
        let rang = self.recent_notifications.iter();
        let ids: Vec<i64> = rang
            .filter(|n| n.task == Some(task))
            .map(|n| n.id)
            .collect();
        for id in ids {
            self.handle_hit_action(HitAction::DismissNotification(id), now);
        }
    }

    pub fn set_tasks(&mut self, tasks: Vec<TaskItem>) {
        self.task_scroll = self.task_scroll.min(tasks.len().saturating_sub(TASK_ROWS));
        self.tasks = tasks;
    }

    /// When the reminder being written would ring.
    pub fn task_input_when(&self) -> Option<String> {
        let now = crate::clock::now().naive_local();
        let reminder = Reminder::parse(&self.task_input, now);
        reminder
            .due
            .map(|due| when_label(due, reminder.repeat, now))
    }

    /// Freezes a notification alert's countdown while hovered and resumes it, with at
    /// least `NOTIFICATION_HOVER_GRACE`, once the pointer leaves.
    fn sync_notification_pause(&mut self) {
        let now = self.last_now;
        let hovered = self.notification_hovered() || self.replying().is_some();
        let Some((_, expires_at)) = &mut self.transient else {
            self.transient_paused = None;
            return;
        };
        match (hovered, self.transient_paused) {
            (true, None) => {
                self.transient_paused = Some(expires_at.saturating_duration_since(now));
                *expires_at = now + NOTIFICATION_URGENT;
            }
            (false, Some(left)) => {
                *expires_at = now + left.max(NOTIFICATION_HOVER_GRACE);
                self.transient_paused = None;
            }
            _ => {}
        }
    }

    /// The user acted on the alert or a card: close the alert and the island.
    fn close_after_notification_action(&mut self, id: i64) {
        self.drop_alert(id);
        self.transient = None;
        self.task_input_focused = false;
        self.mode = IslandMode::Idle;
        self.sync_mode_and_targets();
    }

    /// Visible rows in the Networks subview (one less while the password bar is open).
    pub fn network_visible_rows(&self) -> usize {
        if self.network_password.is_some() {
            NETWORK_ROWS.saturating_sub(1)
        } else {
            NETWORK_ROWS
        }
    }

    fn network_total_rows(&self) -> usize {
        usize::from(self.network_list.wired.is_some()) + self.network_list.wifi.len()
    }

    fn clamp_network_scroll(&mut self) {
        let max = self
            .network_total_rows()
            .saturating_sub(self.network_visible_rows());
        self.network_scroll = self.network_scroll.min(max);
    }

    fn open_network_view(&mut self) {
        self.power_menu = false;
        self.close_bluetooth_view();
        self.network_scroll = 0;
        self.network_password = None;
        self.network_error = None;
        if let Some(net) = &self.network {
            self.network_list.wifi_enabled = net.wifi_enabled;
        }
        if !self.network_view {
            self.network_view = true;
            self.pending_controls
                .push(ControlAction::NetworkWatch(true));
        }
    }

    fn close_network_view(&mut self) -> bool {
        self.network_password = None;
        self.network_error = None;
        self.network_scroll = 0;
        if std::mem::take(&mut self.network_view) {
            self.pending_controls
                .push(ControlAction::NetworkWatch(false));
            true
        } else {
            false
        }
    }

    fn open_bluetooth_view(&mut self) {
        self.power_menu = false;
        self.close_network_view();
        self.bluetooth_scroll = 0;
        self.bluetooth_error = None;
        if let Some(bt) = &self.bluetooth {
            self.bluetooth_list.available = true;
            self.bluetooth_list.powered = bt.powered;
        }
        if !self.bluetooth_view {
            self.bluetooth_view = true;
            self.pending_controls
                .push(ControlAction::BluetoothWatch(true));
        }
    }

    fn close_bluetooth_view(&mut self) -> bool {
        self.bluetooth_error = None;
        self.bluetooth_scroll = 0;
        if std::mem::take(&mut self.bluetooth_view) {
            self.pending_controls
                .push(ControlAction::BluetoothWatch(false));
            true
        } else {
            false
        }
    }

    fn submit_wifi_password(&mut self) -> bool {
        let Some(prompt) = &self.network_password else {
            return false;
        };
        if prompt.input.is_empty() {
            return false;
        }
        if prompt.security == WifiSecurity::Psk && prompt.input.chars().count() < 8 {
            self.network_error = Some("Mínimo 8 caracteres".into());
            return true;
        }
        let prompt = self.network_password.take().expect("checked");
        self.network_error = None;
        if let Some(row) = self
            .network_list
            .wifi
            .iter_mut()
            .find(|w| w.ssid == prompt.ssid)
        {
            row.state = WifiState::Connecting;
        }
        self.pending_controls.push(ControlAction::WifiConnect {
            ssid: prompt.ssid,
            ap_path: prompt.ap_path,
            connection_path: None,
            security: prompt.security,
            password: Some(prompt.input),
        });
        self.clamp_network_scroll();
        true
    }

    fn sync_mode_and_targets(&mut self) {
        self.raise_waiting();
        if self.mode != IslandMode::Expanded {
            self.quick_add = false;
            self.clip_query.clear();
            self.clipboard_filter = ClipboardFilter::All;
            self.restart_clips();
            self.notif_open = None;
            self.power_menu = false;
            self.power_hold = None;
            self.close_network_view();
            self.close_bluetooth_view();
            self.leave_keys();
        }
        self.sync_notification_pause();
        if self.mode != IslandMode::Expanded {
            if self.transient.is_some() {
                self.mode = IslandMode::Transient;
            } else if self.has_activity() {
                self.mode = IslandMode::Compact;
            } else {
                self.mode = IslandMode::Idle;
            }
        }

        let reduced = self.theme.reduced_motion;
        if self.mode == IslandMode::Expanded {
            self.close_fade = 0.0;
            self.close_fade_since = None;
        } else if self.shown_mode == IslandMode::Expanded && !reduced {
            self.close_fade = 1.0;
            self.close_fade_since = Some(self.last_now);
        }
        self.shown_mode = self.mode;

        self.island_tucked_applied = self.island_tucked();
        let (w, h, r, op) = self.target_metrics();
        self.width_spring.set_target(w, reduced);
        self.height_spring.set_target(h, reduced);
        self.radius_spring.set_target(r, reduced);
        self.opacity_spring.set_target(op, reduced);
    }

    pub fn apply(&mut self, cmd: IslandCommand, now: Instant) -> bool {
        self.last_now = now;
        match cmd {
            IslandCommand::PointerEnter(x, y) => {
                self.pointer_pos = Some((x, y));
                let sig = self.hover_signature(x, y);
                let sig_changed = sig != self.last_hover_sig;
                self.last_hover_sig = sig;
                let zone = self.island_dodge_zone(x, y);
                self.island_dodge.set_hovered(zone, now);
                let pill = self.current_pill();
                let inside = pill.contains(x, y)
                    || (self.island_tucked() && zone)
                    || (self.config.general.idle_mode == IdleMode::Autohide && y <= 8.0);
                if inside && !self.hovered {
                    self.hovered = true;
                    self.hover_since = Some(now);
                    self.sync_mode_and_targets();
                    return true;
                }
                sig_changed
            }
            IslandCommand::PointerMove(x, y) => {
                self.key_nav = None;
                self.pointer_pos = Some((x, y));
                if let Some((op, _)) = self.power_hold {
                    let on = |t: &HitTarget| t.contains(x, y) && t.action == HitAction::Session(op);
                    if !self.hit_targets.iter().any(on) {
                        self.power_hold = None;
                        return true;
                    }
                }
                if let Some((action, px, py)) = self.file_press {
                    if (x - px).hypot(y - py) < DRAG_START {
                        return false;
                    }
                    self.file_press = None;
                    self.pending_drag = Some(self.files_of(action));
                    // Out of the way of where it is going.
                    self.mode = IslandMode::Idle;
                    self.sync_mode_and_targets();
                    return true;
                }
                if let Some((slider, track_x, track_w)) = self.slider_drag {
                    self.set_slider(slider, slider_percent(x, track_x, track_w));
                    return true;
                }
                let sig = self.hover_signature(x, y);
                let sig_changed = sig != self.last_hover_sig;
                self.last_hover_sig = sig;
                let zone = self.island_dodge_zone(x, y);
                self.island_dodge.set_hovered(zone, now);
                let pill = self.current_pill();
                let inside = pill.contains(x, y)
                    || (self.island_tucked() && zone)
                    || (self.config.general.idle_mode == IdleMode::Autohide && y <= 8.0);
                if inside != self.hovered {
                    self.hovered = inside;
                    self.hover_since = if inside { Some(now) } else { None };
                    self.sync_mode_and_targets();
                    return true;
                }
                sig_changed
            }
            IslandCommand::PointerLeave => {
                self.pointer_pos = self.key_nav;
                self.power_hold = None;
                let had_sig = self.last_hover_sig != (None, None);
                self.last_hover_sig = (None, None);
                let changed = self.hovered;
                self.hovered = false;
                self.island_dodge.set_hovered(false, now);
                self.hover_since = None;
                self.snoozing = None;
                if changed {
                    self.sync_mode_and_targets();
                }
                changed || had_sig
            }
            IslandCommand::LeftClick(x, y) => {
                let pill = self.current_pill();
                if self.mode == IslandMode::Expanded {
                    if !pill.contains(x, y) {
                        self.task_input_focused = false;
                        self.mode = IslandMode::Idle;
                        self.sync_mode_and_targets();
                        return true;
                    }
                    if let Some(target) =
                        self.hit_targets.iter().find(|t| t.contains(x, y)).copied()
                    {
                        if let HitAction::Slider(slider) = target.action {
                            self.slider_drag = Some((slider, target.x, target.width));
                            self.set_slider(slider, slider_percent(x, target.x, target.width));
                            return true;
                        }
                        if matches!(
                            target.action,
                            HitAction::File(_, FileCardOp::Open) | HitAction::TrayAll
                        ) {
                            self.file_press = Some((target.action, x, y));
                            return false;
                        }
                        if let HitAction::Session(op @ (SessionOp::Restart | SessionOp::PowerOff)) =
                            target.action
                        {
                            if self.power_hold.is_none() {
                                self.power_hold = Some((op, now));
                            }
                            return true;
                        }
                        return self.handle_hit_action(target.action, now);
                    }
                    if self.task_input_focused {
                        self.task_input_focused = false;
                        return true;
                    }
                    return false;
                } else if pill.contains(x, y) {
                    // Allow direct 1-click buttons on Compact pill (e.g. Recording Stop/Pause) without expanding!
                    if matches!(self.mode, IslandMode::Compact | IslandMode::Transient)
                        && let Some(action) = self
                            .hit_targets
                            .iter()
                            .find(|t| t.contains(x, y))
                            .map(|t| t.action)
                    {
                        return self.handle_hit_action(action, now);
                    }
                    if self.mode == IslandMode::Transient
                        && let Some((TransientEvent::Notification { record_id, .. }, _)) =
                            &self.transient
                    {
                        match *record_id {
                            // Writing a reply: a stray click must not throw it away.
                            Some(_) if self.replying().is_some() => return false,
                            Some(id) => {
                                return self
                                    .handle_hit_action(HitAction::FocusNotification(id), now);
                            }
                            // "N nuevas".
                            None => {
                                self.transient = None;
                                self.open_notifications(None, now);
                                return true;
                            }
                        }
                    }
                    if self.permission_visible()
                        && let Some(id) = self.permissions.front().map(|p| p.id)
                    {
                        let go = HitAction::Permission(id, PermissionAnswer::Terminal);
                        return self.handle_hit_action(go, now);
                    }
                    self.mode = IslandMode::Expanded;
                    self.start_on_call();
                    self.unread_notifications = 0;
                    if self.active_tab == ExpandedTab::Usage && self.config.modules.usage {
                        self.pending_agy_refresh = Some(false);
                    }
                    self.sync_mode_and_targets();
                    return true;
                }
                false
            }
            IslandCommand::RightClick(x, y) => {
                let power = |t: &HitTarget| {
                    t.contains(x, y)
                        && matches!(
                            t.action,
                            HitAction::PowerMenu | HitAction::Session(SessionOp::PowerOff)
                        )
                };
                if self.mode == IslandMode::Expanded && self.hit_targets.iter().any(power) {
                    self.power_off_at = next_power_off(self.power_off_at, crate::clock::now());
                    self.power_menu = false;
                    return true;
                }
                let tile = self
                    .hit_targets
                    .iter()
                    .find(|t| t.contains(x, y))
                    .and_then(|t| match t.action {
                        HitAction::ControlTile(tile) => Some(tile),
                        HitAction::OpenNetworks => Some(ControlTile::Wifi),
                        HitAction::OpenBluetooth => Some(ControlTile::Bluetooth),
                        _ => None,
                    });
                if self.mode == IslandMode::Expanded
                    && let Some(module) = tile.map(ControlTile::settings_module)
                {
                    self.pending_controls
                        .push(ControlAction::OpenSettings(module));
                    self.mode = IslandMode::Idle;
                    self.sync_mode_and_targets();
                    return true;
                }
                false
            }
            IslandCommand::Escape => {
                if self.reply.take().is_some() {
                    self.sync_mode_and_targets();
                    return true;
                }
                if self.task_input_focused && !self.quick_add {
                    self.task_input_focused = false;
                    return true;
                }
                self.task_input_focused = false;
                if std::mem::take(&mut self.power_menu) && self.mode == IslandMode::Expanded {
                    return true;
                }
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.network_password.take().is_some()
                {
                    self.network_error = None;
                    self.clamp_network_scroll();
                    return true;
                }
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.close_network_view()
                {
                    self.leave_keys();
                    return true;
                }
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.close_bluetooth_view()
                {
                    self.leave_keys();
                    return true;
                }
                if self.on_clips() && self.clip_qr.take().is_some() {
                    return true;
                }
                if self.on_clips() && !self.clip_query.is_empty() {
                    self.clip_query.clear();
                    self.restart_clips();
                    return true;
                }
                if self.mode == IslandMode::Expanded {
                    self.mode = IslandMode::Idle;
                    self.sync_mode_and_targets();
                    true
                } else {
                    false
                }
            }
            IslandCommand::Collapse => {
                let mut changed = self.reply.take().is_some();
                changed |= std::mem::take(&mut self.task_input_focused);
                changed |= std::mem::take(&mut self.power_menu);
                changed |= self.close_network_view();
                changed |= self.close_bluetooth_view();
                if self.mode == IslandMode::Expanded {
                    self.mode = IslandMode::Idle;
                    changed = true;
                }
                if changed {
                    self.sync_mode_and_targets();
                }
                changed
            }
            IslandCommand::TextInput(text) => {
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.network_view
                    && let Some(prompt) = &mut self.network_password
                {
                    let room = MAX_WIFI_PASS_CHARS.saturating_sub(prompt.input.chars().count());
                    let typed: String = text
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(room)
                        .collect();
                    if !typed.is_empty() {
                        prompt.input.push_str(&typed);
                        self.network_error = None;
                        return true;
                    }
                    return false;
                }
                if let Some((_, reply)) = &mut self.reply {
                    let room = MAX_REPLY_CHARS.saturating_sub(reply.chars().count());
                    reply.extend(text.chars().filter(|c| !c.is_control()).take(room));
                    return true;
                }
                if self.on_clips() {
                    self.leave_keys();
                    let room = 60usize.saturating_sub(self.clip_query.chars().count());
                    let typed: String = text
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(room)
                        .collect();
                    if typed.trim().is_empty() && self.clip_query.is_empty() {
                        return false;
                    }
                    self.clip_query.push_str(&typed);
                    self.restart_clips();
                    return true;
                }
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Tasks
                    && self.task_input_focused
                {
                    let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
                    if !filtered.is_empty() && self.task_input.chars().count() < MAX_TASK_CHARS {
                        self.task_input.push_str(&filtered);
                        return true;
                    }
                }
                false
            }
            IslandCommand::Backspace => {
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.network_view
                    && let Some(prompt) = &mut self.network_password
                {
                    let changed = prompt.input.pop().is_some();
                    if changed {
                        self.network_error = None;
                    }
                    return changed;
                }
                if let Some((_, reply)) = &mut self.reply {
                    return reply.pop().is_some();
                }
                if self.on_clips() {
                    let changed = self.clip_query.pop().is_some();
                    self.restart_clips();
                    return changed;
                }
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Tasks
                    && self.task_input_focused
                    && !self.task_input.is_empty()
                {
                    self.task_input.pop();
                    return true;
                }
                false
            }
            IslandCommand::SubmitInput
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.network_view
                    && self.network_password.is_some() =>
            {
                self.submit_wifi_password()
            }
            IslandCommand::SubmitInput
                if self.mode == IslandMode::Expanded && self.key_target().is_some() =>
            {
                let (x, y) = self.key_nav.unwrap_or_default();
                self.apply(IslandCommand::LeftClick(x, y), now)
            }
            IslandCommand::SubmitInput => {
                if let Some((id, text)) = &self.reply {
                    let (id, text) = (*id, text.trim().to_string());
                    let Some(record) = self.recent_notifications.iter().find(|n| n.id == id) else {
                        return false;
                    };
                    let Some(server_id) = record.server_id.filter(|_| !text.is_empty()) else {
                        return false;
                    };
                    self.pending_notif_action = Some((
                        record.clone(),
                        PendingNotifAction::Reply { server_id, text },
                    ));
                    self.close_after_notification_action(id);
                    return true;
                }
                if self.on_clips() && self.clip_qr.is_none() {
                    let at = self.clip_cursor.unwrap_or(0);
                    if self.clipboard_filter == ClipboardFilter::Shelf {
                        let Some(i) = self.visible_files().get(at).map(|(i, _)| *i) else {
                            return false;
                        };
                        return self.handle_hit_action(HitAction::File(i, FileCardOp::Open), now);
                    }
                    let Some(id) = self.visible_clips().get(at).map(|e| e.index) else {
                        return false;
                    };
                    return self.handle_hit_action(HitAction::SelectClipboardItem(id), now);
                }
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Tasks
                    && self.task_input_focused
                {
                    let text = std::mem::take(&mut self.task_input);
                    if self.quick_add {
                        self.task_input_focused = false;
                        self.mode = IslandMode::Idle;
                        self.sync_mode_and_targets();
                        self.add_reminder(&text, true, now);
                        return true;
                    }
                    return self.add_reminder(&text, false, now);
                }
                false
            }
            IslandCommand::ToggleExpand => {
                self.task_input_focused = false;
                self.mode = if self.mode == IslandMode::Expanded {
                    IslandMode::Idle
                } else {
                    self.start_on_call();
                    IslandMode::Expanded
                };
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::StepTab(step) => {
                if self.mode != IslandMode::Expanded || self.network_password.is_some() {
                    return false;
                }
                let all = self.tabs();
                let at = all.iter().position(|t| *t == self.active_tab).unwrap_or(0) as i32;
                let next = (at + step).rem_euclid(all.len() as i32);
                self.apply(IslandCommand::SelectTab(all[next as usize]), now)
            }
            IslandCommand::Arrow(dx, dy) => {
                if self.mode != IslandMode::Expanded
                    || self.quick_add
                    || self.network_password.is_some()
                {
                    return false;
                }
                let cards = self.on_clips() && self.clip_qr.is_none() && self.key_nav.is_none();
                if cards && dy == 0 && self.card_count() > 0 {
                    return self.apply(IslandCommand::Move(dx), now);
                }
                self.navigate(dx, dy, now)
            }
            IslandCommand::DeleteFocused => {
                let on_card = self
                    .clip_cursor
                    .filter(|_| self.on_clips() && self.clipboard_filter != ClipboardFilter::Shelf);
                let card = on_card.and_then(|at| {
                    Some(HitAction::SelectClipboardItem(
                        self.visible_clips().get(at)?.index,
                    ))
                });
                let Some(action) = self.key_target().map(|t| t.action).or(card) else {
                    return false;
                };
                let action = match action {
                    HitAction::FocusNotification(id) => HitAction::DismissNotification(id),
                    HitAction::ToggleTask(id) => HitAction::DeleteTask(id),
                    HitAction::SelectClipboardItem(id) => HitAction::Clip(id, ClipOp::Delete),
                    HitAction::File(i, _) if self.files.get(i).is_some_and(|f| f.tray) => {
                        HitAction::File(i, FileCardOp::Release)
                    }
                    _ => return false,
                };
                self.handle_hit_action(action, now)
            }
            IslandCommand::UpdateGadgets(gadgets) => {
                let changed = self.gadgets != gadgets;
                self.gadgets = gadgets;
                changed && self.mode == IslandMode::Expanded
            }
            IslandCommand::SelectTab(tab) => {
                self.leave_keys();
                self.power_menu = false;
                self.quick_add = false;
                let was_open = self.notif_open.take().is_some()
                    | self.close_network_view()
                    | self.close_bluetooth_view();
                if self.active_tab != tab {
                    self.prev_tab = self.active_tab;
                    self.active_tab = tab;
                    self.tab_anim.snap(0.0);
                    self.tab_anim.set_target(100.0, self.theme.reduced_motion);
                    self.task_input_focused = false;
                    if tab == ExpandedTab::Notifications {
                        self.unread_notifications = 0;
                        self.queued_in_meeting = 0;
                    }
                    if tab == ExpandedTab::Usage && self.config.modules.usage {
                        self.pending_agy_refresh = Some(false);
                    }
                    true
                } else {
                    was_open
                }
            }
            IslandCommand::QuickAdd => {
                let open = self.mode == IslandMode::Expanded && self.task_input_focused;
                if open && self.active_tab == ExpandedTab::Tasks {
                    self.task_input_focused = false;
                    self.mode = IslandMode::Idle;
                } else {
                    self.apply(IslandCommand::SelectTab(ExpandedTab::Tasks), now);
                    self.mode = IslandMode::Expanded;
                    self.task_input_focused = true;
                    self.quick_add = true;
                }
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::AddReminder(text) => {
                // Open on something else: saved without covering it.
                let toast = self.mode != IslandMode::Expanded
                    && self.reply.is_none()
                    && !self.permission_visible();
                self.add_reminder(&text, toast, now)
            }
            IslandCommand::OpenTab(tab) => {
                self.task_input_focused = false;
                self.quick_add = false;
                if self.mode == IslandMode::Expanded && self.active_tab == tab {
                    self.mode = IslandMode::Idle;
                } else {
                    self.apply(IslandCommand::SelectTab(tab), now);
                    self.mode = IslandMode::Expanded;
                }
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::UpdateNetwork(status) => {
                let changed = self.network.as_ref() != Some(&status);
                self.network = Some(status);
                changed && self.mode == IslandMode::Expanded
            }
            IslandCommand::UpdateNetworkList(list) => {
                if !list.wifi_enabled {
                    self.network_password = None;
                } else if let Some(prompt) = &self.network_password
                    && list
                        .wifi
                        .iter()
                        .any(|w| w.ssid == prompt.ssid && w.state == WifiState::Connected)
                {
                    self.network_password = None;
                }
                let changed = self.network_list != list;
                self.network_list = list;
                self.clamp_network_scroll();
                changed
                    && self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.network_view
            }
            IslandCommand::NetworkError {
                message,
                retry_password_for,
            } => {
                self.network_error = Some(message);
                if let Some((ssid, ap_path, security)) = retry_password_for
                    && self.network_view
                {
                    self.leave_keys();
                    self.network_password = Some(WifiPasswordPrompt {
                        ssid,
                        ap_path,
                        security,
                        input: String::new(),
                        reveal: false,
                    });
                    self.clamp_network_scroll();
                }
                self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.network_view
            }
            IslandCommand::OpenNetworks => {
                self.task_input_focused = false;
                self.quick_add = false;
                if self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.network_view
                {
                    self.mode = IslandMode::Idle;
                } else {
                    self.apply(IslandCommand::SelectTab(ExpandedTab::Control), now);
                    self.mode = IslandMode::Expanded;
                    self.open_network_view();
                }
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::UpdateAudioOutputs(outputs, default) => {
                let changed = self.audio_outputs != outputs || self.audio_default != default;
                self.audio_outputs = outputs;
                self.audio_default = default;
                changed && self.mode == IslandMode::Expanded
            }
            IslandCommand::UpdateBatteryTime(minutes) => {
                let changed = self.battery_minutes != minutes;
                self.battery_minutes = minutes;
                changed && self.mode == IslandMode::Expanded
            }
            IslandCommand::UpdatePhone(status) => {
                let changed = self.phone != status;
                self.phone = status;
                changed && self.mode == IslandMode::Expanded
            }
            IslandCommand::UpdateBluetooth(status) => {
                let changed = self.bluetooth != status;
                self.bluetooth = status;
                changed && self.mode == IslandMode::Expanded
            }
            IslandCommand::UpdateBluetoothList(list) => {
                let changed = self.bluetooth_list != list;
                self.bluetooth_list = list;
                let max = self
                    .bluetooth_list
                    .devices
                    .len()
                    .saturating_sub(BLUETOOTH_ROWS);
                self.bluetooth_scroll = self.bluetooth_scroll.min(max);
                changed
                    && self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.bluetooth_view
            }
            IslandCommand::BluetoothError(message) => {
                self.bluetooth_error = Some(message);
                self.mode == IslandMode::Expanded
                    && self.active_tab == ExpandedTab::Control
                    && self.bluetooth_view
            }
            IslandCommand::UpdateNightLight(status) => {
                let changed = self.night_light != status;
                self.night_light = status;
                changed && self.mode == IslandMode::Expanded
            }
            IslandCommand::UpdatePowerProfile(status) => {
                let changed = self.power_profile != status;
                self.power_profile = status;
                changed && self.mode == IslandMode::Expanded
            }
            IslandCommand::LeftRelease => {
                if let Some((action, ..)) = self.file_press.take() {
                    return self.handle_hit_action(action, now);
                }
                self.slider_drag.take().is_some() | self.power_hold.take().is_some()
            }
            IslandCommand::PomodoroToggle => {
                self.pomodoro.running = !self.pomodoro.running;
                self.last_second_tick = now;
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::PomodoroReset => {
                self.pomodoro.reset_keeping_lengths();
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::TriggerTransient(event, ttl) => {
                self.transient = Some((event, now + ttl));
                // A paused alert's time left belongs to it, not to what replaces it.
                self.transient_paused = None;
                if self.mode != IslandMode::Expanded {
                    self.mode = IslandMode::Transient;
                }
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::UpdateVolume {
                percent,
                muted,
                show_osd,
            } => {
                let changed = self.volume_percent != Some(percent) || self.volume_muted != muted;
                self.volume_percent = Some(percent);
                self.volume_muted = muted;
                if show_osd && self.config.modules.osd {
                    self.transient = Some((
                        TransientEvent::Volume { percent, muted },
                        now + Duration::from_millis(1800),
                    ));
                    if self.mode != IslandMode::Expanded {
                        self.mode = IslandMode::Transient;
                    }
                    self.sync_mode_and_targets();
                    true
                } else {
                    changed && self.mode == IslandMode::Expanded
                }
            }
            IslandCommand::UpdateBrightness { percent, show_osd } => {
                let changed = self.brightness_percent != Some(percent);
                self.brightness_percent = Some(percent);
                if show_osd && self.config.modules.osd {
                    self.transient = Some((
                        TransientEvent::Brightness { percent },
                        now + Duration::from_millis(1800),
                    ));
                    if self.mode != IslandMode::Expanded {
                        self.mode = IslandMode::Transient;
                    }
                    self.sync_mode_and_targets();
                    true
                } else {
                    changed && self.mode == IslandMode::Expanded
                }
            }
            IslandCommand::UpdateBattery { status, show_osd } => {
                let was_charging = self.is_charging();
                let changed = self.battery != Some(status);
                self.battery = Some(status);
                let charging_changed = was_charging != self.is_charging();
                if show_osd && self.config.modules.osd {
                    self.transient = Some((
                        TransientEvent::Battery {
                            percent: status.percent,
                            state: status.state,
                        },
                        now + Duration::from_millis(2600),
                    ));
                    if self.mode != IslandMode::Expanded {
                        self.mode = IslandMode::Transient;
                    }
                    self.sync_mode_and_targets();
                    true
                } else if charging_changed {
                    self.sync_mode_and_targets();
                    true
                } else {
                    changed && self.mode == IslandMode::Expanded
                }
            }
            IslandCommand::PushNotification(record) => {
                if !self.config.modules.notifications {
                    return false;
                }
                let id = record.id;
                self.recent_notifications.retain(|n| n.id != id);
                self.recent_notifications.insert(0, record);
                self.recent_notifications.truncate(NOTIFICATION_HISTORY);
                self.alert_notification(id, now)
            }
            IslandCommand::UpdateNotification(record) => {
                let Some(at) = self
                    .recent_notifications
                    .iter()
                    .position(|n| n.id == record.id)
                else {
                    return false;
                };
                let id = record.id;
                let news = !is_progress_update(&self.recent_notifications[at], &record);
                // The alert on screen shows this record: refresh its text too.
                let mut visible = false;
                if let Some((
                    TransientEvent::Notification {
                        app,
                        summary,
                        body,
                        record_id: Some(shown),
                    },
                    _,
                )) = &mut self.transient
                    && *shown == id
                {
                    app.clone_from(&record.app);
                    summary.clone_from(&record.summary);
                    body.clone_from(&record.body);
                    visible = true;
                }
                if !record.urgent {
                    self.urgent.retain(|u| *u != id);
                }
                let urgent_now = record.urgent && !self.recent_notifications[at].urgent;
                if (news && !visible) || urgent_now {
                    self.recent_notifications.remove(at);
                    self.recent_notifications.insert(0, record);
                    return self.alert_notification(id, now);
                }
                self.recent_notifications[at] = record;
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::NotificationGone { server_id, closed } => {
                let Some(n) = self
                    .recent_notifications
                    .iter_mut()
                    .find(|n| n.server_id == Some(server_id))
                else {
                    return false;
                };
                let (id, call) = (n.id, n.call);
                n.server_id = None;
                n.actions.clear();
                if self.reply.as_ref().is_some_and(|(r, _)| *r == id) {
                    self.reply = None;
                }
                // Without KDE Connect nobody would say that the phone stopped ringing.
                if closed || call {
                    self.drop_alert(id);
                }
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::AskPermission(ask) => {
                self.permissions.push_back(ask);
                if self.mode == IslandMode::Transient
                    && self.reply.is_none()
                    && !self.permission_visible()
                {
                    self.transient = None;
                }
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::UpdateJob(job) => {
                match self.jobs.iter_mut().find(|j| j.id == job.id) {
                    Some(old) => *old = job,
                    None => self.jobs.push(job),
                }
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::EndJob(id) => {
                self.jobs.retain(|j| j.id != id);
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::SetKeepAwake(on) => {
                self.keep_awake = on;
                true
            }
            IslandCommand::WithdrawPermission(id) => self.drop_permission(id),
            IslandCommand::ShowNotification(id) => {
                self.transient = None;
                self.open_notifications(Some(id), now);
                true
            }
            IslandCommand::SetNotificationImage(server_id, image) => {
                let Some(n) = self
                    .recent_notifications
                    .iter_mut()
                    .find(|n| n.server_id == Some(server_id))
                else {
                    return false;
                };
                n.image = image;
                true
            }
            IslandCommand::SetNotifications(list) => {
                self.recent_notifications = list;
                self.recent_notifications.truncate(NOTIFICATION_HISTORY);
                self.notif_scroll = 0;
                self.mode == IslandMode::Expanded
            }
            IslandCommand::Scroll(dy) if self.permission_visible() && dy != 0.0 => {
                let max = self
                    .permission_lines()
                    .len()
                    .saturating_sub(PERMISSION_LINES);
                let next = if dy > 0.0 {
                    (self.permission_scroll + 1).min(max)
                } else {
                    self.permission_scroll.saturating_sub(1)
                };
                let changed = next != self.permission_scroll;
                self.permission_scroll = next;
                if changed {
                    // "Permitir" may have just appeared under the pointer.
                    self.permission_shown_at = Some(now);
                }
                changed
            }
            IslandCommand::Scroll(dy) if self.active_tab == ExpandedTab::Control => {
                if self.mode != IslandMode::Expanded || dy == 0.0 {
                    return false;
                }
                if self.network_view {
                    let max = self
                        .network_total_rows()
                        .saturating_sub(self.network_visible_rows());
                    let before = self.network_scroll.min(max);
                    self.network_scroll = if dy > 0.0 {
                        (before + 1).min(max)
                    } else {
                        before.saturating_sub(1)
                    };
                    return self.network_scroll != before;
                }
                if self.bluetooth_view {
                    let max = self
                        .bluetooth_list
                        .devices
                        .len()
                        .saturating_sub(BLUETOOTH_ROWS);
                    let before = self.bluetooth_scroll.min(max);
                    self.bluetooth_scroll = if dy > 0.0 {
                        (before + 1).min(max)
                    } else {
                        before.saturating_sub(1)
                    };
                    return self.bluetooth_scroll != before;
                }
                let slider = self.pointer_pos.and_then(|(x, y)| {
                    self.hit_targets
                        .iter()
                        .find(|t| t.contains(x, y))
                        .and_then(|t| match t.action {
                            HitAction::Slider(s) => Some(s),
                            _ => None,
                        })
                });
                let Some(slider) = slider else {
                    return false;
                };
                let current = match slider {
                    Slider::Volume => self.volume_percent,
                    Slider::Brightness => self.brightness_percent,
                }
                .unwrap_or(0) as i32;
                let step = if dy > 0.0 { -5 } else { 5 };
                self.set_slider(slider, (current + step).clamp(0, 100) as u8);
                true
            }
            IslandCommand::Scroll(dy) if self.active_tab == ExpandedTab::Usage => {
                let n = self.agy_usage.pools.len();
                if self.mode != IslandMode::Expanded || n < 2 || dy == 0.0 {
                    return false;
                }
                let next = if dy > 0.0 {
                    (self.usage_pool_index + 1).min(n - 1)
                } else {
                    self.usage_pool_index.saturating_sub(1)
                };
                let changed = next != self.usage_pool_index;
                self.usage_pool_index = next;
                changed
            }
            IslandCommand::Scroll(dy) => {
                if self.mode != IslandMode::Expanded || dy == 0.0 {
                    return false;
                }
                if self.active_tab == ExpandedTab::Clipboard {
                    let max = self.card_count().saturating_sub(CLIP_CARDS);
                    let before = self.clip_scroll.min(max);
                    self.clip_scroll = if dy > 0.0 {
                        (before + 1).min(max)
                    } else {
                        before.saturating_sub(1)
                    };
                    return self.clip_scroll != before;
                }
                if self.active_tab == ExpandedTab::Tasks {
                    let before = self.task_scroll;
                    let max = self.tasks.len().saturating_sub(TASK_ROWS);
                    self.task_scroll = if dy > 0.0 {
                        (before + 1).min(max)
                    } else {
                        before.min(max).saturating_sub(1)
                    };
                    return self.task_scroll != before;
                }
                if self.active_tab != ExpandedTab::Notifications {
                    return false;
                }
                let max = self.notif_scroll_max();
                let next = if dy > 0.0 {
                    (self.notif_scroll + 1).min(max)
                } else {
                    self.notif_scroll.saturating_sub(1)
                };
                let changed = next != self.notif_scroll;
                self.notif_scroll = next;
                changed
            }
            IslandCommand::UpdateFiles(files) => {
                let changed = self.files != files;
                self.files = files;
                // Its index may now be another file.
                self.file_press = None;
                changed && self.on_clips()
            }
            IslandCommand::OpenFiles => {
                if self.on_clips() && self.clipboard_filter == ClipboardFilter::Shelf {
                    self.mode = IslandMode::Idle;
                    self.sync_mode_and_targets();
                } else {
                    self.show_files(now);
                }
                true
            }
            IslandCommand::DropHover(over) => {
                if self.drop_hover == over {
                    return false;
                }
                self.drop_hover = over;
                if over {
                    self.show_files(now);
                } else {
                    self.mode = IslandMode::Idle;
                    self.sync_mode_and_targets();
                }
                true
            }
            IslandCommand::ShowQr(qr) => {
                self.clip_qr = Some(qr);
                self.on_clips()
            }
            IslandCommand::Move(step) => {
                let count = self.card_count();
                if !self.on_clips() || count == 0 {
                    return false;
                }
                let at = match self.clip_cursor {
                    None => 0,
                    Some(at) => at.saturating_add_signed(step as isize).min(count - 1),
                };
                self.clip_cursor = Some(at);
                self.clip_scroll = self
                    .clip_scroll
                    .clamp((at + 1).saturating_sub(CLIP_CARDS), at);
                true
            }
            IslandCommand::UpdateClipboard(items) => {
                if self.clipboard_items != items {
                    self.clipboard_items = items;
                    self.mode == IslandMode::Expanded && self.active_tab == ExpandedTab::Clipboard
                } else {
                    false
                }
            }
            IslandCommand::SetTasks(tasks) => {
                self.set_tasks(tasks);
                self.mode == IslandMode::Expanded && self.active_tab == ExpandedTab::Tasks
            }
            IslandCommand::CalendarStepMonth(delta) => {
                let total_months =
                    self.calendar_year * 12 + (self.calendar_month as i32 - 1) + delta;
                self.calendar_year = total_months.div_euclid(12);
                self.calendar_month = (total_months.rem_euclid(12) + 1) as u32;
                self.calendar_selected_day = None;
                true
            }
            IslandCommand::CalendarResetToday => {
                let today = crate::clock::now().date_naive();
                self.calendar_year = today.year();
                self.calendar_month = today.month();
                self.calendar_selected_day = None;
                true
            }
            IslandCommand::SetMicActive(app) => {
                if self.mic_active != app {
                    self.mic_active = app;
                    self.after_meeting(now);
                    self.sync_mode_and_targets();
                    true
                } else {
                    false
                }
            }
            IslandCommand::SetCamera(app) => {
                if self.camera_app != app {
                    self.camera_app = app;
                    self.after_meeting(now);
                    self.sync_mode_and_targets();
                    true
                } else {
                    false
                }
            }
            IslandCommand::SetSharing(sharing) => {
                if self.sharing == sharing {
                    return false;
                }
                let before = self.screen_shared();
                self.sharing = sharing;
                self.after_meeting(now);
                let shared = self.screen_shared();
                // The summary of what waited says enough.
                let silent = self.transient.is_some() || self.mode == IslandMode::Expanded;
                if shared != before && !silent && self.reply.is_none() {
                    let title = if shared {
                        "Compartes tu pantalla"
                    } else {
                        "Ya no compartes la pantalla"
                    };
                    let subtitle = match (shared, self.quiet()) {
                        (true, true) => "Los avisos esperarán",
                        (true, false) => "Los avisos se verán",
                        _ => "Todo como antes",
                    };
                    self.transient = Some((
                        TransientEvent::Info {
                            title: title.to_string(),
                            failed: false,
                            subtitle: subtitle.to_string(),
                        },
                        now + Duration::from_millis(3000),
                    ));
                    self.transient_paused = None;
                }
                self.sync_mode_and_targets();
                true
            }
            IslandCommand::SetCallPlace(place) => {
                let Some(call) = self.call.as_mut().filter(|c| c.place != place) else {
                    return false;
                };
                if let Some((last, ended)) = &self.last_call
                    && place.title.is_some()
                    && (&last.place.service, &last.place.title) == (&place.service, &place.title)
                    && now.duration_since(*ended) < CALL_RESUME
                {
                    call.since = last.since;
                }
                call.place = place;
                true
            }
            IslandCommand::UpdateMicMute { muted, show_osd } => {
                let changed = self.mic_muted != muted;
                self.mic_muted = muted;
                let here = self
                    .mic_clicked
                    .is_some_and(|at| now.duration_since(at) < Duration::from_secs(1));
                if show_osd && !here && self.config.modules.osd {
                    self.transient = Some((
                        TransientEvent::MicMute { muted },
                        now + Duration::from_millis(1800),
                    ));
                    if self.mode != IslandMode::Expanded {
                        self.mode = IslandMode::Transient;
                    }
                    self.sync_mode_and_targets();
                    true
                } else if changed {
                    self.sync_mode_and_targets();
                    self.mic_active.is_some() || self.mode == IslandMode::Expanded
                } else {
                    false
                }
            }
            IslandCommand::SetRecording(rec) => {
                if self.recording_active != rec {
                    self.recording_active = rec;
                    self.after_meeting(now);
                    self.sync_mode_and_targets();
                    true
                } else {
                    false
                }
            }
            IslandCommand::UpdateRecorderInfo {
                recording,
                obs_connected,
                gsr_available,
            } => {
                let rec_changed = self.recording_active != recording;
                let meta_changed =
                    self.obs_connected != obs_connected || self.gsr_available != gsr_available;
                self.recording_active = recording;
                self.obs_connected = obs_connected;
                self.gsr_available = gsr_available;
                if rec_changed {
                    self.after_meeting(now);
                    self.sync_mode_and_targets();
                }
                rec_changed || (meta_changed && self.mode == IslandMode::Expanded)
            }
            IslandCommand::UpdateAgyUsage(usage) => {
                let changed = self.agy_usage != usage;
                self.agy_usage = usage;
                if !self.agy_usage.pools.is_empty()
                    && self.usage_pool_index >= self.agy_usage.pools.len()
                {
                    self.usage_pool_index = 0;
                }
                changed
                    && (self.mode == IslandMode::Expanded && self.active_tab == ExpandedTab::Usage)
            }
            IslandCommand::SetFullscreen(hidden) => {
                if self.fullscreen_hidden != hidden {
                    self.fullscreen_hidden = hidden;
                    // Notifications that arrived over a fullscreen app show as one summary.
                    if !hidden {
                        let queued = std::mem::take(&mut self.queued_while_hidden);
                        self.show_missed(
                            queued,
                            "Llegaron mientras estabas en pantalla completa",
                            now,
                        );
                    }
                    self.sync_mode_and_targets();
                    true
                } else {
                    false
                }
            }
            IslandCommand::ReloadConfig(cfg, theme) => {
                self.config = *cfg;
                self.theme = *theme;
                self.sync_mode_and_targets();
                true
            }
        }
    }

    fn handle_hit_action(&mut self, action: HitAction, now: Instant) -> bool {
        match action {
            HitAction::SelectTab(tab) => self.apply(IslandCommand::SelectTab(tab), now),
            HitAction::PomodoroToggle => self.apply(IslandCommand::PomodoroToggle, now),
            HitAction::PomodoroReset => self.apply(IslandCommand::PomodoroReset, now),
            HitAction::PomodoroWorkDelta(d) => {
                self.pomodoro.adjust_work(d);
                true
            }
            HitAction::PomodoroBreakDelta(d) => {
                self.pomodoro.adjust_break(d);
                true
            }
            HitAction::SetClipboardFilter(f) => {
                self.clipboard_filter = f;
                self.pending_files_list |= f == ClipboardFilter::Shelf;
                self.restart_clips();
                true
            }
            HitAction::ClearNotifications => {
                self.pending_notif_close
                    .extend(self.recent_notifications.iter().filter_map(|n| n.server_id));
                self.urgent.clear();
                self.notif_open = None;
                self.recent_notifications.clear();
                self.unread_notifications = 0;
                self.notif_scroll = 0;
                self.pending_notification_mutations
                    .push(NotificationMutation::Clear);
                true
            }
            HitAction::DismissNotification(id) => {
                self.drop_alert(id);
                if self.notif_open == Some(id) {
                    self.notif_open = None;
                }
                self.pending_notif_close.extend(
                    self.recent_notifications
                        .iter()
                        .filter(|n| n.id == id)
                        .filter_map(|n| n.server_id),
                );
                self.recent_notifications.retain(|n| n.id != id);
                let max = self.notif_scroll_max();
                self.notif_scroll = self.notif_scroll.min(max);
                self.pending_notification_mutations
                    .push(NotificationMutation::Delete(id));
                self.sync_mode_and_targets();
                true
            }
            HitAction::CloseNotification => {
                self.notif_scroll = 0;
                self.notif_open.take().is_some()
            }
            HitAction::NotificationLink(id) => {
                let Some(record) = self.recent_notifications.iter().find(|n| n.id == id) else {
                    return false;
                };
                let Some(link) = record.link.clone() else {
                    return false;
                };
                self.pending_notif_action = Some((record.clone(), PendingNotifAction::Link(link)));
                self.close_after_notification_action(id);
                true
            }
            HitAction::NotificationReply(id) => {
                self.reply = Some((id, String::new()));
                self.mode = IslandMode::Idle;
                self.raise_alert(id);
                self.sync_mode_and_targets();
                true
            }
            HitAction::SendReply => self.apply(IslandCommand::SubmitInput, now),
            HitAction::Permission(id, answer) => {
                let settled = self
                    .permission_shown_at
                    .is_some_and(|at| now.duration_since(at) >= PERMISSION_GUARD);
                if !settled
                    || !self.permission_visible()
                    || self.permissions.front().is_none_or(|p| p.id != id)
                    || (answer == PermissionAnswer::Allow && !self.permission_allowable())
                {
                    return false;
                }
                self.pending_permissions.push((id, answer));
                self.drop_permission(id);
                true
            }
            HitAction::SnoozeMenu(id) => {
                self.snoozing = (self.snoozing != Some(id)).then_some(id);
                self.sync_mode_and_targets();
                true
            }
            HitAction::Snooze(id, time) => {
                let Some(record) = self.recent_notifications.iter().find(|n| n.id == id) else {
                    return false;
                };
                self.pending_snoozes.push((record.clone(), time));
                self.snoozing = None;
                let at = crate::clock::now().naive_local();
                let toast = TransientEvent::Info {
                    title: "Pospuesta".to_string(),
                    failed: false,
                    subtitle: format!("Vuelve: {}", crate::when::moment_label(time.until(at), at)),
                };
                if self.mode == IslandMode::Expanded {
                    self.drop_alert(id);
                } else {
                    self.close_after_notification_action(id);
                    self.transient = Some((toast, now + Duration::from_millis(1800)));
                    self.mode = IslandMode::Transient;
                    self.sync_mode_and_targets();
                }
                true
            }
            HitAction::ReminderDone(id) => {
                let record = self.recent_notifications.iter().find(|n| n.id == id);
                let Some(task) = record.and_then(|r| r.task) else {
                    return false;
                };
                self.pending_task_mutations
                    .push(TaskMutation::Complete(task));
                self.handle_hit_action(HitAction::DismissNotification(id), now)
            }
            HitAction::FocusNotification(id) => {
                let Some(record) = self.recent_notifications.iter().find(|n| n.id == id) else {
                    return false;
                };
                if record.task.is_some() {
                    self.drop_alert(id);
                    self.mode = IslandMode::Idle;
                    return self.apply(IslandCommand::OpenTab(ExpandedTab::Tasks), now);
                }
                // A download: show where it is.
                if record.desktop_entry.is_none()
                    && record.server_id.is_none()
                    && single_file(record).is_some()
                {
                    return self
                        .handle_hit_action(HitAction::NotificationFile(id, FileOp::Folder), now);
                }
                // Raised by isle itself (USB, agents…): no app to go to.
                if record.desktop_entry.is_none()
                    && record.server_id.is_none()
                    && record.sender_window.is_none()
                {
                    return self.apply(IslandCommand::ShowNotification(id), now);
                }
                let default = record
                    .server_id
                    .filter(|_| record.actions.iter().any(|(k, _)| k == "default"));
                if let Some(server_id) = default {
                    self.pending_notif_action = Some((
                        record.clone(),
                        PendingNotifAction::App {
                            server_id,
                            key: "default".to_string(),
                        },
                    ));
                } else {
                    self.pending_focus = Some(record.clone());
                }
                // The user acted on it: do not let a stale alert reopen the pill.
                self.close_after_notification_action(id);
                true
            }
            HitAction::NotificationAction(id, index) => {
                let Some(record) = self.recent_notifications.iter().find(|n| n.id == id) else {
                    return false;
                };
                let (Some(server_id), Some((key, _))) =
                    (record.server_id, record.actions.get(index))
                else {
                    return false;
                };
                self.pending_notif_action = Some((
                    record.clone(),
                    PendingNotifAction::App {
                        server_id,
                        key: key.clone(),
                    },
                ));
                self.close_after_notification_action(id);
                true
            }
            HitAction::NotificationFile(id, op) => {
                let Some(record) = self.recent_notifications.iter().find(|n| n.id == id) else {
                    return false;
                };
                let Some(url) = single_file(record) else {
                    return false;
                };
                self.pending_notif_action = Some((
                    record.clone(),
                    PendingNotifAction::File {
                        url: url.to_string(),
                        op,
                    },
                ));
                self.close_after_notification_action(id);
                true
            }
            HitAction::PowerMenu => {
                self.power_menu = !self.power_menu;
                true
            }
            HitAction::Session(op) => {
                self.run_session_op(op);
                true
            }
            HitAction::Offer(id, offer) => {
                if offer == Offer::CancelPowerOff {
                    self.power_off_at = None;
                } else {
                    self.pending_offer = Some(offer);
                }
                self.handle_hit_action(HitAction::DismissNotification(id), now)
            }
            HitAction::ControlTile(tile) => {
                self.control_tile_clicked(tile, now);
                true
            }
            HitAction::OpenNetworks => {
                self.leave_keys();
                self.open_network_view();
                true
            }
            HitAction::CloseNetworks => {
                self.leave_keys();
                self.close_network_view()
            }
            HitAction::ScanNetworks => {
                if self.network_list.wifi_enabled && !self.network_list.scanning {
                    self.network_list.scanning = true;
                    self.network_error = None;
                    self.pending_controls.push(ControlAction::NetworkScan);
                    true
                } else {
                    false
                }
            }
            HitAction::OpenNetworkSettings => {
                self.pending_controls
                    .push(ControlAction::OpenSettings("kcm_networkmanagement"));
                self.mode = IslandMode::Idle;
                self.sync_mode_and_targets();
                true
            }
            HitAction::WiredDisconnect => {
                if let Some((_, path)) = &self.network_list.wired {
                    self.pending_controls
                        .push(ControlAction::NetworkDisconnect(path.clone()));
                    self.network_error = None;
                    true
                } else {
                    false
                }
            }
            HitAction::WifiDisconnect(index) => {
                if let Some(row) = self.network_list.wifi.get(index)
                    && let Some(path) = &row.active_path
                {
                    self.pending_controls
                        .push(ControlAction::NetworkDisconnect(path.clone()));
                    self.network_error = None;
                    true
                } else {
                    false
                }
            }
            HitAction::WifiForget(index) => {
                if let Some(row) = self.network_list.wifi.get(index)
                    && let Some(path) = &row.connection_path
                {
                    self.pending_controls
                        .push(ControlAction::NetworkForget(path.clone()));
                    self.network_error = None;
                    true
                } else {
                    false
                }
            }
            HitAction::WifiRow(index) => {
                let Some(row) = self.network_list.wifi.get(index).cloned() else {
                    return false;
                };
                if row.state != WifiState::Idle {
                    return false;
                }
                self.network_error = None;
                if row.connection_path.is_some() || row.security == WifiSecurity::Open {
                    self.network_password = None;
                    if let Some(r) = self.network_list.wifi.get_mut(index) {
                        r.state = WifiState::Connecting;
                    }
                    self.pending_controls.push(ControlAction::WifiConnect {
                        ssid: row.ssid,
                        ap_path: row.ap_path,
                        connection_path: row.connection_path,
                        security: row.security,
                        password: None,
                    });
                    self.clamp_network_scroll();
                    true
                } else if row.security == WifiSecurity::Enterprise {
                    self.network_password = None;
                    self.network_error = Some("Red empresarial: usa Ajustes".into());
                    self.clamp_network_scroll();
                    true
                } else {
                    self.leave_keys();
                    self.network_password = Some(WifiPasswordPrompt {
                        ssid: row.ssid,
                        ap_path: row.ap_path,
                        security: row.security,
                        input: String::new(),
                        reveal: false,
                    });
                    self.clamp_network_scroll();
                    true
                }
            }
            HitAction::WifiPasswordReveal => {
                if let Some(prompt) = &mut self.network_password {
                    prompt.reveal = !prompt.reveal;
                    true
                } else {
                    false
                }
            }
            HitAction::WifiPasswordSubmit => self.submit_wifi_password(),
            HitAction::WifiPasswordCancel => {
                self.network_error = None;
                let closed = self.network_password.take().is_some();
                self.clamp_network_scroll();
                closed
            }
            HitAction::OpenBluetooth => {
                self.leave_keys();
                self.open_bluetooth_view();
                true
            }
            HitAction::CloseBluetooth => {
                self.leave_keys();
                self.close_bluetooth_view()
            }
            HitAction::ScanBluetooth => {
                if self.bluetooth_list.powered && !self.bluetooth_list.scanning {
                    self.bluetooth_list.scanning = true;
                    self.bluetooth_error = None;
                    self.pending_controls.push(ControlAction::BluetoothScan);
                    true
                } else {
                    false
                }
            }
            HitAction::OpenBluetoothSettings => {
                self.pending_controls
                    .push(ControlAction::OpenSettings("kcm_bluetooth"));
                self.mode = IslandMode::Idle;
                self.sync_mode_and_targets();
                true
            }
            HitAction::BluetoothRow(index) => {
                let Some(dev) = self.bluetooth_list.devices.get(index).cloned() else {
                    return false;
                };
                if dev.state != BluetoothDeviceState::Idle {
                    return false;
                }
                self.bluetooth_error = None;
                if let Some(d) = self.bluetooth_list.devices.get_mut(index) {
                    d.state = BluetoothDeviceState::Connecting;
                }
                self.pending_controls.push(ControlAction::BluetoothConnect {
                    path: dev.path,
                    paired: dev.paired,
                });
                true
            }
            HitAction::BluetoothDisconnect(index) => {
                if let Some(dev) = self.bluetooth_list.devices.get(index) {
                    self.pending_controls
                        .push(ControlAction::BluetoothDisconnect(dev.path.clone()));
                    self.bluetooth_error = None;
                    true
                } else {
                    false
                }
            }
            HitAction::BluetoothForget(index) => {
                if let Some(dev) = self.bluetooth_list.devices.get(index) {
                    self.pending_controls
                        .push(ControlAction::BluetoothForget(dev.path.clone()));
                    self.bluetooth_error = None;
                    true
                } else {
                    false
                }
            }
            HitAction::Job(id, op) => {
                self.pending_controls.push(ControlAction::Job(id, op));
                true
            }
            HitAction::Slider(_) => false,
            HitAction::NextAudioOutput => {
                if let Some(next) = next_audio_output(&self.audio_outputs, &self.audio_default) {
                    self.pending_controls
                        .push(ControlAction::SetAudioOutput(next.name.clone()));
                }
                false
            }
            HitAction::ToggleMute => {
                self.pending_controls.push(ControlAction::ToggleMute);
                false
            }
            HitAction::ToggleMicMute => {
                self.mic_clicked = Some(now);
                self.pending_controls.push(ControlAction::ToggleMicMute);
                false
            }
            HitAction::StopSharing => {
                self.pending_stop_sharing = self.sharing.as_ref().map(|(key, _)| key.clone());
                false
            }
            HitAction::GoToCall => {
                self.pending_call_window = self.call.as_ref().and_then(|c| c.place.window);
                self.mode = IslandMode::Idle;
                self.sync_mode_and_targets();
                true
            }
            HitAction::RingPhone => {
                if let Some(phone) = &self.phone {
                    self.pending_controls
                        .push(ControlAction::Phone(phone.clone(), PhoneOp::Ring));
                }
                false
            }
            HitAction::ToggleDnd => {
                self.dnd = !self.dnd;
                self.pending_notification_mutations
                    .push(NotificationMutation::SetDnd(self.dnd));
                true
            }
            HitAction::SelectCalendarDay(d) => {
                self.calendar_selected_day = Some(d);
                true
            }
            HitAction::SelectUsagePool(idx) => {
                if idx < self.agy_usage.pools.len() && self.usage_pool_index != idx {
                    self.usage_pool_index = idx;
                    true
                } else {
                    false
                }
            }
            HitAction::RefreshAgyUsage => {
                self.agy_usage.loading = true;
                self.pending_agy_refresh = Some(true);
                true
            }
            HitAction::RecordingToggle => {
                self.pending_recorder_action = Some(RecorderAction::ToggleStartStop);
                true
            }
            HitAction::RecordingPause => {
                self.pending_recorder_action = Some(RecorderAction::TogglePause);
                true
            }
            HitAction::RecordingSaveReplay => {
                self.pending_recorder_action = Some(RecorderAction::SaveReplay);
                true
            }
            HitAction::SelectClipboardItem(index) => {
                self.pending_clipboard_select = Some(index);
                self.mode = IslandMode::Idle;
                self.transient = Some((
                    TransientEvent::Info {
                        title: "Copiado".to_string(),
                        failed: false,
                        subtitle: "Portapapeles actualizado".to_string(),
                    },
                    now + Duration::from_millis(1400),
                ));
                self.sync_mode_and_targets();
                true
            }
            HitAction::Clip(id, op) => {
                self.pending_clips.push((id, op));
                if matches!(op, ClipOp::Open | ClipOp::Phone) {
                    self.mode = IslandMode::Idle;
                    self.sync_mode_and_targets();
                }
                true
            }
            HitAction::ScanScreen => {
                self.pending_controls.push(ControlAction::ScanScreen);
                self.mode = IslandMode::Idle;
                self.sync_mode_and_targets();
                true
            }
            HitAction::File(_, op) => {
                self.pending_file_ops.push((self.files_of(action), op));
                if !matches!(op, FileCardOp::Keep | FileCardOp::Release) {
                    self.mode = IslandMode::Idle;
                    self.sync_mode_and_targets();
                }
                true
            }
            HitAction::TrayAll => {
                let all = self.files_of(action);
                self.pending_file_ops.push((all, FileCardOp::Copy));
                self.mode = IslandMode::Idle;
                self.sync_mode_and_targets();
                true
            }
            HitAction::ClearTray => {
                let all = self.files_of(action);
                self.pending_file_ops.push((all, FileCardOp::Release));
                true
            }
            HitAction::CloseQr => self.clip_qr.take().is_some(),
            HitAction::ClearClipboard => {
                if self.clear_confirm_until.is_some_and(|until| now < until) {
                    self.clear_confirm_until = None;
                    self.pending_clipboard_clear = true;
                    self.clipboard_items.retain(|e| e.pinned);
                    self.restart_clips();
                } else {
                    self.clear_confirm_until = Some(now + Duration::from_secs(3));
                }
                true
            }
            HitAction::FocusTaskInput => {
                self.task_input_focused = true;
                true
            }
            HitAction::ToggleTask(id) => {
                self.task_input_focused = false;
                self.drop_reminder_alert(id);
                self.pending_task_mutations.push(TaskMutation::Toggle(id));
                true
            }
            HitAction::DeleteTask(id) => {
                self.task_input_focused = false;
                self.drop_reminder_alert(id);
                self.pending_task_mutations.push(TaskMutation::Delete(id));
                true
            }
            HitAction::ClearCompletedTasks => {
                self.task_input_focused = false;
                self.pending_task_mutations
                    .push(TaskMutation::ClearCompleted);
                true
            }
            HitAction::CalendarPrevMonth => self.apply(IslandCommand::CalendarStepMonth(-1), now),
            HitAction::CalendarNextMonth => self.apply(IslandCommand::CalendarStepMonth(1), now),
            HitAction::CalendarToday => self.apply(IslandCommand::CalendarResetToday, now),
            HitAction::Collapse => {
                self.task_input_focused = false;
                self.apply(IslandCommand::Escape, now)
            }
        }
    }

    /// Steps animations, transient expiry, hover-expand dwell, and pomodoro countdown.
    /// Returns `true` if a redraw is needed.
    pub fn tick(&mut self, dt_secs: f32, now: Instant) -> bool {
        let mut dirty = false;
        self.last_now = now;

        if let Some(since) = self.close_fade_since {
            let p = now.duration_since(since).as_secs_f32() / CLOSE_FADE.as_secs_f32();
            self.close_fade = (1.0 - p).clamp(0.0, 1.0);
            if p >= 1.0 {
                self.close_fade_since = None;
                self.sync_mode_and_targets();
            }
            dirty = true;
        }

        if let Some((op, since)) = self.power_hold
            && now.duration_since(since) >= POWER_HOLD
        {
            self.run_session_op(op);
            dirty = true;
        }

        // 1. Transient timeout & clear-confirm expiry
        if let Some(until) = self.clear_confirm_until
            && now >= until
        {
            self.clear_confirm_until = None;
            dirty = true;
        }
        if let Some((_, expires_at)) = &self.transient
            && now >= *expires_at
        {
            self.transient = None;
            self.sync_mode_and_targets();
            dirty = true;
        }

        // 2. Optional hover-to-expand dwell
        if self.config.general.expand_on_hover
            && self.hovered
            && self.mode != IslandMode::Expanded
            && !self.permission_visible()
            && let Some(since) = self.hover_since
            && now.duration_since(since)
                >= Duration::from_millis(self.config.general.hover_expand_ms)
        {
            self.mode = IslandMode::Expanded;
            self.start_on_call();
            self.sync_mode_and_targets();
            dirty = true;
        }

        // 3. 1 Hz Pomodoro countdown
        if self.pomodoro.running
            && now.duration_since(self.last_second_tick) >= Duration::from_secs(1)
        {
            self.last_second_tick = now;
            if self.pomodoro.remaining_secs > 0 {
                self.pomodoro.remaining_secs -= 1;
            } else {
                self.pomodoro.is_break = !self.pomodoro.is_break;
                let next_secs = if self.pomodoro.is_break {
                    self.pomodoro.break_mins * 60
                } else {
                    self.pomodoro.work_mins * 60
                };
                self.pomodoro.total_secs = next_secs;
                self.pomodoro.remaining_secs = next_secs;
                self.pomodoro.running = false;
                let title = if self.pomodoro.is_break {
                    "Sesión completada"
                } else {
                    "Descanso terminado"
                };
                self.transient = Some((
                    TransientEvent::Info {
                        title: title.to_string(),
                        failed: false,
                        subtitle: "Pomodoro listo".to_string(),
                    },
                    now + Duration::from_secs(4),
                ));
                self.sync_mode_and_targets();
            }
            dirty = true;
        }

        // 4. Breathing orb: breathe for PULSE_SETTLE after a new cause, then ease to rest
        let sig = (
            self.is_charging(),
            self.visible_mic_active().is_some() && !self.mic_muted,
        );
        if (sig.0 && !self.pulse_sig.0) || (sig.1 && !self.pulse_sig.1) {
            self.pulse_window_until = Some(now + PULSE_SETTLE);
        }
        self.pulse_sig = sig;
        self.pulse_window_open = self.pulse_window_until.is_some_and(|until| now < until);
        if !self.pulse_window_open {
            self.pulse_window_until = None;
        }
        if self.ambient_cause() {
            let target = if self.pulse_wants_motion() { 1.0 } else { 0.0 };
            if self.pulse_amp != target {
                let step = dt_secs.clamp(0.0, 0.1) / PULSE_FADE_SECS;
                self.pulse_amp = if target > self.pulse_amp {
                    (self.pulse_amp + step).min(1.0)
                } else {
                    (self.pulse_amp - step).max(0.0)
                };
                dirty = true;
            }
        } else {
            self.pulse_amp = 0.0;
        }

        // 5. Advance springs & smooth ambient pulse phase
        if self.has_ambient_pulse() || self.is_animating() {
            self.anim_time = (self.anim_time + dt_secs.clamp(0.0, 0.1)) % 3600.0;
        }
        let reduced = self.theme.reduced_motion;
        let w_moving = self.width_spring.step(dt_secs, reduced);
        let h_moving = self.height_spring.step(dt_secs, reduced);
        let r_moving = self.radius_spring.step(dt_secs, reduced);
        let o_moving = self.opacity_spring.step(dt_secs, reduced);
        let t_moving = self.tab_anim.step(dt_secs, reduced);

        let enabled = self.dodge_enabled();
        let tray_open = self.tray_menu.is_some();
        // The island's own springs morph it; its Dodge only keeps the timers.
        self.island_dodge.tick(now, dt_secs, enabled, false, true);
        self.status_dodge
            .tick(now, dt_secs, enabled, tray_open, reduced);
        self.workspace_dodge
            .tick(now, dt_secs, enabled, false, reduced);
        self.menu_anim.step(dt_secs, reduced);
        let merge_target = if self.panel_mode() && self.panel_touch && !self.fullscreen_hidden {
            100.0
        } else {
            0.0
        };
        if self.panel_merge.target != merge_target {
            self.panel_merge.set_target(merge_target, reduced);
        }
        if self.panel_merge.step(dt_secs, reduced) {
            dirty = true;
        }
        if self.island_tucked() != self.island_tucked_applied {
            self.sync_mode_and_targets();
            dirty = true;
        }

        dirty || w_moving || h_moving || r_moving || o_moving || t_moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> IslandState {
        let cfg = Config::default();
        let theme = ResolvedTheme::resolve(&cfg);
        IslandState::new(cfg, theme)
    }

    #[test]
    fn scrolling_the_usage_page_switches_cards() {
        let mut st = test_state();
        let t0 = Instant::now();
        let pool = |id: &str| UsagePool {
            id: id.into(),
            name: id.into(),
            plan: String::new(),
            windows: Vec::new(),
        };
        st.agy_usage.pools = vec![pool("claude"), pool("agy-gemini")];
        st.mode = IslandMode::Expanded;
        st.active_tab = ExpandedTab::Usage;
        assert!(st.apply(IslandCommand::Scroll(1.0), t0));
        assert_eq!(st.usage_pool_index, 1);
        // Stops at the last card instead of wrapping.
        assert!(!st.apply(IslandCommand::Scroll(1.0), t0));
        assert!(st.apply(IslandCommand::Scroll(-1.0), t0));
        assert_eq!(st.usage_pool_index, 0);
    }

    #[test]
    fn control_tab_toggles_drags_and_opens_settings() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.network = Some(NetworkStatus {
            kind: NetworkKind::Wifi,
            bars: 2,
            name: "casa".into(),
            wifi_enabled: true,
        });
        st.apply(IslandCommand::OpenTab(ExpandedTab::Control), t0);
        assert_eq!(st.mode, IslandMode::Expanded);
        for _ in 0..120 {
            st.tick(0.016, t0);
        }
        let pill = st.current_pill();
        let (tx, ty) = (pill.x + 30.0, pill.y + 60.0);
        let (sx, sy) = (pill.x + 400.0, pill.y + 90.0);
        st.hit_targets = vec![
            HitTarget {
                x: tx,
                y: ty,
                width: 100.0,
                height: 60.0,
                action: HitAction::ControlTile(ControlTile::Wifi),
            },
            HitTarget {
                x: sx,
                y: sy,
                width: 100.0,
                height: 20.0,
                action: HitAction::Slider(Slider::Volume),
            },
        ];

        // A toggle asks the service; the state only flips when it confirms.
        st.apply(IslandCommand::LeftClick(tx + 10.0, ty + 10.0), t0);
        assert_eq!(st.pending_controls, vec![ControlAction::ToggleWifi]);
        assert!(st.network.as_ref().unwrap().wifi_enabled);
        st.pending_controls.clear();

        // Press on the slider, drag, release.
        st.apply(IslandCommand::LeftClick(sx + 25.0, sy + 5.0), t0);
        st.apply(IslandCommand::PointerMove(sx + 80.0, sy + 40.0), t0);
        st.apply(IslandCommand::LeftRelease, t0);
        st.apply(IslandCommand::PointerMove(sx + 10.0, sy + 5.0), t0);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::SetVolume(25), ControlAction::SetVolume(80)]
        );
        assert_eq!(st.volume_percent, Some(80));
        st.pending_controls.clear();

        // Right click on a tile opens its settings page and collapses the island.
        st.apply(IslandCommand::RightClick(tx + 10.0, ty + 10.0), t0);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::OpenSettings("kcm_networkmanagement")]
        );
        assert_eq!(st.mode, IslandMode::Idle);
    }

    #[test]
    fn transient_returns_to_compact_when_pomodoro_running() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.apply(IslandCommand::PomodoroToggle, t0);
        assert_eq!(st.mode, IslandMode::Compact);

        st.apply(
            IslandCommand::TriggerTransient(
                TransientEvent::Volume {
                    percent: 50,
                    muted: false,
                },
                Duration::from_millis(500),
            ),
            t0,
        );
        assert_eq!(st.mode, IslandMode::Transient);

        st.tick(0.016, t0 + Duration::from_millis(600));
        assert_eq!(st.mode, IslandMode::Compact);
    }

    #[test]
    fn click_expands_and_escape_collapses() {
        let mut st = test_state();
        let t0 = Instant::now();
        let pill = st.current_pill();
        st.apply(
            IslandCommand::LeftClick(pill.x + pill.width * 0.5, pill.y + pill.height * 0.5),
            t0,
        );
        assert_eq!(st.mode, IslandMode::Expanded);

        st.apply(IslandCommand::Escape, t0);
        assert_eq!(st.mode, IslandMode::Idle);
    }

    #[test]
    fn charging_orb_breathes_then_settles_still() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.battery = Some(BatteryStatus {
            percent: 40,
            state: BatteryChargeState::Charging,
        });
        st.tick(0.05, t0);
        assert!(
            st.has_ambient_pulse(),
            "a new charging cause should breathe"
        );

        // Past the settle window and the fade-out, the orb rests and stops waking.
        let mut t = t0;
        for _ in 0..400 {
            t += Duration::from_millis(50);
            st.tick(0.05, t);
        }
        assert!(
            !st.has_ambient_pulse(),
            "settled orb must not keep redrawing"
        );
        assert_eq!(st.pulse_amp(), 0.0);
        assert!(st.next_maintenance_delay(t) > Duration::from_millis(50));

        // Hovering brings the breath back while the cause is still there.
        st.hovered = true;
        st.tick(0.05, t + Duration::from_millis(50));
        assert!(st.has_ambient_pulse());
    }

    #[test]
    fn recording_orb_keeps_breathing() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.recording_active = Some(RecordingStatus {
            backend: "obs".into(),
            label: "OBS".into(),
            elapsed_secs: 0,
            paused: false,
            can_pause: true,
            replay_active: false,
        });
        let mut t = t0;
        for _ in 0..400 {
            t += Duration::from_millis(50);
            st.tick(0.05, t);
        }
        assert!(st.has_ambient_pulse());
    }

    fn note(id: i64, app: &str) -> NotificationRecord {
        NotificationRecord {
            id,
            app: app.to_string(),
            summary: format!("mensaje {id}"),
            body: String::new(),
            time_label: "09:41".to_string(),
            desktop_entry: Some(format!("org.{app}")),
            ..Default::default()
        }
    }

    #[test]
    fn meetings_keep_alerts_quiet_and_sum_them_up() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.apply(IslandCommand::SetMicActive(Some("Firefox".into())), t0);
        st.apply(IslandCommand::SetCamera(Some("firefox".into())), t0);
        st.apply(IslandCommand::PushNotification(note(1, "chat")), t0);
        st.apply(IslandCommand::PushNotification(note(2, "chat")), t0);
        assert!(st.transient.is_none());
        // The camera alone still counts.
        st.apply(IslandCommand::SetMicActive(None), t0);
        assert!(st.in_meeting() && st.transient.is_none());
        // A call shows, and its button needs no pointer.
        let call = NotificationRecord {
            call: true,
            urgent: true,
            server_id: Some(7),
            actions: vec![("mute".into(), "Silenciar llamada".into())],
            ..note(3, "KDE Connect")
        };
        st.apply(IslandCommand::PushNotification(call), t0);
        assert_eq!(st.transient_buttons().len(), 1);
        let gone = IslandCommand::NotificationGone {
            server_id: 7,
            closed: false,
        };
        st.apply(gone, t0);
        assert!(st.transient.is_none(), "it stopped ringing");
        st.apply(IslandCommand::SetCamera(None), t0);
        assert!(matches!(
            &st.transient,
            Some((TransientEvent::Notification { summary, .. }, _)) if summary == "2 nuevas"
        ));
        // OBS keeps the camera open all the time.
        st.apply(IslandCommand::SetCamera(Some("obs".into())), t0);
        assert!(!st.quiet());
        st.apply(IslandCommand::SetMicActive(Some("Firefox".into())), t0);
        st.config.notifications.quiet_in_meetings = false;
        assert!(!st.quiet());
    }

    #[test]
    fn a_call_has_its_tab_and_keeps_its_clock() {
        let mut st = test_state();
        let t0 = Instant::now();
        let mic = |app: Option<&str>| IslandCommand::SetMicActive(app.map(String::from));
        let place = || CallPlace {
            service: Some("Meet".into()),
            title: Some("abc".into()),
            window: Some(4),
        };
        st.apply(mic(Some("Firefox")), t0);
        assert_eq!(st.call_name(), "Firefox");
        st.apply(IslandCommand::SetCallPlace(place()), t0);
        st.apply(IslandCommand::ToggleExpand, t0);
        assert!(st.active_tab == ExpandedTab::Call && st.call_name() == "Meet");
        let began = st.call.as_ref().unwrap().since - chrono::Duration::minutes(5);
        st.call.as_mut().unwrap().since = began;
        st.apply(mic(None), t0);
        assert!(st.call.is_none() && st.active_tab == ExpandedTab::Control);
        assert_eq!(st.tabs(), ExpandedTab::ALL);
        // Back in the same meeting, then in another one.
        st.apply(mic(Some("Firefox")), t0);
        st.apply(IslandCommand::SetCallPlace(place()), t0);
        assert_eq!(st.call.as_ref().unwrap().minutes(), 5);
        st.handle_hit_action(HitAction::GoToCall, t0);
        assert_eq!(st.pending_call_window, Some(4));
        st.apply(mic(None), t0);
        st.apply(mic(Some("Firefox")), t0);
        let other = CallPlace {
            title: Some("xyz".into()),
            ..place()
        };
        st.apply(IslandCommand::SetCallPlace(other), t0);
        assert_eq!(st.call.as_ref().unwrap().minutes(), 0);
        // Recording is not a call.
        st.apply(mic(Some("OBS Studio")), t0);
        assert!(st.call.is_none());
    }

    #[test]
    fn sharing_the_screen_warns_and_keeps_alerts_off_it() {
        let mut st = test_state();
        let t0 = Instant::now();
        let share = |with: &str| IslandCommand::SetSharing(Some(("k".into(), with.into())));
        let says = |st: &IslandState, what: &str| matches!(&st.transient, Some((TransientEvent::Info { title, .. }, _)) if title == what);
        st.apply(share("Compartiendo con OBS Studio"), t0);
        assert!(!st.quiet() && st.call.is_none());
        st.apply(IslandCommand::SetSharing(None), t0);
        st.apply(share("Compartiendo con Firefox"), t0);
        assert!(st.quiet() && st.call.is_some());
        assert!(says(&st, "Compartes tu pantalla"));
        st.apply(IslandCommand::PushNotification(note(1, "chat")), t0);
        assert!(says(&st, "Compartes tu pantalla"));
        st.handle_hit_action(HitAction::StopSharing, t0);
        assert_eq!(st.pending_stop_sharing.as_deref(), Some("k"));
        st.transient = None;
        st.apply(IslandCommand::SetSharing(None), t0);
        assert!(st.call.is_none());
        assert!(matches!(
            &st.transient,
            Some((TransientEvent::Notification { summary, .. }, _)) if summary == "1 nueva"
        ));
    }

    #[test]
    fn dnd_keeps_notifications_without_alerting() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.dnd = true;
        st.apply(IslandCommand::PushNotification(note(1, "discord")), t0);
        assert!(st.transient.is_none());
        assert_eq!(st.recent_notifications.len(), 1);
        assert_eq!(st.unread_notifications, 1);
    }

    #[test]
    fn notification_burst_folds_into_one_alert() {
        let mut st = test_state();
        let t0 = Instant::now();
        for i in 1..=4 {
            st.apply(
                IslandCommand::PushNotification(note(i, "chat")),
                t0 + Duration::from_millis(300 * i as u64),
            );
        }
        match &st.transient {
            Some((TransientEvent::Notification { summary, .. }, _)) => {
                assert_eq!(summary, "4 nuevas")
            }
            other => panic!("expected a burst alert, got {other:?}"),
        }
    }

    #[test]
    fn fullscreen_queues_notifications_into_a_summary() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.apply(IslandCommand::SetFullscreen(true), t0);
        st.apply(IslandCommand::PushNotification(note(1, "a")), t0);
        st.apply(IslandCommand::PushNotification(note(2, "b")), t0);
        assert!(st.transient.is_none());
        st.apply(IslandCommand::SetFullscreen(false), t0);
        match &st.transient {
            Some((TransientEvent::Notification { summary, .. }, _)) => {
                assert_eq!(summary, "2 nuevas")
            }
            other => panic!("expected a summary alert, got {other:?}"),
        }
    }

    #[test]
    fn history_scrolls_dismisses_and_focuses() {
        let mut st = test_state();
        let t0 = Instant::now();
        for i in 1..=5 {
            st.apply(IslandCommand::PushNotification(note(i, "app")), t0);
        }
        st.apply(IslandCommand::ToggleExpand, t0);
        st.apply(IslandCommand::SelectTab(ExpandedTab::Notifications), t0);
        for _ in 0..10 {
            st.apply(IslandCommand::Scroll(1.0), t0);
        }
        assert_eq!(st.notif_scroll, 5 - NOTIFICATION_PAGE_ROWS);

        st.handle_hit_action(HitAction::DismissNotification(5), t0);
        assert!(st.recent_notifications.iter().all(|n| n.id != 5));
        assert_eq!(
            st.pending_notification_mutations,
            vec![NotificationMutation::Delete(5)]
        );
        assert!(st.notif_scroll <= st.recent_notifications.len() - NOTIFICATION_PAGE_ROWS);

        st.handle_hit_action(HitAction::FocusNotification(3), t0);
        assert_eq!(
            st.pending_focus
                .as_ref()
                .and_then(|n| n.desktop_entry.as_deref()),
            Some("org.app")
        );
        assert_eq!(st.mode, IslandMode::Idle);
    }

    fn existing_file_url() -> String {
        format!("file://{}/Cargo.toml", env!("CARGO_MANIFEST_DIR"))
    }

    fn pill_center(st: &IslandState) -> (f32, f32) {
        let p = st.current_pill();
        (p.x + p.width / 2.0, p.y + p.height / 2.0)
    }

    #[test]
    fn file_urls_decode_to_paths() {
        assert_eq!(
            file_url_path("file:///home/j/Im%C3%A1genes/Captura%20de%20pantalla.png").as_deref(),
            Some("/home/j/Imágenes/Captura de pantalla.png")
        );
        assert_eq!(
            file_url_path("file:///a/100%.png").as_deref(),
            Some("/a/100%.png")
        );
        assert_eq!(file_url_path("https://x/y"), None);
    }

    #[test]
    fn buttons_order_and_cap() {
        let mut r = note(1, "spectacle");
        r.server_id = Some(7);
        r.actions = vec![
            ("default".into(), "Abrir".into()),
            ("annotate".into(), "Anotar".into()),
            ("a2".into(), "Dos".into()),
            ("a3".into(), "Tres".into()),
        ];
        r.urls = vec!["file:///tmp/x.pdf".into()];
        let labels: Vec<_> = notification_buttons(&r, |_| true)
            .into_iter()
            .map(|b| b.label)
            .collect();
        assert_eq!(labels, ["Anotar", "Copiar", "Abrir", "Carpeta"]);
    }

    #[test]
    fn file_buttons_need_existing_single_file() {
        let mut r = note(1, "x");
        r.urls = vec!["file:///tmp/x.png".into()];
        assert!(notification_buttons(&r, |_| false).is_empty());
        r.urls.push("file:///tmp/y.png".into());
        assert!(notification_buttons(&r, |_| true).is_empty());
    }

    #[test]
    fn gone_drops_app_actions_keeps_files() {
        let t0 = Instant::now();
        let mut st = test_state();
        let mut r = note(1, "spectacle");
        r.server_id = Some(7);
        r.actions = vec![("annotate".into(), "Anotar".into())];
        r.urls = vec!["file:///tmp/x.png".into()];
        st.apply(IslandCommand::PushNotification(r), t0);
        st.apply(
            IslandCommand::NotificationGone {
                server_id: 7,
                closed: false,
            },
            t0,
        );
        let rec = &st.recent_notifications[0];
        assert!(rec.actions.is_empty() && rec.server_id.is_none());
        assert_eq!(rec.urls.len(), 1);
    }

    #[test]
    fn hover_pauses_notification_peek() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::PushNotification(note(1, "a")), t0);
        let (cx, cy) = pill_center(&st);
        st.apply(
            IslandCommand::PointerMove(cx, cy),
            t0 + Duration::from_secs(1),
        );
        st.tick(0.016, t0 + Duration::from_secs(30));
        assert!(st.transient.is_some());
        st.apply(IslandCommand::PointerLeave, t0 + Duration::from_secs(30));
        st.tick(0.016, t0 + Duration::from_millis(33_400));
        assert!(st.transient.is_some(), "remaining 3.5 s still pending");
        st.tick(0.016, t0 + Duration::from_millis(33_600));
        assert!(st.transient.is_none());
    }

    #[test]
    fn leaving_late_gets_grace() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::PushNotification(note(1, "a")), t0);
        let (cx, cy) = pill_center(&st);
        st.apply(
            IslandCommand::PointerMove(cx, cy),
            t0 + Duration::from_millis(4400),
        );
        st.apply(IslandCommand::PointerLeave, t0 + Duration::from_secs(10));
        st.tick(0.016, t0 + Duration::from_millis(11_400));
        assert!(st.transient.is_some());
        st.tick(0.016, t0 + Duration::from_millis(11_600));
        assert!(st.transient.is_none());
    }

    #[test]
    fn burst_transient_has_no_buttons() {
        let t0 = Instant::now();
        let mut st = test_state();
        for i in 1..=3 {
            let mut r = note(i, "chat");
            r.urls = vec![existing_file_url()];
            st.apply(IslandCommand::PushNotification(r), t0);
        }
        assert!(matches!(
            st.transient,
            Some((
                TransientEvent::Notification {
                    record_id: None,
                    ..
                },
                _
            ))
        ));
        let (cx, cy) = pill_center(&st);
        st.apply(IslandCommand::PointerMove(cx, cy), t0);
        assert!(st.transient_buttons().is_empty());
        let (w, h, _, _) = st.target_metrics();
        assert_eq!((w, h), (340.0, 52.0));
    }

    #[test]
    fn hovered_alert_with_buttons_grows() {
        let t0 = Instant::now();
        let mut st = test_state();
        let mut r = note(1, "spectacle");
        r.urls = vec![existing_file_url()];
        st.apply(IslandCommand::PushNotification(r), t0);
        let (cx, cy) = pill_center(&st);
        st.apply(IslandCommand::PointerMove(cx, cy), t0);
        assert_eq!(st.transient_buttons().len(), 3);
        let (w, h, _, _) = st.target_metrics();
        assert_eq!((w, h), (340.0, 88.0));
    }

    #[test]
    fn clicking_file_button_sets_pending() {
        let t0 = Instant::now();
        let mut st = test_state();
        let url = existing_file_url();
        let mut r = note(1, "spectacle");
        r.urls = vec![url.clone()];
        st.apply(IslandCommand::PushNotification(r), t0);
        st.handle_hit_action(HitAction::NotificationFile(1, FileOp::Copy), t0);
        match &st.pending_notif_action {
            Some((rec, PendingNotifAction::File { url: u, op })) => {
                assert_eq!((rec.id, u, *op), (1, &url, FileOp::Copy));
            }
            other => panic!("expected a file action, got {other:?}"),
        }
        assert!(st.transient.is_none());
    }

    #[test]
    fn clicking_card_with_default_action_invokes_it() {
        let t0 = Instant::now();
        let mut st = test_state();
        let mut r = note(1, "firefox");
        r.server_id = Some(9);
        r.actions = vec![("default".into(), "Abrir".into())];
        st.apply(IslandCommand::PushNotification(r), t0);
        st.handle_hit_action(HitAction::FocusNotification(1), t0);
        assert!(matches!(
            &st.pending_notif_action,
            Some((_, PendingNotifAction::App { server_id: 9, key })) if key == "default"
        ));
        assert!(st.pending_focus.is_none());
    }

    #[test]
    fn update_notification_replaces_without_alert() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::PushNotification(note(1, "dl")), t0);
        st.transient = None;
        let mut r = note(1, "dl");
        r.summary = "50 %".into();
        r.progress = true;
        st.apply(IslandCommand::UpdateNotification(r), t0);
        assert_eq!(st.recent_notifications.len(), 1);
        assert_eq!(st.recent_notifications[0].summary, "50 %");
        assert!(st.transient.is_none());
    }

    #[test]
    fn update_refreshes_the_visible_alert() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::PushNotification(note(1, "dl")), t0);
        let mut r = note(1, "dl");
        r.summary = "60 %".into();
        st.apply(IslandCommand::UpdateNotification(r), t0);
        match &st.transient {
            Some((TransientEvent::Notification { summary, .. }, _)) => assert_eq!(summary, "60 %"),
            other => panic!("expected the alert, got {other:?}"),
        }
    }

    #[test]
    fn osd_does_not_inherit_paused_alert_time() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::PushNotification(note(1, "a")), t0);
        let (cx, cy) = pill_center(&st);
        st.apply(IslandCommand::PointerMove(cx, cy), t0);
        st.apply(
            IslandCommand::TriggerTransient(
                TransientEvent::Volume {
                    percent: 50,
                    muted: false,
                },
                Duration::from_secs(1),
            ),
            t0,
        );
        st.apply(IslandCommand::PointerLeave, t0);
        st.tick(0.016, t0 + Duration::from_millis(1100));
        assert!(st.transient.is_none());
    }

    #[test]
    fn clicking_an_internal_alert_still_expands() {
        let t0 = Instant::now();
        let mut st = test_state();
        let r = NotificationRecord {
            id: 1,
            app: "USB".into(),
            summary: "Memoria conectada".into(),
            ..Default::default()
        };
        st.apply(IslandCommand::PushNotification(r), t0);
        for i in 1..=30 {
            st.tick(0.016, t0 + Duration::from_millis(16 * i));
        }
        let (cx, cy) = pill_center(&st);
        st.apply(
            IslandCommand::LeftClick(cx, cy),
            t0 + Duration::from_millis(500),
        );
        assert_eq!(st.mode, IslandMode::Expanded);
    }

    fn urgent(id: i64) -> NotificationRecord {
        NotificationRecord {
            urgent: true,
            server_id: Some(id as u32),
            ..note(id, "bateria")
        }
    }

    fn alert_id(st: &IslandState) -> Option<i64> {
        st.alert_record().map(|r| r.id)
    }

    #[test]
    fn urgent_passes_dnd_and_stays_until_handled() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.dnd = true;
        st.apply(IslandCommand::PushNotification(urgent(1)), t0);
        st.tick(0.016, t0 + Duration::from_secs(3600));
        assert_eq!(alert_id(&st), Some(1));
        // Its short-lived sender leaving the bus does not take it away.
        st.apply(
            IslandCommand::NotificationGone {
                server_id: 1,
                closed: false,
            },
            t0,
        );
        assert_eq!(alert_id(&st), Some(1));
        st.handle_hit_action(HitAction::FocusNotification(1), t0);
        assert!(st.transient.is_none());
    }

    #[test]
    fn urgent_returns_after_what_covered_it() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::PushNotification(urgent(1)), t0);
        st.apply(IslandCommand::PushNotification(note(2, "chat")), t0);
        assert_eq!(alert_id(&st), Some(2));
        st.tick(0.016, t0 + Duration::from_secs(5));
        assert_eq!(alert_id(&st), Some(1));
        st.apply(
            IslandCommand::NotificationGone {
                server_id: 1,
                closed: true,
            },
            t0,
        );
        assert!(st.transient.is_none(), "the app closed it");
    }

    #[test]
    fn urgent_waits_for_fullscreen_to_end() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::SetFullscreen(true), t0);
        st.apply(IslandCommand::PushNotification(urgent(1)), t0);
        assert!(st.transient.is_none());
        st.apply(IslandCommand::SetFullscreen(false), t0);
        assert_eq!(alert_id(&st), Some(1));
    }

    #[test]
    fn news_alert_again_but_progress_does_not() {
        let t0 = Instant::now();
        let mut st = test_state();
        let with = |body: &str| NotificationRecord {
            body: body.into(),
            ..note(1, "chat")
        };
        st.apply(IslandCommand::PushNotification(with("Copiando 10 %")), t0);
        st.tick(0.016, t0 + Duration::from_secs(5));
        assert!(st.transient.is_none());
        st.apply(IslandCommand::UpdateNotification(with("Copiando 55 %")), t0);
        assert!(st.transient.is_none());
        st.apply(
            IslandCommand::UpdateNotification(with("Copia terminada")),
            t0,
        );
        assert_eq!(alert_id(&st), Some(1));
    }

    #[test]
    fn dismissing_tells_the_apps() {
        let t0 = Instant::now();
        let mut st = test_state();
        for id in 1..=3 {
            st.apply(IslandCommand::PushNotification(urgent(id)), t0);
        }
        st.handle_hit_action(HitAction::DismissNotification(3), t0);
        assert_eq!(st.pending_notif_close, vec![3]);
        assert_eq!(alert_id(&st), Some(2), "the next urgent one shows");
        st.handle_hit_action(HitAction::ClearNotifications, t0);
        assert_eq!(st.pending_notif_close, vec![3, 2, 1]);
    }

    #[test]
    fn folded_alert_opens_the_list_and_internal_one_its_text() {
        let t0 = Instant::now();
        let mut st = test_state();
        for i in 1..=3 {
            st.apply(IslandCommand::PushNotification(note(i, "chat")), t0);
        }
        let (cx, cy) = pill_center(&st);
        st.apply(IslandCommand::LeftClick(cx, cy), t0);
        assert_eq!(
            (st.mode, st.active_tab, st.notif_open),
            (IslandMode::Expanded, ExpandedTab::Notifications, None)
        );
        st.apply(IslandCommand::ToggleExpand, t0);
        st.apply(IslandCommand::ShowNotification(2), t0);
        assert_eq!((st.mode, st.notif_open), (IslandMode::Expanded, Some(2)));
        st.apply(IslandCommand::Escape, t0);
        assert_eq!(st.notif_open, None);
    }

    #[test]
    fn wraps_words_within_limits() {
        assert_eq!(wrap_words("uno dos tres", 7, 3), vec!["uno dos", "tres"]);
        assert_eq!(wrap_words("abcdefgh ij", 4, 3), vec!["abcd", "efgh", "ij"]);
        assert_eq!(
            wrap_words("uno dos tres cuatro", 7, 2),
            vec!["uno dos", "tres…"]
        );
        assert_eq!(wrap_words("abcdefgh", 4, 1), vec!["abc…"]);
        assert!(wrap_words("  ", 4, 2).is_empty());
    }

    #[test]
    fn link_and_reply_buttons() {
        let mut r = urgent(1);
        r.link = Some("https://a.io".into());
        r.reply_placeholder = Some("…".into());
        r.actions = vec![
            ("inline-reply".into(), "Reply".into()),
            ("read".into(), "Leído".into()),
        ];
        let labels = |r: &NotificationRecord| -> Vec<String> {
            let buttons = notification_buttons(r, |_| true);
            buttons.into_iter().map(|b| b.label).collect()
        };
        assert_eq!(labels(&r), ["Responder", "Leído", "Abrir enlace"]);
        r.server_id = None;
        assert_eq!(labels(&r), ["Abrir enlace"]);
    }

    #[test]
    fn reply_is_written_sent_and_cancelled() {
        let t0 = Instant::now();
        let mut st = test_state();
        let mut r = urgent(1);
        r.urgent = false;
        r.reply_placeholder = Some("…".into());
        st.apply(IslandCommand::PushNotification(r), t0);
        st.handle_hit_action(HitAction::NotificationReply(1), t0);
        st.tick(0.016, t0 + Duration::from_secs(60));
        assert_eq!(alert_id(&st), Some(1), "stays while writing");
        assert!(!st.apply(IslandCommand::SubmitInput, t0), "empty: not sent");
        st.apply(IslandCommand::TextInput("voyy".into()), t0);
        st.apply(IslandCommand::Backspace, t0);
        // Another alert does not cover it.
        st.apply(IslandCommand::PushNotification(note(2, "chat")), t0);
        assert_eq!(alert_id(&st), Some(1));
        st.apply(IslandCommand::SubmitInput, t0);
        assert!(matches!(
            &st.pending_notif_action,
            Some((_, PendingNotifAction::Reply { server_id: 1, text })) if text == "voy"
        ));
        assert!(st.reply.is_none());

        st.pending_notif_action = None;
        st.handle_hit_action(HitAction::NotificationReply(1), t0);
        st.apply(IslandCommand::TextInput("no".into()), t0);
        st.apply(IslandCommand::Escape, t0);
        assert!(st.reply.is_none() && st.pending_notif_action.is_none());

        st.handle_hit_action(HitAction::NotificationReply(1), t0);
        st.apply(
            IslandCommand::NotificationGone {
                server_id: 1,
                closed: false,
            },
            t0,
        );
        assert!(st.reply.is_none(), "nobody left to receive it");
    }

    fn ask(id: u64, detail: &str) -> PermissionAsk {
        PermissionAsk {
            id,
            title: "Claude Code · isle".into(),
            verb: "Quiere ejecutar".into(),
            detail: detail.into(),
            complete: true,
            ..Default::default()
        }
    }

    #[test]
    fn permission_waits_for_an_explicit_settled_click() {
        let t0 = Instant::now();
        let late = t0 + Duration::from_millis(600);
        let allow = |id| HitAction::Permission(id, PermissionAnswer::Allow);
        let mut st = test_state();
        st.apply(IslandCommand::AskPermission(ask(1, "ls")), t0);
        st.apply(IslandCommand::AskPermission(ask(2, "rm x")), t0);
        assert!(!st.handle_hit_action(allow(1), t0 + Duration::from_millis(400)));
        assert!(!st.handle_hit_action(allow(2), late), "not the one shown");
        st.tick(0.016, t0 + Duration::from_secs(3600));
        assert!(st.permission_visible() && st.pending_permissions.is_empty());
        st.last_now = late;
        assert!(st.handle_hit_action(allow(1), late));
        assert_eq!(st.pending_permissions, vec![(1, PermissionAnswer::Allow)]);
        // The next one takes its place and needs its own settled click.
        assert!(st.permission_visible());
        assert!(!st.handle_hit_action(allow(2), late));
        st.apply(IslandCommand::WithdrawPermission(2), late);
        assert!(st.transient.is_none());
    }

    #[test]
    fn clicking_the_permission_text_never_grants_it() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::AskPermission(ask(1, "ls")), t0);
        for i in 1..=60 {
            st.tick(0.016, t0 + Duration::from_millis(16 * i));
        }
        let (cx, cy) = pill_center(&st);
        st.apply(
            IslandCommand::LeftClick(cx, cy),
            t0 + Duration::from_secs(1),
        );
        assert_eq!(
            st.pending_permissions,
            vec![(1, PermissionAnswer::Terminal)]
        );
    }

    #[test]
    fn long_permission_needs_reading_to_the_end() {
        let t0 = Instant::now();
        let late = t0 + Duration::from_secs(5);
        let mut st = test_state();
        let long = "x".repeat(PERMISSION_COLS * (PERMISSION_LINES + 2));
        st.apply(IslandCommand::AskPermission(ask(1, &long)), t0);
        let allow = HitAction::Permission(1, PermissionAnswer::Allow);
        assert!(!st.handle_hit_action(allow, late));
        st.apply(IslandCommand::Scroll(1.0), t0);
        assert!(!st.permission_allowable());
        st.apply(IslandCommand::Scroll(1.0), t0);
        assert!(st.handle_hit_action(allow, late));

        let cut = PermissionAsk {
            complete: false,
            ..ask(2, "ls")
        };
        st.apply(IslandCommand::AskPermission(cut), t0);
        assert!(!st.permission_allowable(), "part of it is missing");
    }

    #[test]
    fn permission_survives_osd_and_other_alerts() {
        let t0 = Instant::now();
        let mut st = test_state();
        st.apply(IslandCommand::PushNotification(note(1, "chat")), t0);
        st.apply(IslandCommand::AskPermission(ask(1, "ls")), t0);
        assert!(st.permission_visible(), "covers a plain alert");
        st.apply(IslandCommand::PushNotification(note(2, "chat")), t0);
        assert!(st.permission_visible());
        st.apply(
            IslandCommand::TriggerTransient(
                TransientEvent::Brightness { percent: 5 },
                Duration::from_secs(1),
            ),
            t0,
        );
        st.tick(0.016, t0 + Duration::from_secs(2));
        assert!(st.permission_visible());
    }

    #[test]
    fn literal_wrap_hides_nothing() {
        assert_eq!(wrap_literal("a  b", 10), vec!["a  b"]);
        assert_eq!(wrap_literal("ab\ncd", 10), vec!["ab¶", "cd"]);
        assert_eq!(wrap_literal("abcdef", 4), vec!["abcd", "ef"]);
        assert_eq!(
            wrap_literal("a\u{202e}b\u{1b}", 30),
            vec!["a\\u{202e}b\\u{1b}"]
        );
        assert_eq!(wrap_literal("日本語", 4), vec!["日本", "語"]);
    }

    #[test]
    fn jobs_show_until_they_end() {
        let t0 = Instant::now();
        let mut st = test_state();
        let job = Job {
            id: 3,
            percent: 10,
            ..Default::default()
        };
        st.apply(IslandCommand::UpdateJob(job.clone()), t0);
        assert_eq!(st.mode, IslandMode::Compact);
        st.apply(IslandCommand::UpdateJob(Job { percent: 50, ..job }), t0);
        assert_eq!((st.jobs.len(), st.jobs[0].percent), (1, 50));
        st.handle_hit_action(HitAction::Job(3, JobOp::Cancel), t0);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::Job(3, JobOp::Cancel)]
        );
        st.apply(IslandCommand::EndJob(3), t0);
        assert_eq!(st.mode, IslandMode::Idle);
    }

    #[test]
    fn file_urls_survive_a_round_trip() {
        for path in ["/a b/ñ%20#?.png", "/mnt/Imágenes/x.jpg"] {
            assert_eq!(file_url_path(&path_file_url(path)).as_deref(), Some(path));
        }
        assert!(is_picture("/a/B.PNG") && !is_picture("/a/png"));
    }

    #[test]
    fn pictures_can_be_edited_and_trashed() {
        let mut r = note(1, "spectacle");
        r.urls = vec!["file:///x/c.png".into()];
        let labels = |r: &NotificationRecord| -> Vec<String> {
            let buttons = notification_buttons(r, |_| true);
            buttons.into_iter().map(|b| b.label).collect()
        };
        assert_eq!(labels(&r), ["Copiar", "Editar", "Carpeta", "Borrar"]);
        r.urls = vec!["file:///x/c.zip".into()];
        assert_eq!(labels(&r), ["Copiar", "Abrir", "Carpeta"]);
    }

    #[test]
    fn quick_add_saves_closes_and_says_when() {
        let mut st = test_state();
        let t0 = Instant::now();
        assert!(st.apply(IslandCommand::QuickAdd, t0));
        assert!(st.task_input_focused && st.active_tab == ExpandedTab::Tasks);
        st.apply(IslandCommand::TextInput("agua cada 2 horas".into()), t0);
        assert!(st.task_input_when().is_some());
        st.apply(IslandCommand::SubmitInput, t0);
        assert!(matches!(
            &st.pending_task_mutations[..],
            [TaskMutation::Add(r)] if r.title == "agua" && r.repeat.is_some()
        ));
        assert!(st.mode == IslandMode::Transient && !st.task_input_focused);
        // Again closes it, and one Esc is enough.
        for close in [IslandCommand::QuickAdd, IslandCommand::Escape] {
            st.apply(IslandCommand::QuickAdd, t0);
            assert!(st.mode == IslandMode::Expanded);
            st.apply(close, t0);
            assert!(st.mode != IslandMode::Expanded && !st.task_input_focused);
        }
    }

    #[test]
    fn a_reminder_stays_until_handled() {
        let mut st = test_state();
        st.dnd = true;
        let t0 = Instant::now();
        let rang = NotificationRecord {
            task: Some(9),
            ..urgent(1)
        };
        st.apply(IslandCommand::PushNotification(rang.clone()), t0);
        assert_eq!(alert_id(&st), Some(1));
        let labels: Vec<String> = st.buttons_of(&rang).into_iter().map(|b| b.label).collect();
        assert_eq!(labels, ["Hecho", "10 min", "1 h", "Mañana"]);
        st.handle_hit_action(HitAction::Snooze(1, Snooze::Hour), t0);
        assert_eq!(st.pending_snoozes.len(), 1);
        assert_ne!(alert_id(&st), Some(1));

        st.apply(
            IslandCommand::PushNotification(NotificationRecord { id: 2, ..rang }),
            t0,
        );
        st.handle_hit_action(HitAction::ReminderDone(2), t0);
        assert_eq!(st.pending_task_mutations, [TaskMutation::Complete(9)]);
        assert_ne!(alert_id(&st), Some(2));
    }

    #[test]
    fn any_notification_can_be_put_off() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.apply(IslandCommand::PushNotification(note(1, "Chat")), t0);
        let (x, y) = pill_center(&st);
        st.apply(IslandCommand::PointerEnter(x, y), t0);
        assert!(st.transient_buttons().is_empty());
        st.handle_hit_action(HitAction::SnoozeMenu(1), t0);
        assert_eq!(st.transient_buttons().len(), 3);
        st.apply(IslandCommand::PointerLeave, t0);
        assert!(st.snoozing.is_none());
    }

    #[test]
    fn power_buttons_need_holding() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.apply(IslandCommand::OpenTab(ExpandedTab::Control), t0);
        let pill = st.current_pill();
        let (x, y) = (pill.x + 20.0, pill.y + 20.0);
        let button = |op| HitTarget {
            x,
            y,
            width: 10.0,
            height: 10.0,
            action: HitAction::Session(op),
        };
        st.hit_targets = vec![button(SessionOp::PowerOff)];
        // Let go too soon, or slipped off it.
        for stop in [
            IslandCommand::LeftRelease,
            IslandCommand::PointerMove(x - 9.0, y),
        ] {
            st.apply(IslandCommand::LeftClick(x + 1.0, y + 1.0), t0);
            st.tick(0.0, t0 + Duration::from_millis(500));
            st.apply(stop, t0 + Duration::from_millis(600));
            st.tick(0.0, t0 + Duration::from_secs(5));
            assert!(st.pending_controls.is_empty());
        }
        st.apply(IslandCommand::LeftClick(x + 1.0, y + 1.0), t0);
        st.tick(0.0, t0 + Duration::from_millis(1010));
        assert_eq!(
            st.pending_controls,
            [ControlAction::Session(SessionOp::PowerOff)]
        );
        assert!(st.mode != IslandMode::Expanded);

        st.pending_controls.clear();
        st.apply(IslandCommand::OpenTab(ExpandedTab::Control), t0);
        st.hit_targets = vec![button(SessionOp::Lock)];
        st.apply(IslandCommand::LeftClick(x + 1.0, y + 1.0), t0);
        assert_eq!(
            st.pending_controls,
            [ControlAction::Session(SessionOp::Lock)]
        );
    }

    #[test]
    fn right_click_schedules_turning_off() {
        let now = crate::clock::now();
        let mut at = None;
        let mut minutes = Vec::new();
        for _ in 0..4 {
            at = next_power_off(at, now);
            minutes.push(at.map(|at| (at - now).num_seconds() / 60 + i64::from(now.second() > 0)));
        }
        assert_eq!(minutes, [Some(30), Some(60), Some(120), None]);
    }

    #[test]
    fn arrows_walk_the_buttons() {
        let mut st = test_state();
        let t0 = Instant::now();
        st.apply(IslandCommand::OpenTab(ExpandedTab::Notifications), t0);
        let pill = st.current_pill();
        let at = |dx: f32, dy: f32, action| HitTarget {
            x: pill.x + dx,
            y: pill.y + dy,
            width: 10.0,
            height: 10.0,
            action,
        };
        st.hit_targets = vec![
            at(0.0, 0.0, HitAction::SelectTab(ExpandedTab::Usage)),
            at(20.0, 20.0, HitAction::FocusNotification(1)),
            at(60.0, 22.0, HitAction::ToggleDnd),
            at(20.0, 40.0, HitAction::FocusNotification(2)),
        ];
        let on = |st: &IslandState| st.key_target().map(|t| t.action);
        st.apply(IslandCommand::Arrow(0, 1), t0);
        assert_eq!(on(&st), Some(HitAction::FocusNotification(1)));
        st.apply(IslandCommand::Arrow(1, 0), t0);
        assert_eq!(on(&st), Some(HitAction::ToggleDnd));
        st.apply(IslandCommand::SubmitInput, t0);
        assert!(st.dnd);
        st.apply(IslandCommand::Arrow(-1, 0), t0);
        st.apply(IslandCommand::Arrow(0, 1), t0);
        assert_eq!(on(&st), Some(HitAction::FocusNotification(2)));
        st.apply(IslandCommand::DeleteFocused, t0);
        assert_eq!(
            st.pending_notification_mutations.last(),
            Some(&NotificationMutation::Delete(2))
        );

        st.apply(IslandCommand::StepTab(-1), t0);
        assert!(st.active_tab == ExpandedTab::Control && st.key_target().is_none());
        st.apply(IslandCommand::StepTab(-1), t0);
        assert_eq!(st.active_tab, ExpandedTab::Usage);
    }

    fn clip(index: i32, text: &str, pinned: bool) -> ClipboardEntry {
        ClipboardEntry {
            index,
            kind: ClipboardKind::Text,
            preview: text.into(),
            search: fold(text).into(),
            flavor: crate::clip::flavor(text),
            pinned,
            full: true,
        }
    }

    #[test]
    fn typing_searches_the_clipboard_and_enter_copies() {
        let mut st = test_state();
        let t0 = Instant::now();
        let mut items: Vec<_> = (0..8).map(|i| clip(i, "relleno", false)).collect();
        items.push(clip(20, "Código postal", true));
        items.push(clip(21, "https://kde.org/codigo", false));
        st.apply(IslandCommand::UpdateClipboard(items), t0);
        st.apply(IslandCommand::OpenTab(ExpandedTab::Clipboard), t0);
        st.apply(IslandCommand::TextInput("codigo".into()), t0);
        let found =
            |st: &IslandState| -> Vec<i32> { st.visible_clips().iter().map(|e| e.index).collect() };
        assert_eq!(found(&st), [20, 21]);
        st.apply(IslandCommand::Move(1), t0);
        st.apply(IslandCommand::Move(1), t0);
        st.apply(IslandCommand::Move(1), t0);
        // Esc clears the search first, and only then closes.
        st.apply(IslandCommand::Escape, t0);
        assert!(st.mode == IslandMode::Expanded && st.clip_query.is_empty());

        for _ in 0..6 {
            st.apply(IslandCommand::Move(1), t0);
        }
        assert_eq!((st.clip_cursor, st.clip_scroll), (Some(5), 2));
        st.apply(IslandCommand::TextInput("postal".into()), t0);
        st.apply(IslandCommand::SubmitInput, t0);
        assert_eq!(st.pending_clipboard_select, Some(20));
        assert!(st.mode != IslandMode::Expanded && st.clip_query.is_empty());
    }

    #[test]
    fn clearing_keeps_the_pinned() {
        let mut st = test_state();
        let t0 = Instant::now();
        let items = vec![clip(1, "uno", false), clip(2, "dos", true)];
        st.apply(IslandCommand::UpdateClipboard(items), t0);
        st.handle_hit_action(HitAction::ClearClipboard, t0);
        assert_eq!(st.clipboard_items.len(), 2);
        st.handle_hit_action(HitAction::ClearClipboard, t0);
        assert_eq!(st.clipboard_items.len(), 1);
        assert_eq!(
            clip(1, "https://kde.org", false).ops(),
            [ClipOp::Open, ClipOp::Qr]
        );
    }

    #[test]
    fn files_open_on_click_and_leave_when_dragged() {
        let mut st = test_state();
        let t0 = Instant::now();
        let file = |name: &str, tray| FileCard {
            url: format!("file:///{name}"),
            name: name.into(),
            detail: String::new(),
            tray,
            image: TrayIcon::None,
        };
        st.apply(IslandCommand::OpenFiles, t0);
        assert!(st.pending_files_list);
        let files = vec![file("a", true), file("b", true), file("Índice", false)];
        st.apply(IslandCommand::UpdateFiles(files), t0);
        let pill = st.current_pill();
        let (x, y) = (pill.x + 20.0, pill.y + 20.0);
        let target = |action| HitTarget {
            x,
            y,
            width: 8.0,
            height: 8.0,
            action,
        };

        st.hit_targets = vec![target(HitAction::File(2, FileCardOp::Open))];
        st.apply(IslandCommand::LeftClick(x + 1.0, y + 1.0), t0);
        st.apply(IslandCommand::PointerMove(x + 3.0, y + 1.0), t0);
        assert!(st.pending_drag.is_none() && st.pending_file_ops.is_empty());
        st.apply(IslandCommand::LeftRelease, t0);
        let opened = (vec!["file:///Índice".to_string()], FileCardOp::Open);
        assert_eq!(st.pending_file_ops, [opened]);
        assert!(st.mode != IslandMode::Expanded);

        st.apply(IslandCommand::OpenFiles, t0);
        st.hit_targets = vec![target(HitAction::TrayAll)];
        st.apply(IslandCommand::LeftClick(x + 1.0, y + 1.0), t0);
        st.apply(IslandCommand::PointerMove(x + 40.0, y + 90.0), t0);
        let both = vec!["file:///a".to_string(), "file:///b".to_string()];
        assert_eq!(st.pending_drag, Some(both));
        st.apply(IslandCommand::LeftRelease, t0);
        assert_eq!(st.pending_file_ops.len(), 1);

        st.apply(IslandCommand::DropHover(true), t0);
        assert!(st.mode == IslandMode::Expanded);
        st.apply(IslandCommand::TextInput("indi".into()), t0);
        assert_eq!(st.visible_files()[0].0, 2);
        st.apply(IslandCommand::DropHover(false), t0);
        assert!(st.mode != IslandMode::Expanded);
    }

    #[test]
    fn networks_subview_lifecycle_password_and_actions() {
        let mut st = test_state();
        let t0 = Instant::now();
        let net = |ssid: &str, saved: bool, sec: WifiSecurity, state: WifiState| {
            crate::control::WifiNetwork {
                ssid: ssid.into(),
                ap_path: format!("/ap/{ssid}"),
                connection_path: saved.then(|| format!("/conn/{ssid}")),
                active_path: (state != WifiState::Idle).then(|| format!("/active/{ssid}")),
                bars: 3,
                strength: 70,
                security: sec,
                state,
            }
        };

        // Opening Networks directly from status icon emits NetworkWatch(true).
        st.apply(IslandCommand::OpenNetworks, t0);
        assert_eq!(st.mode, IslandMode::Expanded);
        assert_eq!(st.active_tab, ExpandedTab::Control);
        assert!(st.network_view);
        assert_eq!(st.pending_controls, vec![ControlAction::NetworkWatch(true)]);
        st.pending_controls.clear();

        st.apply(
            IslandCommand::UpdateNetworkList(NetworkList {
                wifi_available: true,
                wifi_enabled: true,
                scanning: false,
                wired: None,
                wifi: vec![
                    net("Casa", true, WifiSecurity::Psk, WifiState::Connected),
                    net("Oficina", true, WifiSecurity::Psk, WifiState::Idle),
                    net("Cafe", false, WifiSecurity::Psk, WifiState::Idle),
                    net("Corp", false, WifiSecurity::Enterprise, WifiState::Idle),
                    net("Libre", false, WifiSecurity::Open, WifiState::Idle),
                ],
            }),
            t0,
        );

        // Scrolling works over the network list.
        assert!(st.apply(IslandCommand::Scroll(1.0), t0));
        assert_eq!(st.network_scroll, 1);
        assert!(st.apply(IslandCommand::Scroll(-1.0), t0));
        assert_eq!(st.network_scroll, 0);

        // Clicking a saved network connects immediately without password prompt.
        st.handle_hit_action(HitAction::WifiRow(1), t0);
        assert!(st.network_password.is_none());
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::WifiConnect {
                ssid: "Oficina".into(),
                ap_path: "/ap/Oficina".into(),
                connection_path: Some("/conn/Oficina".into()),
                security: WifiSecurity::Psk,
                password: None,
            }]
        );
        st.pending_controls.clear();

        // Clicking Enterprise shows a friendly hint instead of password bar.
        st.handle_hit_action(HitAction::WifiRow(3), t0);
        assert!(st.network_password.is_none());
        assert!(
            st.network_error
                .as_deref()
                .is_some_and(|e| e.contains("Ajustes"))
        );

        // Clicking an unsaved PSK network opens the inline password bar.
        st.handle_hit_action(HitAction::WifiRow(2), t0);
        assert_eq!(
            st.network_password.as_ref().map(|p| p.ssid.as_str()),
            Some("Cafe")
        );
        st.apply(IslandCommand::TextInput("1234".into()), t0);
        st.apply(IslandCommand::SubmitInput, t0);
        assert_eq!(st.network_error.as_deref(), Some("Mínimo 8 caracteres"));
        assert!(st.pending_controls.is_empty());

        st.apply(IslandCommand::TextInput("5678".into()), t0);
        st.apply(IslandCommand::SubmitInput, t0);
        assert!(st.network_password.is_none());
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::WifiConnect {
                ssid: "Cafe".into(),
                ap_path: "/ap/Cafe".into(),
                connection_path: None,
                security: WifiSecurity::Psk,
                password: Some("12345678".into()),
            }]
        );
        st.pending_controls.clear();

        // Disconnect and forget emit their corresponding actions.
        st.handle_hit_action(HitAction::WifiDisconnect(0), t0);
        st.handle_hit_action(HitAction::WifiForget(1), t0);
        assert_eq!(
            st.pending_controls,
            vec![
                ControlAction::NetworkDisconnect("/active/Casa".into()),
                ControlAction::NetworkForget("/conn/Oficina".into()),
            ]
        );
        st.pending_controls.clear();

        // First Escape returns to Control and emits NetworkWatch(false).
        st.apply(IslandCommand::Escape, t0);
        assert_eq!(st.mode, IslandMode::Expanded);
        assert!(!st.network_view);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::NetworkWatch(false)]
        );
        st.pending_controls.clear();

        // Right-clicking OpenNetworks opens kcm_networkmanagement.
        st.hit_targets = vec![HitTarget {
            x: 50.0,
            y: 50.0,
            width: 80.0,
            height: 40.0,
            action: HitAction::OpenNetworks,
        }];
        st.apply(IslandCommand::RightClick(60.0, 60.0), t0);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::OpenSettings("kcm_networkmanagement")]
        );
    }

    #[test]
    fn bluetooth_subview_lifecycle_and_actions() {
        use crate::control::{BluetoothDevice, BluetoothDeviceKind};
        let mut st = test_state();
        let t0 = Instant::now();
        let dev = |name: &str, paired: bool, state: BluetoothDeviceState| BluetoothDevice {
            path: format!("/org/bluez/hci0/{name}"),
            name: name.into(),
            kind: BluetoothDeviceKind::Audio,
            paired,
            state,
            battery: (state == BluetoothDeviceState::Connected).then_some(80),
        };

        st.apply(IslandCommand::OpenTab(ExpandedTab::Control), t0);
        st.handle_hit_action(HitAction::OpenBluetooth, t0);
        assert!(st.bluetooth_view);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::BluetoothWatch(true)]
        );
        st.pending_controls.clear();

        st.apply(
            IslandCommand::UpdateBluetoothList(BluetoothList {
                available: true,
                powered: true,
                scanning: false,
                devices: vec![
                    dev("WH-1000XM5", true, BluetoothDeviceState::Connected),
                    dev("MX Master", true, BluetoothDeviceState::Idle),
                    dev("JBL Flip", false, BluetoothDeviceState::Idle),
                    dev("Teclado", true, BluetoothDeviceState::Idle),
                    dev("Mando", false, BluetoothDeviceState::Idle),
                ],
            }),
            t0,
        );

        assert!(st.apply(IslandCommand::Scroll(1.0), t0));
        assert_eq!(st.bluetooth_scroll, 1);

        // Connecting paired vs unpaired devices emits the right paired flag.
        st.handle_hit_action(HitAction::BluetoothRow(1), t0);
        st.handle_hit_action(HitAction::BluetoothRow(2), t0);
        st.handle_hit_action(HitAction::BluetoothDisconnect(0), t0);
        st.handle_hit_action(HitAction::BluetoothForget(3), t0);
        assert_eq!(
            st.pending_controls,
            vec![
                ControlAction::BluetoothConnect {
                    path: "/org/bluez/hci0/MX Master".into(),
                    paired: true,
                },
                ControlAction::BluetoothConnect {
                    path: "/org/bluez/hci0/JBL Flip".into(),
                    paired: false,
                },
                ControlAction::BluetoothDisconnect("/org/bluez/hci0/WH-1000XM5".into()),
                ControlAction::BluetoothForget("/org/bluez/hci0/Teclado".into()),
            ]
        );
        st.pending_controls.clear();

        // First Escape returns to Control and stops discovery.
        st.apply(IslandCommand::Escape, t0);
        assert_eq!(st.mode, IslandMode::Expanded);
        assert!(!st.bluetooth_view);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::BluetoothWatch(false)]
        );
        st.pending_controls.clear();

        // Right-clicking OpenBluetooth opens kcm_bluetooth.
        st.hit_targets = vec![HitTarget {
            x: 50.0,
            y: 50.0,
            width: 80.0,
            height: 40.0,
            action: HitAction::OpenBluetooth,
        }];
        st.apply(IslandCommand::RightClick(60.0, 60.0), t0);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::OpenSettings("kcm_bluetooth")]
        );
        st.pending_controls.clear();

        // Collapse closes the island in one shot even from inside a subview (e.g. click outside).
        st.apply(IslandCommand::OpenNetworks, t0);
        st.pending_controls.clear();
        assert!(st.apply(IslandCommand::Collapse, t0));
        assert_ne!(st.mode, IslandMode::Expanded);
        assert!(!st.network_view);
        assert_eq!(
            st.pending_controls,
            vec![ControlAction::NetworkWatch(false)]
        );
    }
}
