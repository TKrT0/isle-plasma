//! Control tab (Phase 8.2): quick toggles and sliders that replace the Plasma tray.
//! Services report their state in; user actions go out as [`ControlAction`]s, and a toggle
//! only flips once its service confirms the change.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlTile {
    Wifi,
    Bluetooth,
    NightLight,
    Power,
    Dnd,
    KeepAwake,
}

impl ControlTile {
    /// The tiles on the left, two by two.
    pub const GRID: [Self; 4] = [Self::Wifi, Self::Bluetooth, Self::NightLight, Self::Power];
    /// The round ones beside the power button.
    pub const ICONS: [Self; 2] = [Self::Dnd, Self::KeepAwake];

    /// KDE System Settings module opened by a right click on the tile.
    pub fn settings_module(self) -> &'static str {
        match self {
            Self::Wifi => "kcm_networkmanagement",
            Self::Bluetooth => "kcm_bluetooth",
            Self::Dnd => "kcm_notifications",
            Self::NightLight => "kcm_nightlight",
            Self::Power => "kcm_powerdevilprofilesconfig",
            Self::KeepAwake => "kcm_powerdevilprofilesconfig",
        }
    }
}

/// A file copy or similar in progress, as its app reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    pub id: u32,
    /// What it does: `Copiando`.
    pub title: String,
    /// The file it is on.
    pub detail: String,
    /// `file://` URL of the destination.
    pub dest: Option<String>,
    pub percent: u8,
    pub suspended: bool,
    pub can_cancel: bool,
    pub can_suspend: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobOp {
    Cancel,
    Suspend,
    Resume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slider {
    Volume,
    Brightness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerProfile {
    PowerSaver,
    Balanced,
    Performance,
}

impl PowerProfile {
    pub fn from_dbus(name: &str) -> Option<Self> {
        match name {
            "power-saver" => Some(Self::PowerSaver),
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            _ => None,
        }
    }

    pub fn dbus_name(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PowerSaver => "Ahorro",
            Self::Balanced => "Equilibrado",
            Self::Performance => "Rendimiento",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerProfileStatus {
    pub active: PowerProfile,
    /// Profiles the hardware offers, in saver → performance order.
    pub available: Vec<PowerProfile>,
}

impl PowerProfileStatus {
    /// Next profile in the cycle saver → balanced → performance → saver.
    pub fn next(&self) -> PowerProfile {
        let i = self
            .available
            .iter()
            .position(|p| *p == self.active)
            .unwrap_or(0);
        self.available
            .get((i + 1) % self.available.len().max(1))
            .copied()
            .unwrap_or(PowerProfile::Balanced)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutput {
    pub name: String,
    pub description: String,
}

/// Output after `current` in `outputs` (wrapping), for the Control tab switcher.
pub fn next_audio_output<'a>(outputs: &'a [AudioOutput], current: &str) -> Option<&'a AudioOutput> {
    if outputs.len() < 2 {
        return None;
    }
    let i = outputs
        .iter()
        .position(|o| o.name == current)
        .map_or(0, |i| i + 1);
    outputs.get(i % outputs.len())
}

/// Phone paired through KDE Connect (battery shown in Control).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneStatus {
    /// KDE Connect's id for it.
    pub id: String,
    pub name: String,
    pub percent: u8,
    pub charging: bool,
}

/// What isle asks the phone for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneOp {
    /// Make it ring, to find it.
    Ring,
    /// Files (`file://`) or a link, which opens there.
    Urls(Vec<String>),
    /// Into its clipboard.
    Text(String),
}

/// Removable drive (USB stick, SD card) from UDisks2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbDrive {
    /// UDisks2 block device object path.
    pub key: String,
    pub label: String,
    pub mount_point: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothStatus {
    pub powered: bool,
    /// Names of connected devices.
    pub connected: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BluetoothDeviceKind {
    Audio,
    Mouse,
    Keyboard,
    Gamepad,
    Phone,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BluetoothDeviceState {
    Idle,
    Connecting,
    Connected,
}

/// One Bluetooth device in the Control → Bluetooth subview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothDevice {
    /// BlueZ D-Bus object path (e.g. `/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF`).
    pub path: String,
    pub name: String,
    pub kind: BluetoothDeviceKind,
    pub paired: bool,
    pub state: BluetoothDeviceState,
    /// Battery percentage (0-100) from `org.bluez.Battery1`, if reported.
    pub battery: Option<u8>,
}

/// Snapshot for the Bluetooth subview (populated only while the subview is open).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluetoothList {
    pub available: bool,
    pub powered: bool,
    pub scanning: bool,
    pub devices: Vec<BluetoothDevice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NightLightStatus {
    /// Enabled in System Settings.
    pub enabled: bool,
    /// Paused (by isle or any other app).
    pub inhibited: bool,
    /// Currently tinting the screen.
    pub running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiSecurity {
    Open,
    /// WPA / WPA2 personal (PSK).
    Psk,
    /// WPA3 personal (SAE).
    Sae,
    /// Enterprise (802.1X) — configured in System Settings.
    Enterprise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiState {
    Idle,
    Connecting,
    Connected,
}

/// One Wi-Fi network (deduplicated by SSID) shown in the Networks subview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    /// Strongest AccessPoint D-Bus object path for this SSID.
    pub ap_path: String,
    /// Saved NetworkManager connection object path, if a profile exists.
    pub connection_path: Option<String>,
    /// Active connection object path, if currently connected or connecting.
    pub active_path: Option<String>,
    /// Signal bars (1-4).
    pub bars: u8,
    pub strength: u8,
    pub security: WifiSecurity,
    pub state: WifiState,
}

/// Snapshot for the Networks subview (populated only while the subview is open).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkList {
    pub wifi_available: bool,
    pub wifi_enabled: bool,
    pub scanning: bool,
    /// Active wired connection: `(name, active_connection_path)`.
    pub wired: Option<(String, String)>,
    pub wifi: Vec<WifiNetwork>,
}

/// Inline password prompt for a new protected Wi-Fi network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiPasswordPrompt {
    pub ssid: String,
    pub ap_path: String,
    pub security: WifiSecurity,
    pub input: String,
    pub reveal: bool,
}

/// A user action from the Control tab or the status pill, carried out by the app layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlAction {
    /// Flip Wi-Fi from its live state (read at click time, never from a cached copy).
    ToggleWifi,
    /// Start or stop watching nearby Wi-Fi networks (only active while the Networks view is open).
    NetworkWatch(bool),
    /// Request a fresh Wi-Fi scan from NetworkManager.
    NetworkScan,
    /// Connect to a Wi-Fi network (saved connection, open network, or new PSK/SAE with password).
    WifiConnect {
        ssid: String,
        ap_path: String,
        connection_path: Option<String>,
        security: WifiSecurity,
        password: Option<String>,
    },
    /// Disconnect an active NetworkManager connection by object path.
    NetworkDisconnect(String),
    /// Delete a saved NetworkManager connection by object path.
    NetworkForget(String),
    /// Flip the Bluetooth adapter's power from its live state.
    ToggleBluetooth,
    /// Start or stop watching Bluetooth discovery (only active while the Bluetooth view is open).
    BluetoothWatch(bool),
    /// Request a fresh Bluetooth discovery scan.
    BluetoothScan,
    /// Connect a paired device, or pair + trust + connect a nearby device.
    BluetoothConnect {
        path: String,
        paired: bool,
    },
    /// Disconnect a connected Bluetooth device by D-Bus object path.
    BluetoothDisconnect(String),
    /// Remove (unpair/forget) a saved Bluetooth device by D-Bus object path.
    BluetoothForget(String),
    SetNightLightInhibited(bool),
    SetPowerProfile(PowerProfile),
    SetVolume(u8),
    AdjustVolume(i32),
    /// Make this audio output (PulseAudio sink name) the default.
    SetAudioOutput(String),
    ToggleMute,
    /// Mute or unmute what the apps in a call hear.
    ToggleMicMute,
    Phone(PhoneStatus, PhoneOp),
    SetBrightness(u8),
    /// Switch to this KDE activity (by id).
    SetActivity(String),
    SetKeyboardLayout(u32),
    /// Mount if needed, then open in the file manager (UDisks2 block path).
    OpenUsb(String),
    /// Unmount and power off, so it can be pulled out.
    EjectUsb(String),
    OpenSettings(&'static str),
    /// Keep the screen on and the computer awake, until switched off or isle ends.
    KeepAwake(bool),
    /// Let the user choose a region and copy the text or QR code in it.
    ScanScreen,
    Job(u32, JobOp),
    Session(SessionOp),
}

/// The power buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionOp {
    Lock,
    Suspend,
    Restart,
    PowerOff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GadgetKind {
    Headphones,
    Mouse,
    Keyboard,
    Gamepad,
    Other,
}

/// Wireless device with its own battery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gadget {
    pub name: String,
    pub kind: GadgetKind,
    pub percent: u8,
}

/// Slider value (0-100) for a pointer at `x` over a track starting at `track_x`.
pub fn slider_percent(x: f32, track_x: f32, track_w: f32) -> u8 {
    if track_w <= 0.0 {
        return 0;
    }
    (((x - track_x) / track_w).clamp(0.0, 1.0) * 100.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_profiles_cycle_over_available_ones() {
        let mut st = PowerProfileStatus {
            active: PowerProfile::Balanced,
            available: vec![
                PowerProfile::PowerSaver,
                PowerProfile::Balanced,
                PowerProfile::Performance,
            ],
        };
        assert_eq!(st.next(), PowerProfile::Performance);
        st.active = PowerProfile::Performance;
        assert_eq!(st.next(), PowerProfile::PowerSaver);
        st.available.pop();
        st.active = PowerProfile::Balanced;
        assert_eq!(st.next(), PowerProfile::PowerSaver);
    }

    #[test]
    fn audio_output_switcher_wraps() {
        let out = |n: &str| AudioOutput {
            name: n.into(),
            description: n.into(),
        };
        let list = vec![out("a"), out("b")];
        assert_eq!(next_audio_output(&list, "a").unwrap().name, "b");
        assert_eq!(next_audio_output(&list, "b").unwrap().name, "a");
        assert!(next_audio_output(&list[..1], "a").is_none());
    }

    #[test]
    fn slider_maps_pointer_to_percent() {
        assert_eq!(slider_percent(0.0, 10.0, 100.0), 0);
        assert_eq!(slider_percent(60.0, 10.0, 100.0), 50);
        assert_eq!(slider_percent(500.0, 10.0, 100.0), 100);
    }
}
