use crate::config::{Config, ThemePreset};
use image::GenericImageView;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;
use tracing::debug;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self { a, ..self }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix =
            |a: u8, b: u8| -> u8 { ((a as f32) + ((b as f32) - (a as f32)) * t).round() as u8 };
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }

    pub fn from_hex(input: &str) -> Option<Self> {
        let s = input.trim().strip_prefix('#').unwrap_or(input.trim());
        match s.len() {
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                let a = u8::from_str_radix(&s[6..8], 16).ok()?;
                Some(Self::new(r, g, b, a))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTheme {
    pub preset: ThemePreset,
    pub blur_enabled: bool,
    pub opacity: f32,
    pub expanded_opacity: f32,
    pub edge_margin: i32,
    pub expanded_radius: f32,
    pub reduced_motion: bool,
    pub font_family: String,

    pub surface: Rgba,
    pub expanded_surface: Rgba,
    pub accent: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub border_idle: Rgba,
    pub border_hover: Rgba,
    pub border_active: Rgba,
    pub divider: Rgba,
    pub shadow: Rgba,
    pub chip_bg: Rgba,
    pub chip_hover: Rgba,
    pub positive: Rgba,
    pub warning: Rgba,
    pub negative: Rgba,
    pub translucent: bool,
    pub glass_card: Rgba,
    pub glass_card_hover: Rgba,
    pub glass_button: Rgba,
    pub glass_button_hover: Rgba,
    pub glass_tab_active: Rgba,
    pub glass_segment_active: Rgba,
    pub edge_top: Rgba,
    pub edge_bottom: Rgba,
    pub reminders_orange: Rgba,
    pub calendar_red: Rgba,
    pub calendar_today_bg: Rgba,
    pub signal_green: Rgba,
    pub signal_blue: Rgba,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PunchiProfile {
    dock_background_opacity: Option<f32>,
    dock_background_blur_enabled: Option<bool>,
    dock_wallpaper_tint_enabled: Option<bool>,
    edge_margin: Option<i32>,
    reduced_motion: Option<bool>,
}

#[derive(Debug, Default, Clone)]
pub struct KdePalette {
    pub window_bg: Option<Rgba>,
    pub window_fg: Option<Rgba>,
    pub window_fg_inactive: Option<Rgba>,
    pub selection_bg: Option<Rgba>,
    pub positive: Option<Rgba>,
    pub neutral: Option<Rgba>,
    pub negative: Option<Rgba>,
    pub font_family: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct WallpaperColors {
    pub surface: Rgba,
    pub accent: Rgba,
}

impl ResolvedTheme {
    pub fn resolve(config: &Config) -> Self {
        let config_dir = dirs::config_dir();
        let punchi = if config.theme.preset == ThemePreset::Punchi && config.theme.sync_punchi {
            config_dir
                .as_deref()
                .and_then(|d| load_punchi_profile(&d.join("punchi-dock-quickshell.json")))
        } else {
            None
        };

        let kde = config_dir
            .as_deref()
            .and_then(|d| parse_kdeglobals_file(&d.join("kdeglobals")))
            .unwrap_or_default();

        let wallpaper_tint_enabled =
            config
                .theme
                .wallpaper_tint
                .unwrap_or_else(|| match config.theme.preset {
                    ThemePreset::Punchi => punchi
                        .as_ref()
                        .and_then(|p| p.dock_wallpaper_tint_enabled)
                        .unwrap_or(true),
                    ThemePreset::Glass => true,
                    ThemePreset::Obsidian | ThemePreset::Custom => false,
                });

        let wallpaper = if wallpaper_tint_enabled {
            config_dir
                .as_deref()
                .and_then(|d| {
                    resolve_plasma_wallpaper(&d.join("plasma-org.kde.plasma.desktop-appletsrc"))
                })
                .and_then(|img_path| extract_wallpaper_palette(&img_path))
        } else {
            None
        };

        Self::from_sources(config, punchi.as_ref(), &kde, wallpaper)
    }

    /// Resolves the theme from `config` alone, ignoring Punchi Dock, `kdeglobals` and
    /// the wallpaper, so the result is identical on every machine (render snapshots).
    pub fn resolve_isolated(config: &Config) -> Self {
        Self::from_sources(config, None, &KdePalette::default(), None)
    }

    fn from_sources(
        config: &Config,
        punchi: Option<&PunchiProfile>,
        kde: &KdePalette,
        wallpaper: Option<WallpaperColors>,
    ) -> Self {
        let preset = config.theme.preset;

        let blur_enabled = config.theme.blur.unwrap_or_else(|| match preset {
            ThemePreset::Punchi => punchi
                .and_then(|p| p.dock_background_blur_enabled)
                .unwrap_or(true),
            ThemePreset::Glass | ThemePreset::Custom => true,
            ThemePreset::Obsidian => false,
        });

        // zickrian/isle glass fill: fill [0.03, 0.04, 0.05, 0.22..0.34] with KWin blur behind it.
        let base_opacity = config.theme.opacity.unwrap_or_else(|| match preset {
            ThemePreset::Punchi => punchi
                .and_then(|p| p.dock_background_opacity)
                .map(|v| v.clamp(0.18, 1.0))
                .unwrap_or(0.24),
            ThemePreset::Glass => 0.24,
            ThemePreset::Obsidian => 1.0,
            ThemePreset::Custom => 0.28,
        });

        let expanded_opacity = config
            .theme
            .expanded_opacity
            .unwrap_or_else(|| match preset {
                ThemePreset::Obsidian => 1.0,
                _ => (base_opacity + 0.10).clamp(0.24, 0.42),
            });

        let edge_margin = config
            .general
            .edge_margin
            .or_else(|| punchi.and_then(|p| p.edge_margin))
            .unwrap_or(4)
            .clamp(0, 32);

        let reduced_motion = config
            .general
            .reduced_motion
            .or_else(|| punchi.and_then(|p| p.reduced_motion))
            .unwrap_or(false);

        // Exact zickrian/isle EXPANDED_RADIUS = 32px (concentric with 20px padding + 12px cards).
        let expanded_radius = config
            .theme
            .expanded_radius
            .unwrap_or(32.0)
            .clamp(16.0, 36.0);

        let base_surface_rgb = config
            .theme
            .surface_color
            .as_deref()
            .and_then(Rgba::from_hex)
            .unwrap_or_else(|| match preset {
                ThemePreset::Obsidian => Rgba::rgb(0, 0, 0),
                ThemePreset::Glass => Rgba::rgb(8, 10, 13),
                _ => wallpaper
                    .map(|w| w.surface.lerp(Rgba::rgb(8, 10, 13), 0.55))
                    .unwrap_or(Rgba::rgb(10, 12, 16)),
            });

        let accent = config
            .theme
            .accent_color
            .as_deref()
            .and_then(Rgba::from_hex)
            .unwrap_or_else(|| {
                wallpaper
                    .map(|w| w.accent)
                    .or(kde.selection_bg)
                    .unwrap_or(Rgba::rgb(53, 132, 228))
            });

        let text_primary = config
            .theme
            .text_color
            .as_deref()
            .and_then(Rgba::from_hex)
            .unwrap_or(Rgba::rgb(255, 255, 255));

        let translucent = preset != ThemePreset::Obsidian && (blur_enabled || base_opacity < 0.99);

        // zickrian/isle glass lifts muted greys (+33%) and signal colours (+25% toward white).
        let text_secondary = if translucent {
            Rgba::new(255, 255, 255, 178) // 0.70
        } else {
            Rgba::new(255, 255, 255, 140) // 0.55
        };

        let border_idle = config
            .theme
            .border_color
            .as_deref()
            .and_then(Rgba::from_hex)
            .unwrap_or_else(|| {
                if translucent {
                    Rgba::new(255, 255, 255, 42) // ~0.165 top glass rim
                } else {
                    Rgba::new(255, 255, 255, 22)
                }
            });
        let border_hover = Rgba::new(255, 255, 255, 58);
        let border_active = if translucent {
            Rgba::new(255, 255, 255, 46)
        } else {
            Rgba::new(255, 255, 255, 28)
        };
        let divider = if translucent {
            Rgba::new(255, 255, 255, 41) // 0.16
        } else {
            Rgba::new(255, 255, 255, 26) // 0.10
        };
        let shadow = Rgba::new(0, 0, 0, 72);

        let lift = |c: Rgba| -> Rgba {
            if translucent {
                c.lerp(Rgba::rgb(255, 255, 255), 0.25)
            } else {
                c
            }
        };

        let font_family = config
            .theme
            .font_family
            .clone()
            .or_else(|| kde.font_family.clone())
            .unwrap_or_else(|| "Inter".to_string());

        debug!(
            ?preset,
            blur_enabled,
            base_opacity,
            expanded_opacity,
            edge_margin,
            %font_family,
            "resolved isle theme"
        );

        Self {
            preset,
            blur_enabled,
            opacity: base_opacity,
            expanded_opacity,
            edge_margin,
            expanded_radius,
            reduced_motion,
            font_family,
            surface: base_surface_rgb.with_alpha(base_opacity),
            expanded_surface: base_surface_rgb.with_alpha(expanded_opacity),
            accent,
            text_primary,
            text_secondary,
            border_idle,
            border_hover,
            border_active,
            divider,
            shadow,
            chip_bg: if translucent {
                Rgba::new(255, 255, 255, 20)
            } else {
                Rgba::rgb(28, 28, 30)
            },
            chip_hover: if translucent {
                Rgba::new(255, 255, 255, 36)
            } else {
                Rgba::rgb(44, 44, 46)
            },
            positive: lift(Rgba::rgb(48, 209, 88)),
            warning: lift(Rgba::rgb(255, 159, 10)),
            negative: lift(Rgba::rgb(255, 69, 58)),
            translucent,
            glass_card: if translucent {
                Rgba::new(255, 255, 255, 21) // 0.08
            } else {
                Rgba::rgb(28, 28, 30) // #1c1c1e
            },
            glass_card_hover: if translucent {
                Rgba::new(255, 255, 255, 31) // 0.12
            } else {
                Rgba::rgb(36, 36, 38) // #242426
            },
            glass_button: if translucent {
                Rgba::new(255, 255, 255, 36) // 0.14
            } else {
                Rgba::rgb(44, 44, 46) // #2c2c2e
            },
            glass_button_hover: if translucent {
                Rgba::new(255, 255, 255, 52) // 0.20
            } else {
                Rgba::rgb(58, 58, 60) // #3a3a3c
            },
            glass_tab_active: if translucent {
                Rgba::new(255, 255, 255, 41) // 0.16
            } else {
                Rgba::new(255, 255, 255, 24) // 0.09
            },
            glass_segment_active: if translucent {
                Rgba::new(255, 255, 255, 61) // 0.24
            } else {
                Rgba::rgb(66, 66, 70)
            },
            edge_top: if translucent {
                Rgba::new(255, 255, 255, 46) // 0.18
            } else {
                Rgba::new(255, 255, 255, 20)
            },
            edge_bottom: if translucent {
                Rgba::new(255, 255, 255, 24) // 0.095
            } else {
                Rgba::new(255, 255, 255, 10)
            },
            reminders_orange: if translucent {
                Rgba::rgb(255, 179, 64) // #ffb340
            } else {
                Rgba::rgb(255, 159, 10) // #ff9f0a
            },
            calendar_red: if translucent {
                Rgba::rgb(255, 150, 141) // #ff968d
            } else {
                Rgba::rgb(255, 69, 58) // #ff453a
            },
            calendar_today_bg: Rgba::rgb(255, 69, 58), // #ff453a
            signal_green: if translucent {
                Rgba::rgb(100, 220, 130) // #64dc82
            } else {
                Rgba::rgb(48, 209, 88) // #30d158
            },
            signal_blue: if translucent {
                Rgba::rgb(53, 132, 228) // #3584e4
            } else {
                Rgba::rgb(10, 132, 255) // #0a84ff
            },
        }
    }
}

fn load_punchi_profile(path: &Path) -> Option<PunchiProfile> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn parse_rgb_csv(raw: &str) -> Option<Rgba> {
    let mut parts = raw.trim().split(',');
    let r: u8 = parts.next()?.trim().parse().ok()?;
    let g: u8 = parts.next()?.trim().parse().ok()?;
    let b: u8 = parts.next()?.trim().parse().ok()?;
    Some(Rgba::rgb(r, g, b))
}

pub fn parse_kdeglobals_str(content: &str) -> KdePalette {
    let mut palette = KdePalette::default();
    let mut section = String::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].to_string();
            continue;
        }
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();

        match (section.as_str(), key) {
            ("Colors:Window", "BackgroundNormal") => palette.window_bg = parse_rgb_csv(val),
            ("Colors:Window", "ForegroundNormal") => palette.window_fg = parse_rgb_csv(val),
            ("Colors:Window", "ForegroundInactive") => {
                palette.window_fg_inactive = parse_rgb_csv(val)
            }
            ("Colors:Window", "ForegroundPositive") => palette.positive = parse_rgb_csv(val),
            ("Colors:Window", "ForegroundNeutral") => palette.neutral = parse_rgb_csv(val),
            ("Colors:Window", "ForegroundNegative") => palette.negative = parse_rgb_csv(val),
            ("Colors:Selection", "BackgroundNormal") => palette.selection_bg = parse_rgb_csv(val),
            ("General", "font") => {
                if let Some(family) = val.split(',').next().map(str::trim)
                    && !family.is_empty()
                {
                    palette.font_family = Some(family.to_string());
                }
            }
            _ => {}
        }
    }

    palette
}

fn parse_kdeglobals_file(path: &Path) -> Option<KdePalette> {
    let raw = fs::read_to_string(path).ok()?;
    Some(parse_kdeglobals_str(&raw))
}

fn is_image_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp"
    )
}

fn resolve_package_image(dir: &Path) -> Option<PathBuf> {
    let candidates = [
        dir.join("contents/images_dark"),
        dir.join("contents/images"),
        dir.to_path_buf(),
    ];
    for candidate in candidates {
        let Ok(entries) = fs::read_dir(&candidate) else {
            continue;
        };
        let mut best: Option<(u64, PathBuf)> = None;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() || !is_image_ext(&p) {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if best.as_ref().is_none_or(|(best_sz, _)| size > *best_sz) {
                best = Some((size, p));
            }
        }
        if let Some((_, p)) = best {
            return Some(p);
        }
    }
    None
}

fn resolve_plasma_wallpaper(appletsrc_path: &Path) -> Option<PathBuf> {
    let content = fs::read_to_string(appletsrc_path).ok()?;
    let mut in_wallpaper = false;
    let mut raw_path = String::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_wallpaper = trimmed.contains("[Wallpaper][org.kde.image][General]")
                || trimmed.contains("[Wallpaper][org.kde.slideshow][General]");
            continue;
        }
        if in_wallpaper && let Some(rest) = trimmed.strip_prefix("Image=") {
            let cleaned = rest.trim();
            if !cleaned.is_empty() {
                raw_path = cleaned.to_string();
                break;
            }
        }
    }

    if raw_path.is_empty() {
        return None;
    }

    let local = raw_path
        .strip_prefix("file://")
        .unwrap_or(&raw_path)
        .replace("%20", " ");
    let path = PathBuf::from(local);
    if path.is_dir() {
        resolve_package_image(&path)
    } else if path.is_file() {
        Some(path)
    } else {
        None
    }
}

/// Port of Punchi Dock's 24-bucket HSL wallpaper color extractor (`wallpaperpalette.cpp`),
/// ensuring Isle's frosted-glass tint and accent match Punchi Dock identically.
/// Caches the extracted palette by `(path, mtime)` so periodic Plasma `appletsrc` writes
/// never re-decode the wallpaper image unnecessarily.
type PaletteCacheEntry = (PathBuf, Option<SystemTime>, WallpaperColors);

pub fn extract_wallpaper_palette(image_path: &Path) -> Option<WallpaperColors> {
    static CACHE: OnceLock<Mutex<Option<PaletteCacheEntry>>> = OnceLock::new();
    let mtime = fs::metadata(image_path).and_then(|m| m.modified()).ok();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((cached_path, cached_mtime, colors)) = guard.as_ref()
        && cached_path == image_path
        && *cached_mtime == mtime
    {
        return Some(*colors);
    }

    let img = image::open(image_path).ok()?;
    let small = img.thumbnail(64, 64);

    #[derive(Clone, Copy, Default)]
    struct Bucket {
        weight: f64,
        r: f64,
        g: f64,
        b: f64,
    }

    let mut buckets = [Bucket::default(); 24];
    let mut total_r = 0.0_f64;
    let mut total_g = 0.0_f64;
    let mut total_b = 0.0_f64;
    let mut total_weight = 0.0_f64;

    for (_, _, px) in small.pixels() {
        let rf = px.0[0] as f64 / 255.0;
        let gf = px.0[1] as f64 / 255.0;
        let bf = px.0[2] as f64 / 255.0;
        let (h, s, l) = rgb_to_hsl(rf, gf, bf);

        let ambient_weight = 0.35 + 0.65 * (1.0 - (l - 0.45).abs());
        total_r += rf * ambient_weight;
        total_g += gf * ambient_weight;
        total_b += bf * ambient_weight;
        total_weight += ambient_weight;

        if h >= 0.0 && s >= 0.14 && (0.12..=0.88).contains(&l) {
            let idx = ((h * 24.0) as usize).min(23);
            let sat_score = s.powf(1.8);
            let light_score = (1.0 - (l - 0.52).abs() * 1.45).max(0.15);
            let w = sat_score * light_score;
            buckets[idx].weight += w;
            buckets[idx].r += rf * w;
            buckets[idx].g += gf * w;
            buckets[idx].b += bf * w;
        }
    }

    let (avg_r, avg_g, avg_b) = if total_weight > 0.0 {
        (
            total_r / total_weight,
            total_g / total_weight,
            total_b / total_weight,
        )
    } else {
        (34.0 / 255.0, 34.0 / 255.0, 40.0 / 255.0)
    };

    let best_bucket = buckets
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.weight.total_cmp(&b.1.weight))
        .filter(|(_, b)| b.weight > 0.05)
        .map(|(i, _)| i);

    let accent = if let Some(idx) = best_bucket {
        let b = buckets[idx];
        let (ah, asat, al) = rgb_to_hsl(b.r / b.weight, b.g / b.weight, b.b / b.weight);
        hsl_to_rgba(
            ah.max(0.0),
            (asat * 1.15).clamp(0.45, 0.92),
            al.clamp(0.50, 0.72),
        )
    } else {
        let (ah, asat, _) = rgb_to_hsl(avg_r, avg_g, avg_b);
        if ah >= 0.0 {
            hsl_to_rgba(ah, asat.clamp(0.10, 0.30), 0.74)
        } else {
            Rgba::rgb(215, 220, 228)
        }
    };

    let (sh, ss, sl) = rgb_to_hsl(avg_r, avg_g, avg_b);
    let surface = if sh >= 0.0 {
        hsl_to_rgba(
            sh,
            (ss * 0.65).clamp(0.06, 0.24),
            (sl * 0.42).clamp(0.11, 0.20),
        )
    } else {
        hsl_to_rgba(0.0, 0.0, (sl * 0.42).clamp(0.11, 0.18))
    };

    let result = WallpaperColors { surface, accent };
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((image_path.to_path_buf(), mtime, result));
    }
    Some(result)
}

fn rgb_to_hsl(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
        return (-1.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h, s, l)
}

fn hsl_to_rgba(h: f64, s: f64, l: f64) -> Rgba {
    if s <= 1e-6 {
        let v = (l.clamp(0.0, 1.0) * 255.0).round() as u8;
        return Rgba::rgb(v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue_to_rgb = |mut t: f64| -> f64 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let r = (hue_to_rgb(h + 1.0 / 3.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (hue_to_rgb(h).clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (hue_to_rgb(h - 1.0 / 3.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba::rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_rgb_and_rgba() {
        assert_eq!(Rgba::from_hex("#1b91d5"), Some(Rgba::rgb(27, 145, 213)));
        assert_eq!(
            Rgba::from_hex("#ffffff24"),
            Some(Rgba::new(255, 255, 255, 36))
        );
        assert_eq!(Rgba::from_hex("bad"), None);
    }

    #[test]
    fn parses_kdeglobals_palette_and_font() {
        let sample = r#"
[Colors:Window]
BackgroundNormal=34,34,34
ForegroundNormal=239,240,241
ForegroundInactive=199,199,199

[Colors:Selection]
BackgroundNormal=27,145,213

[General]
font=JetBrainsMono Nerd Font,10,-1,5,400,0,0,0,0,0
"#;
        let kde = parse_kdeglobals_str(sample);
        assert_eq!(kde.window_bg, Some(Rgba::rgb(34, 34, 34)));
        assert_eq!(kde.selection_bg, Some(Rgba::rgb(27, 145, 213)));
        assert_eq!(kde.font_family.as_deref(), Some("JetBrainsMono Nerd Font"));
    }

    #[test]
    fn punchi_preset_syncs_opacity_and_margin() {
        let cfg = Config::default();
        let punchi = PunchiProfile {
            dock_background_opacity: Some(0.15),
            dock_background_blur_enabled: Some(true),
            dock_wallpaper_tint_enabled: Some(true),
            edge_margin: Some(3),
            reduced_motion: Some(false),
        };
        let kde = KdePalette::default();
        let theme = ResolvedTheme::from_sources(&cfg, Some(&punchi), &kde, None);
        assert!(theme.blur_enabled);
        assert!((theme.opacity - 0.18).abs() < 1e-4);
        assert_eq!(theme.edge_margin, 3);
    }
}
