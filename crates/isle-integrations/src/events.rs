use isle_core::{
    AgyUsageState, BatteryStatus, BluetoothList, BluetoothStatus, ClipboardEntry, Job, MenuNode,
    NetworkList, NetworkStatus, NightLightStatus, NotificationRecord, PhoneStatus,
    PowerProfileStatus, RecordingStatus, TrayIcon, TrayItem, UsbDrive, WifiSecurity,
};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum SystemEvent {
    ConfigOrThemeChanged,
    Network(NetworkStatus),
    NetworkList(NetworkList),
    NetworkError {
        message: String,
        retry_password_for: Option<(String, String, WifiSecurity)>,
    },
    /// Keyboard layout short names and the current index.
    KeyboardLayouts {
        layouts: Vec<String>,
        current: usize,
    },
    Phone(Option<PhoneStatus>),
    /// Minutes to empty (discharging) or to full (charging).
    BatteryTime(Option<u32>),
    Usb(Vec<UsbDrive>),
    /// Program that has a camera open.
    CameraInUse(Option<String>),
    /// KDE activities as (id, name) and the current activity id.
    Activities {
        list: Vec<(String, String)>,
        current: String,
    },
    Tray(Vec<TrayItem>),
    /// Menu of a tray item (`None`: it has none or it failed).
    TrayMenu {
        key: String,
        menu: Option<MenuNode>,
    },
    /// A tray item switched to `NeedsAttention` (its title).
    TrayAttention(String),
    Bluetooth(Option<BluetoothStatus>),
    BluetoothList(BluetoothList),
    BluetoothError(String),
    NightLight(Option<NightLightStatus>),
    PowerProfile(Option<PowerProfileStatus>),
    Volume {
        percent: u8,
        muted: bool,
        show_osd: bool,
    },
    /// Audio output devices as (name, description) and the default sink's name.
    AudioOutputs {
        outputs: Vec<(String, String)>,
        default: String,
    },
    MicActive(Option<String>),
    MicMute {
        muted: bool,
        show_osd: bool,
    },
    Brightness {
        percent: u8,
        show_osd: bool,
    },
    Battery {
        status: BatteryStatus,
        show_osd: bool,
    },
    Notification {
        /// Everything but the history id and time, which the app thread assigns.
        record: Box<NotificationRecord>,
        /// Updates the notification with this `server_id` instead of adding one.
        replaces: bool,
    },
    /// The thumbnail of a notification's attached picture finished loading.
    NotificationImage {
        server_id: u32,
        image: TrayIcon,
    },
    /// The app behind this server id left the bus, or it was `closed`: its actions are dead.
    NotificationGone {
        server_id: u32,
        closed: bool,
    },
    /// No app could be opened for this notification (history id).
    LaunchFailed(i64),
    InfoToast {
        title: String,
        failed: bool,
        subtitle: String,
    },
    /// A file copy started or moved on.
    Job(Job),
    JobEnded {
        id: u32,
        cancelled: bool,
        error: Option<String>,
    },
    /// A browser finished downloading this file.
    Downloaded(Box<NotificationRecord>),
    /// Something isle itself has to say.
    Notice(Box<NotificationRecord>),
    /// Wireless devices with their own battery.
    Gadgets(Vec<isle_core::Gadget>),
    KeepAwake(bool),
    /// One of `shortcut::Shortcut` was pressed.
    Shortcut(crate::shortcut::Shortcut),
    /// Text read from a picture; `code` if it was in a QR or bar code.
    Qr(isle_core::QrCode),
    FilesListed(Vec<isle_core::FileCard>),
    /// What was dropped on the island (`text/uri-list`); empty if it could not be read.
    Dropped(Vec<u8>),
    Scanned {
        text: String,
        code: bool,
    },
    ClipboardUpdated(Vec<ClipboardEntry>),
    AgyUsageUpdated(AgyUsageState),
    RecorderUpdated {
        recording: Option<RecordingStatus>,
        obs_connected: bool,
        gsr_available: bool,
    },
}

pub type EventSink = Arc<dyn Fn(SystemEvent) + Send + Sync>;
