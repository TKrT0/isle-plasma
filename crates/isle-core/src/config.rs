use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreset {
    /// Harmonizes automatically with Punchi Dock (JSON profile, Plasma wallpaper tint & kdeglobals).
    #[default]
    Punchi,
    /// Universal frosted glass without reading Punchi's JSON file.
    Glass,
    /// Solid deep obsidian pill inspired by Apple Dynamic Island.
    Obsidian,
    /// Fully user-defined colors & opacity.
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum IdleMode {
    /// Compact frosted-glass pill always visible at the top center.
    #[default]
    Pill,
    /// Auto-hides when idle; reveals on activity, OSD/notification or top-edge hover.
    Autohide,
}

/// How the pills live with windows at the top of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum WindowMode {
    /// A pill a window covers tucks into a line; resting the pointer on it brings it back.
    #[default]
    Dodge,
    /// A strip is reserved at the top; when a window reaches it the pills melt into a
    /// blurred full-width panel.
    Panel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum LayerKind {
    #[default]
    Overlay,
    Top,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PositionAnchor {
    #[default]
    TopCenter,
    TopLeft,
    TopRight,
    BottomCenter,
    BottomLeft,
    BottomRight,
}

impl PositionAnchor {
    pub fn is_bottom(self) -> bool {
        matches!(
            self,
            Self::BottomCenter | Self::BottomLeft | Self::BottomRight
        )
    }

    pub fn is_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    pub fn is_right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PositionConfig {
    /// Screen anchor: "top-center" | "top-left" | "top-right" | "bottom-center" | "bottom-left" | "bottom-right"
    pub anchor: PositionAnchor,
    /// Ignore other panels' exclusive zones (`exclusive_zone = -1`) so the pill can sit
    /// right at the physical screen edge and overlap a Plasma top bar.
    pub ignore_panels: bool,
    /// Horizontal offset in logical px (negative = left, positive = right).
    pub offset_x: i32,
    /// Vertical offset in logical px from the anchored screen edge (0 = flush at bezel, negative = notch style).
    pub offset_y: i32,
}

impl Default for PositionConfig {
    fn default() -> Self {
        Self {
            anchor: PositionAnchor::TopCenter,
            ignore_panels: true,
            offset_x: 0,
            offset_y: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    /// Target output: "primary" or a connector name (e.g. "DP-1", "eDP-1").
    pub monitor: String,
    pub layer: LayerKind,
    pub exclusive_zone: i32,
    /// Distance in logical px from the top screen edge. None inherits Punchi's edgeMargin.
    pub edge_margin: Option<i32>,
    pub idle_mode: IdleMode,
    /// If true, hovering the pill for hover_expand_ms expands it automatically.
    pub expand_on_hover: bool,
    pub hover_expand_ms: u64,
    pub hide_on_fullscreen: bool,
    pub window_mode: WindowMode,
    /// Height of the reserved strip in panel mode (logical px).
    pub panel_height: i32,
    /// None inherits Punchi's reducedMotion setting.
    pub reduced_motion: Option<bool>,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            monitor: "primary".to_string(),
            layer: LayerKind::Overlay,
            exclusive_zone: 0,
            edge_margin: None,
            idle_mode: IdleMode::Pill,
            expand_on_hover: false,
            hover_expand_ms: 420,
            hide_on_fullscreen: true,
            window_mode: WindowMode::Dodge,
            panel_height: 34,
            reduced_motion: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub preset: ThemePreset,
    /// Read ~/.config/punchi-dock-quickshell.json when preset == "punchi".
    pub sync_punchi: bool,
    /// Extract neutral surface & accent tint from the active KDE Plasma wallpaper.
    pub wallpaper_tint: Option<bool>,
    /// Request native KWin compositor blur (ext_background_effect_manager_v1).
    pub blur: Option<bool>,
    /// Idle/compact surface alpha [0.0..=1.0]. None follows Punchi or preset default.
    pub opacity: Option<f32>,
    /// Expanded panel alpha [0.0..=1.0]. None derives a legible frosted glass value.
    pub expanded_opacity: Option<f32>,
    /// Optional hex override (#RRGGBB).
    pub surface_color: Option<String>,
    /// Optional hex override (#RRGGBB).
    pub accent_color: Option<String>,
    /// Optional hex override (#RRGGBB).
    pub text_color: Option<String>,
    /// Optional hex override (#RRGGBB or #RRGGBBAA).
    pub border_color: Option<String>,
    /// Corner radius when expanded (logical px).
    pub expanded_radius: Option<f32>,
    /// Font family override. None reads ~/.config/kdeglobals.
    pub font_family: Option<String>,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            preset: ThemePreset::Punchi,
            sync_punchi: true,
            wallpaper_tint: None,
            blur: None,
            opacity: None,
            expanded_opacity: None,
            surface_color: None,
            accent_color: None,
            text_color: None,
            border_color: None,
            expanded_radius: None,
            font_family: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulesConfig {
    pub osd: bool,
    pub notifications: bool,
    pub clipboard: bool,
    pub pomodoro: bool,
    pub tasks: bool,
    pub calendar: bool,
    pub usage: bool,
    /// Kept off by default while Punchi Dock handles media/lyrics.
    pub media: bool,
}

impl Default for ModulesConfig {
    fn default() -> Self {
        Self {
            osd: true,
            notifications: true,
            clipboard: true,
            pomodoro: true,
            tasks: true,
            calendar: true,
            usage: true,
            media: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RecorderBackend {
    #[default]
    Auto,
    Obs,
    GpuScreenRecorder,
    Spectacle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationsConfig {
    /// Alert when a window demands attention (apps that send no notifications).
    pub window_attention: bool,
    /// App ids whose attention requests are ignored, e.g. `org.kde.konsole`.
    pub attention_exclude: Vec<String>,
    /// Announce files that finish downloading.
    pub downloads: bool,
    /// Tell when an app in the background uses too much CPU or memory.
    pub heavy_apps: bool,
    /// Keep alerts quiet while an app uses the microphone or the camera.
    pub quiet_in_meetings: bool,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            window_attention: true,
            attention_exclude: Vec::new(),
            downloads: true,
            heavy_apps: true,
            quiet_in_meetings: true,
        }
    }
}

/// Status pill at the top-right corner (network, volume, battery, DND).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusPillConfig {
    pub enabled: bool,
    /// Distance from the right screen edge in logical px.
    pub offset_x: i32,
    /// Tray icons to hide, by StatusNotifierItem id (isle already shows these).
    pub tray_hidden: Vec<String>,
}

impl Default for StatusPillConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            offset_x: 8,
            tray_hidden: vec!["nm-applet".into(), "blueman".into(), "pasystray".into()],
        }
    }
}

/// Workspace pill at the top-left corner (virtual desktops and activities). Even when
/// enabled it only appears with more than one desktop or activity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspacePillConfig {
    pub enabled: bool,
    /// Distance from the left screen edge in logical px.
    pub offset_x: i32,
}

impl Default for WorkspacePillConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            offset_x: 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderConfig {
    pub enabled: bool,
    pub backend: RecorderBackend,
    pub obs_url: String,
    pub obs_password: Option<String>,
    pub output_dir: Option<String>,
    pub fps: u32,
    pub audio: bool,
    pub replay_secs: u32,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            backend: RecorderBackend::Auto,
            obs_url: "ws://127.0.0.1:4455".to_string(),
            obs_password: None,
            output_dir: None,
            fps: 60,
            audio: true,
            replay_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub position: PositionConfig,
    pub theme: ThemeConfig,
    pub modules: ModulesConfig,
    pub notifications: NotificationsConfig,
    pub status_pill: StatusPillConfig,
    pub workspace_pill: WorkspacePillConfig,
    pub recorder: RecorderConfig,
}

pub const DEFAULT_CONFIG_TOML: &str = r##"# Isle — Configuración universal (hot-reload activo)
# Ubicación: ~/.config/isle/config.toml

[general]
monitor = "primary"
layer = "overlay"          # "overlay" | "top"
exclusive_zone = 0
idle_mode = "pill"         # "pill" | "autohide"
expand_on_hover = false
hover_expand_ms = 420
hide_on_fullscreen = true
window_mode = "dodge"          # "dodge": la píldora tapada por una ventana se reduce a una línea (el cursor encima la trae) · "panel": franja reservada arriba; con una ventana pegada, las píldoras se funden en un panel
panel_height = 34              # Alto de la franja en modo "panel" (34 = píldora de 28 + 3 arriba y abajo)
# reduced_motion = false   # Comentado: hereda de Punchi Dock

[position]
# Anclaje: "top-center" | "top-left" | "top-right" | "bottom-center" | "bottom-left" | "bottom-right"
anchor = "top-center"
# true = ignora el espacio reservado de paneles de Plasma (exclusive_zone = -1) para subir hasta el borde físico
ignore_panels = true
offset_x = 0               # Desplazamiento horizontal (px lógicos)
offset_y = 3               # Distancia al borde físico (3 = simétrico a Punchi; 0 = pegado arriba; negativo = tipo notch)

[theme]
preset = "punchi"          # "punchi" | "glass" | "obsidian" | "custom"
sync_punchi = true         # Lee ~/.config/punchi-dock-quickshell.json
# wallpaper_tint = true    # Tinte del wallpaper de Plasma (mismo algoritmo que Punchi)
# blur = true              # Blur nativo de KWin (ext_background_effect_manager_v1)
# opacity = 0.22           # Opacidad en reposo (0.0 .. 1.0)
# expanded_opacity = 0.44  # Opacidad del panel expandido
# surface_color = "#222226"
# accent_color = "#1b91d5"
# text_color = "#eff0f1"
# border_color = "#ffffff24"
# expanded_radius = 18.0
# font_family = "JetBrainsMono Nerd Font"

[modules]
osd = true
notifications = true
clipboard = true
pomodoro = true
tasks = true
calendar = true
usage = true
media = false              # Desactivado por defecto (lo maneja Punchi Dock)

[notifications]
window_attention = true    # Avisar cuando una ventana pide atención (apps sin notificaciones)
attention_exclude = []     # app_id a ignorar, p. ej. ["org.kde.konsole"]
downloads = true           # Avisar al terminar una descarga del navegador (se aplica al reiniciar isle)
heavy_apps = true          # Avisar cuando una app en segundo plano usa demasiada CPU o memoria
quiet_in_meetings = true   # Callar los avisos mientras una app usa el micrófono o la cámara

[status_pill]
enabled = true             # Píldora de estado arriba a la derecha (red, volumen, batería)
offset_x = 8               # Distancia al borde derecho (px lógicos)
tray_hidden = ["nm-applet", "blueman", "pasystray"]  # Iconos de bandeja ocultos (por id)

[workspace_pill]
enabled = true             # Escritorios y actividades arriba a la izquierda (solo si hay más de uno)
offset_x = 8

[recorder]
enabled = true
backend = "auto"           # "auto" | "obs" | "gpu-screen-recorder" | "spectacle"
obs_url = "ws://127.0.0.1:4455"
# obs_password = ""        # Solo si activaste contraseña en OBS -> Herramientas -> obs-websocket
# output_dir = "~/Videos/Isle"
fps = 60
audio = true
replay_secs = 30
"##;

impl Config {
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("isle").join("config.toml"))
    }

    pub fn load_or_create() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };

        if !path.exists() {
            if let Some(parent) = path.parent() {
                if let Err(err) = fs::create_dir_all(parent) {
                    warn!("could not create config dir {}: {err}", parent.display());
                } else if let Err(err) = fs::write(&path, DEFAULT_CONFIG_TOML) {
                    warn!("could not write default config {}: {err}", path.display());
                } else {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
                    }
                    info!("created default config at {}", path.display());
                }
            }
            return Self::default();
        }

        Self::load_from_path(&path)
    }

    pub fn load_from_path(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => match toml::from_str::<Config>(&raw) {
                Ok(cfg) => cfg,
                Err(err) => {
                    warn!("invalid TOML in {}: {err}; using defaults", path.display());
                    Self::default()
                }
            },
            Err(err) => {
                warn!("could not read {}: {err}; using defaults", path.display());
                Self::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_toml_parses_cleanly() {
        let cfg: Config = toml::from_str(DEFAULT_CONFIG_TOML).expect("default config must parse");
        assert_eq!(cfg.theme.preset, ThemePreset::Punchi);
        assert!(cfg.theme.sync_punchi);
        assert!(!cfg.modules.media);
        assert!(cfg.modules.pomodoro);
        assert_eq!(cfg.general.idle_mode, IdleMode::Pill);
    }

    #[test]
    fn partial_toml_overrides_preserve_defaults() {
        let raw = r#"
[theme]
preset = "obsidian"
opacity = 0.92
"#;
        let cfg: Config = toml::from_str(raw).unwrap();
        assert_eq!(cfg.theme.preset, ThemePreset::Obsidian);
        assert_eq!(cfg.theme.opacity, Some(0.92));
        assert!(cfg.modules.osd);
        assert!(!cfg.modules.media);
    }
}
