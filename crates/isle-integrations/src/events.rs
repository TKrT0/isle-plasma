use isle_core::{
    AgyUsageState, BatteryStatus, BluetoothStatus, ClipboardEntry, MenuNode, NetworkStatus,
    NightLightStatus, PhoneStatus, PowerProfileStatus, RecordingStatus, TrayItem, UsbDrive,
};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum SystemEvent {
    ConfigOrThemeChanged,
    Network(NetworkStatus),
    /// Keyboard layout short names and the current index.
    KeyboardLayouts {
        layouts: Vec<String>,
        current: usize,
    },
    Phone(Option<PhoneStatus>),
    /// Minutes to empty (discharging) or to full (charging).
    BatteryTime(Option<u32>),
    Usb(Vec<UsbDrive>),
    CameraInUse(bool),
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
        app: String,
        summary: String,
        body: String,
        /// `desktop-entry` hint (e.g. `org.kde.dolphin`), used for click-to-focus.
        desktop_entry: Option<String>,
        /// Attached local files (`x-kde-urls`).
        urls: Vec<String>,
        /// App actions (key, label); only when isle is the notification server.
        actions: Vec<(String, String)>,
        /// Id isle's server returned; `None` when another server got the call.
        server_id: Option<u32>,
        /// Updates the notification with this `server_id` instead of adding one.
        replaces: bool,
    },
    /// The app behind this server id left (or closed it): its actions are dead.
    NotificationGone(u32),
    InfoToast {
        title: String,
        failed: bool,
        subtitle: String,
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
