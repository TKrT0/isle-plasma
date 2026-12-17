use crate::icons;
use chrono::{Datelike, NaiveDate};
use cosmic_text::{
    Attrs, Buffer, Color as CosmicColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use isle_core::clock;
use isle_core::state::{HitAction, HitTarget};
use isle_core::{
    BatteryChargeState, ClipboardFilter, ClipboardKind, ExpandedTab, IslandMode, IslandState,
    MenuNode, PillRect, ResolvedTheme, Rgba, TransientEvent,
};
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, Point, Rect,
    SpreadMode, Transform,
};

mod compact;
mod expanded;
mod format;
mod pages;
mod paint;
mod panel;
mod status;
mod text;
mod workspace;

pub use panel::{panel_blur_shapes, panel_shapes};
pub use status::{
    STATUS_CANVAS_HEIGHT, STATUS_CANVAS_WIDTH, STATUS_PILL_CANVAS_HEIGHT, StatusFrame,
    StatusHitKind, status_pill_rect,
};
pub use workspace::{
    WORKSPACE_CANVAS_HEIGHT, WORKSPACE_CANVAS_WIDTH, WorkspaceFrame, WorkspaceHitKind,
    workspace_pill_rect,
};

use format::*;
use paint::*;
use text::*;

struct UiHits {
    targets: Vec<HitTarget>,
    cards: Vec<(f32, f32, f32, f32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CachedIconId {
    AgyMark,
    Sun,
    Sliders,
    Bluetooth,
    NightLight,
    Mic,
    MicMuted,
    Play,
    Pause,
    Reset,
    Timer,
    Alarm,
    Clipboard,
    Calendar,
    Usage,
    Bell,
    Cup,
    Dropper,
    Moon,
    Close,
    Check,
    Bolt,
    Trash,
    Reminders,
    Image,
    File,
    TextLines,
    Usb,
    Search,
    Pin,
    Pinned,
    Qr,
    Link,
    Scan,
    Tray,
    OpenOut,
    Folder,
    TextAa,
    Ethernet,
    WifiDot,
    WifiLow,
    WifiMedium,
    WifiHigh,
    WifiOff,
    SpeakerOff,
    SpeakerLow,
    SpeakerHigh,
    Lock,
    Restart,
    PowerOff,
    Headphones,
    Mouse,
    Keyboard,
    Gamepad,
    Phone,
    Camera,
    Screen,
}

impl CachedIconId {
    /// Phosphor icon; `None` for the one isle draws itself.
    fn svg(self) -> Option<&'static [u8]> {
        macro_rules! icon {
            ($name:literal) => {
                include_bytes!(concat!("../../assets/icons/", $name, ".svg"))
            };
        }
        Some(match self {
            Self::AgyMark => return None,
            Self::Lock => icon!("lock"),
            Self::Restart => icon!("arrows-clockwise"),
            Self::PowerOff => icon!("power"),
            Self::Headphones => icon!("headphones"),
            Self::Mouse => icon!("mouse"),
            Self::Keyboard => icon!("keyboard"),
            Self::Gamepad => icon!("game-controller"),
            Self::Phone => icon!("device-mobile"),
            Self::Camera => icon!("video-camera"),
            Self::Screen => icon!("monitor-arrow-up"),
            Self::Sun => icon!("sun"),
            Self::Sliders => icon!("sliders-horizontal"),
            Self::Bluetooth => icon!("bluetooth"),
            Self::NightLight => icon!("sun-horizon"),
            Self::Mic => icon!("microphone"),
            Self::MicMuted => icon!("microphone-slash"),
            Self::Play => icon!("play"),
            Self::Pause => icon!("pause"),
            Self::Reset => icon!("arrow-counter-clockwise"),
            Self::Timer => icon!("timer"),
            Self::Alarm => icon!("alarm"),
            Self::Clipboard => icon!("clipboard-text"),
            Self::Calendar => icon!("calendar-blank"),
            Self::Usage => icon!("gauge"),
            Self::Bell => icon!("bell"),
            Self::Cup => icon!("coffee"),
            Self::Dropper => icon!("eyedropper"),
            Self::Moon => icon!("moon"),
            Self::Close => icon!("x"),
            Self::Check => icon!("check"),
            Self::Bolt => icon!("lightning"),
            Self::Trash => icon!("trash"),
            Self::Reminders => icon!("list-checks"),
            Self::Image => icon!("image"),
            Self::File => icon!("file"),
            Self::TextLines => icon!("text-align-left"),
            Self::Usb => icon!("usb"),
            Self::Search => icon!("magnifying-glass"),
            Self::Pin => icon!("push-pin"),
            Self::Pinned => icon!("push-pin-fill"),
            Self::Qr => icon!("qr-code"),
            Self::Link => icon!("link"),
            Self::Scan => icon!("scan"),
            Self::Tray => icon!("tray-arrow-down"),
            Self::OpenOut => icon!("arrow-square-out"),
            Self::Folder => icon!("folder-open"),
            Self::TextAa => icon!("text-aa"),
            Self::Ethernet => icon!("network"),
            Self::WifiDot => icon!("wifi-none"),
            Self::WifiLow => icon!("wifi-low"),
            Self::WifiMedium => icon!("wifi-medium"),
            Self::WifiHigh => icon!("wifi-high"),
            Self::WifiOff => icon!("wifi-slash"),
            Self::SpeakerOff => icon!("speaker-x"),
            Self::SpeakerLow => icon!("speaker-low"),
            Self::SpeakerHigh => icon!("speaker-high"),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CapsuleCacheKey {
    w_tenths: u32,
    h_tenths: u32,
    r_tenths: u32,
    vis_u8: u8,
    hovered_rim: bool,
    scale_centis: u32,
    surface: [u8; 4],
    expanded_surface: [u8; 4],
    shadow: [u8; 4],
    edge_top: [u8; 4],
    edge_bottom: [u8; 4],
}

struct CapsuleCache {
    key: CapsuleCacheKey,
    pixmap: Pixmap,
    pad_px: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl PixelRect {
    pub fn is_empty(self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    pub fn width(self) -> i32 {
        self.x1.saturating_sub(self.x0) as i32
    }

    pub fn height(self) -> i32 {
        self.y1.saturating_sub(self.y0) as i32
    }
}

enum CachedPixels {
    Alpha(Vec<u8>),
    Rgba(Vec<u8>),
}

struct CachedText {
    min_x: i32,
    min_y: i32,
    width: i32,
    height: i32,
    pixels: CachedPixels,
    last_used: u64,
}

pub struct Renderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    font_family: String,
    capsule_cache: Option<CapsuleCache>,
    status_capsule: Option<CapsuleCache>,
    status_menu_capsule: Option<CapsuleCache>,
    workspace_capsule: Option<CapsuleCache>,
    workspace_frame: FrameBuffers,
    panel_frame: FrameBuffers,
    tray_icons: crate::tray_icons::IconLoader,
    island_frame: FrameBuffers,
    status_frame: FrameBuffers,
    text_cache: HashMap<u32, HashMap<String, CachedText>>,
    text_cache_count: usize,
    text_cache_gen: u64,
    icon_cache: HashMap<(CachedIconId, u32), CachedText>,
}

impl Renderer {
    pub fn new(font_family: &str) -> Self {
        Self {
            font_system: build_slim_font_system(font_family),
            swash_cache: SwashCache::new(),
            font_family: font_family.to_string(),
            capsule_cache: None,
            status_capsule: None,
            status_menu_capsule: None,
            workspace_capsule: None,
            workspace_frame: FrameBuffers::default(),
            panel_frame: FrameBuffers::default(),
            tray_icons: Default::default(),
            island_frame: FrameBuffers::default(),
            status_frame: FrameBuffers::default(),
            text_cache: HashMap::new(),
            text_cache_count: 0,
            text_cache_gen: 0,
            icon_cache: HashMap::new(),
        }
    }

    pub fn set_font_family(&mut self, font_family: &str) {
        if self.font_family != font_family {
            self.font_family = font_family.to_string();
            self.font_system = build_slim_font_system(font_family);
            self.text_cache.clear();
            self.text_cache_count = 0;
        }
    }

    /// Renders the current island frame into `dst_argb8888` (Wayland premultiplied BGRA little-endian)
    /// and returns `(PillRect, Option<PixelRect>)` for input/blur region sync and minimal buffer damage.
    pub fn icon_pixmap(&mut self, icon: &isle_core::TrayIcon, px: u32) -> Option<&Pixmap> {
        self.tray_icons.get(icon, px)
    }

    pub fn render(
        &mut self,
        state: &mut IslandState,
        dst_argb8888: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        scale: f32,
    ) -> (PillRect, Option<PixelRect>) {
        let mut hits = UiHits {
            targets: std::mem::take(&mut state.hit_targets),
            cards: std::mem::take(&mut state.hover_cards),
        };
        hits.targets.clear();
        hits.cards.clear();

        let Some(mut pixmap) = self.island_frame.begin(buf_w, buf_h) else {
            state.hit_targets = hits.targets;
            state.hover_cards = hits.cards;
            dst_argb8888.fill(0);
            let empty = PillRect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
                radius: 0.0,
            };
            return (empty, None);
        };

        let pill = state.current_pill();
        let vis = state.opacity_spring.value.clamp(0.0, 1.0);
        let cur_dirty = if !pill.is_empty() && vis > 0.01 {
            self.draw_island(&mut pixmap, state, &mut hits, pill, vis, scale);
            pill_dirty_rect(pill, scale, buf_w, buf_h)
        } else {
            None
        };

        state.hit_targets = hits.targets;
        state.hover_cards = hits.cards;

        let damage = self
            .island_frame
            .finish(pixmap, dst_argb8888, buf_w, cur_dirty);
        (pill, damage)
    }

    fn draw_island(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        pill: PillRect,
        vis: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let hovered_rim = state.hovered && state.mode != IslandMode::Expanded;
        // Panel mode: at rest the island's glass is the panel's; it comes back as the pill
        // grows out of the strip (opening, alerts).
        let melted = state.panel_amount() * smoothstep((48.0 - pill.height) / 20.0);
        // Rebuilding the capsule costs ~3.5 ms at the open size, and a settling spring moves
        // it by fractions of a pixel for dozens of frames: while animating, rebuild only on
        // 3 px steps (centred, so the difference never shows).
        let cap_pill = if state.is_animating() {
            let step = |v: f32| (v / 3.0).round() * 3.0;
            let (w, h) = (step(pill.width), step(pill.height));
            PillRect {
                x: pill.x + (pill.width - w) * 0.5,
                y: pill.y + (pill.height - h) * 0.5,
                width: w,
                height: h,
                radius: pill.radius.round().min(w.min(h) * 0.5),
            }
        } else {
            pill
        };
        ensure_capsule(
            &mut self.capsule_cache,
            theme,
            cap_pill,
            vis * (1.0 - melted),
            hovered_rim,
            scale,
        );

        if let Some(cap) = &self.capsule_cache {
            let dst_x = (cap_pill.x * scale).round() as i32 - cap.pad_px;
            let dst_y = (cap_pill.y * scale).round() as i32 - cap.pad_px;
            copy_pixmap_opaque(pixmap, &cap.pixmap, dst_x, dst_y);
        }

        draw_sliver_tint(pixmap, pill, vis, scale);
        if vis < 0.25 {
            return;
        }

        if state.mode != IslandMode::Expanded && state.close_fade > 0.0 {
            // Closing: the open content fades out before the pill shrinks. Its buttons are
            // gone already, so it draws into throwaway hit lists.
            let mut gone = UiHits {
                targets: Vec::new(),
                cards: Vec::new(),
            };
            let a = smoothstep(state.close_fade) * vis;
            self.draw_expanded(pixmap, state, &mut gone, pill, a, scale);
            return;
        }

        match state.mode {
            IslandMode::Expanded if pill.height > 125.0 => {
                // Wait for the width too: laid out narrow, the header items overlap.
                let content_alpha = smoothstep((pill.height - 125.0) / 72.0)
                    * smoothstep((pill.width - 500.0) / 80.0)
                    * vis;
                self.draw_expanded(pixmap, state, hits, pill, content_alpha, scale);
            }
            IslandMode::Transient if pill.width > 180.0 && pill.height > 36.0 => {
                let content_alpha = smoothstep((pill.height - 36.0) / 12.0) * vis;
                self.draw_peek_alert(pixmap, state, hits, pill, content_alpha, scale);
            }
            IslandMode::Compact if pill.width > 155.0 && pill.height < 64.0 => {
                let content_alpha = smoothstep((64.0 - pill.height) / 22.0)
                    * smoothstep((pill.height - 18.0) / 10.0)
                    * vis;
                self.draw_compact(pixmap, state, hits, pill, content_alpha, scale);
            }
            _ if pill.height < 68.0 => {
                // The lower bound fades it out as the pill tucks into a line.
                let content_alpha = smoothstep((68.0 - pill.height) / 26.0)
                    * smoothstep((pill.height - 18.0) / 10.0)
                    * vis;
                self.draw_idle(pixmap, state, pill, content_alpha, scale);
            }
            _ => {}
        }
    }
}

/// Per-surface frame state: the RGBA canvas, dirty rectangles and per-SHM-slot damage
/// bookkeeping. Each layer surface (island, status pill) owns one so they never clash.
#[derive(Default)]
struct FrameBuffers {
    pixmap: Option<Pixmap>,
    last_buf_dims: (u32, u32),
    pixmap_dirty: Option<PixelRect>,
    last_committed_dirty: Option<PixelRect>,
    slot_dirty: HashMap<usize, PixelRect>,
}

impl FrameBuffers {
    /// Returns a canvas of `buf_w`×`buf_h` with last frame's dirty area cleared.
    fn begin(&mut self, buf_w: u32, buf_h: u32) -> Option<Pixmap> {
        if self.last_buf_dims != (buf_w, buf_h) {
            self.last_buf_dims = (buf_w, buf_h);
            self.slot_dirty.clear();
            self.pixmap_dirty = None;
            self.last_committed_dirty = None;
        }
        let reuse = self
            .pixmap
            .as_ref()
            .is_some_and(|p| p.width() == buf_w && p.height() == buf_h);
        if !reuse {
            self.pixmap = Pixmap::new(buf_w, buf_h);
            self.pixmap_dirty = None;
        }
        let mut pixmap = self.pixmap.take()?;
        if let Some(prev) = self.pixmap_dirty.take() {
            clear_rgba_rect(pixmap.data_mut(), (buf_w * 4) as usize, prev);
        }
        Some(pixmap)
    }

    /// Copies the dirty area into the SHM buffer (RGBA → BGRA), keeps the canvas for the
    /// next frame and returns the buffer damage (previous ∪ current dirty area).
    fn finish(
        &mut self,
        pixmap: Pixmap,
        dst_argb8888: &mut [u8],
        buf_w: u32,
        cur_dirty: Option<PixelRect>,
    ) -> Option<PixelRect> {
        let row_stride = (buf_w * 4) as usize;
        self.pixmap_dirty = cur_dirty;

        // Per-SHM-slot incremental clear + RGBA->BGRA conversion (avoids zeroing untouched megabytes).
        let slot_key = dst_argb8888.as_ptr() as usize;
        if let Some(prev_slot) = self.slot_dirty.get(&slot_key).copied() {
            clear_rgba_rect(dst_argb8888, row_stride, prev_slot);
        } else {
            dst_argb8888.fill(0);
        }

        if let Some(cur) = cur_dirty {
            let src = pixmap.data();
            let bx0 = (cur.x0 * 4) as usize;
            let bx1 = (cur.x1 * 4) as usize;
            for row in cur.y0..cur.y1 {
                let off = (row as usize) * row_stride;
                let s_row = &src[off + bx0..off + bx1];
                let d_row = &mut dst_argb8888[off + bx0..off + bx1];
                for (s, d) in s_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(d_row.as_chunks_mut::<4>().0)
                {
                    d[0] = s[2]; // B
                    d[1] = s[1]; // G
                    d[2] = s[0]; // R
                    d[3] = s[3]; // A
                }
            }
        }
        self.slot_dirty.insert(
            slot_key,
            cur_dirty.unwrap_or(PixelRect {
                x0: 0,
                y0: 0,
                x1: 0,
                y1: 0,
            }),
        );

        let damage = match (self.last_committed_dirty, cur_dirty) {
            (Some(a), Some(b)) => Some(a.union(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        self.last_committed_dirty = cur_dirty;
        self.pixmap = Some(pixmap);
        damage
    }
}

/// Buffer area touched by drawing `pill` (plus room for its shadow), clamped to the buffer.
fn pill_dirty_rect(pill: PillRect, scale: f32, buf_w: u32, buf_h: u32) -> Option<PixelRect> {
    let pad = 14.0 * scale;
    let x0 = ((pill.x * scale - pad).floor().max(0.0) as u32).min(buf_w);
    let y0 = ((pill.y * scale - pad).floor().max(0.0) as u32).min(buf_h);
    let x1 = (((pill.x + pill.width) * scale + pad).ceil().max(0.0) as u32).min(buf_w);
    let y1 = (((pill.y + pill.height) * scale + pad).ceil().max(0.0) as u32).min(buf_h);
    let r = PixelRect { x0, y0, x1, y1 };
    if r.is_empty() { None } else { Some(r) }
}

/// Builds (or reuses) the glass capsule background for `pill`: soft shadow, body and the
/// specular rim. Cached per surface, keyed by geometry, opacity, hover and theme colours.
/// Copy of `src` with column `at` repeated `extra` more times.
fn stretch_columns(src: &Pixmap, at: u32, extra: u32) -> Pixmap {
    let (w, h) = (src.width(), src.height());
    let mut dst = Pixmap::new(w + extra, h).expect("non-empty capsule");
    let (sd, dd) = (src.data(), dst.data_mut());
    let (sr, dr) = ((w * 4) as usize, ((w + extra) * 4) as usize);
    let at4 = (at * 4) as usize;
    for y in 0..h as usize {
        let s = &sd[y * sr..(y + 1) * sr];
        let d = &mut dd[y * dr..(y + 1) * dr];
        d[..at4].copy_from_slice(&s[..at4]);
        let col = &s[at4..at4 + 4];
        for c in d[at4..at4 + (extra * 4) as usize].as_chunks_mut::<4>().0 {
            c.copy_from_slice(col);
        }
        d[at4 + (extra * 4) as usize..].copy_from_slice(&s[at4..]);
    }
    dst
}

fn ensure_capsule(
    cache: &mut Option<CapsuleCache>,
    theme: &ResolvedTheme,
    pill: PillRect,
    vis: f32,
    hovered_rim: bool,
    scale: f32,
) {
    let rgba4 = |c: Rgba| [c.r, c.g, c.b, c.a];
    let capsule_key = CapsuleCacheKey {
        w_tenths: (pill.width * 10.0).round().max(0.0) as u32,
        h_tenths: (pill.height * 10.0).round().max(0.0) as u32,
        r_tenths: (pill.radius * 10.0).round().max(0.0) as u32,
        vis_u8: (vis * 255.0).round().clamp(0.0, 255.0) as u8,
        hovered_rim,
        scale_centis: (scale * 100.0).round().max(1.0) as u32,
        surface: rgba4(theme.surface),
        expanded_surface: rgba4(theme.expanded_surface),
        shadow: rgba4(theme.shadow),
        edge_top: rgba4(theme.edge_top),
        edge_bottom: rgba4(theme.edge_bottom),
    };

    // Cached capsule background (shadows + body + specular glass rim): avoids re-rasterizing
    // 4 Bezier paths + EvenOdd LinearGradient on every ambient pulse, hover, or typing frame.
    let need_rebuild = cache.as_ref().is_none_or(|c| c.key != capsule_key);
    if need_rebuild {
        let pad_px = (12.0 * scale).ceil() as i32;
        // Every column of the straight middle stretch is identical (shadows sit straight
        // below, the rim gradient is vertical): paint a narrow capsule and repeat that
        // column instead of anti-aliasing the full width (~6x cheaper when open).
        let full_w = pill.width;
        let keep = ((pill.radius + 6.0) * scale).ceil() as i32;
        let extra = (((pill.width * scale).floor() as i32) - 2 * keep - 2).max(0);
        let pill = PillRect {
            width: pill.width - extra as f32 / scale,
            ..pill
        };
        // From the full width, not the narrowed one: `(w - extra/scale) * scale` can land a
        // hair above an integer and ceil one column wider than the stretched result.
        let cw = (((full_w * scale).ceil() as i32 - extra) as u32)
            .saturating_add((pad_px * 2) as u32)
            .max(1);
        let ch = ((pill.height * scale).ceil() as u32)
            .saturating_add((pad_px * 2) as u32)
            .max(1);
        if let Some(mut cap_pm) = Pixmap::new(cw, ch) {
            let ox = pad_px as f32;
            let oy = pad_px as f32;
            let expand_t = ((pill.height - 46.0) / 150.0).clamp(0.0, 1.0);
            let fill_rgba = theme.surface.lerp(theme.expanded_surface, expand_t);

            // 1. Soft floating drop shadow beneath the capsule.
            let shadow_layers = [(0.0, 5.0, 8.0, 0.24), (0.0, 2.0, 3.0, 0.40)];
            for (dx, dy, spread, weight) in shadow_layers {
                let shadow_alpha = (theme.shadow.a as f32 / 255.0) * weight * vis;
                if let Some(path) = rounded_rect_path(
                    ox + (-spread * 0.5 + dx) * scale,
                    oy + (dy - spread * 0.25) * scale,
                    (pill.width + spread) * scale,
                    (pill.height + spread * 0.75) * scale,
                    (pill.radius + spread * 0.5) * scale,
                ) {
                    fill_path(
                        &mut cap_pm,
                        &path,
                        Rgba::rgb(theme.shadow.r, theme.shadow.g, theme.shadow.b)
                            .with_alpha(shadow_alpha),
                    );
                }
            }

            // 2. Main island surface (zickrian/isle smoked glass or solid black).
            if let Some(body_path) = rounded_rect_path(
                ox,
                oy,
                pill.width * scale,
                pill.height * scale,
                pill.radius * scale,
            ) {
                let mut body_color = fill_rgba;
                body_color.a = ((body_color.a as f32) * vis).round() as u8;
                fill_path(&mut cap_pm, &body_path, body_color);
            }

            // 3. zickrian/isle signature specular glass rim: brighter along top edge, gentler along bottom.
            let top_rim = if hovered_rim {
                Rgba::new(
                    255,
                    255,
                    255,
                    ((theme.edge_top.a as f32 * 1.25).min(80.0) * vis) as u8,
                )
            } else {
                Rgba::new(255, 255, 255, ((theme.edge_top.a as f32) * vis) as u8)
            };
            let bot_rim = Rgba::new(255, 255, 255, ((theme.edge_bottom.a as f32) * vis) as u8);
            draw_glass_rim_gradient(
                &mut cap_pm,
                ox,
                oy,
                pill.width * scale,
                pill.height * scale,
                pill.radius * scale,
                1.1 * scale,
                top_rim,
                bot_rim,
            );

            if extra > 0 {
                cap_pm = stretch_columns(&cap_pm, (pad_px + keep) as u32, extra as u32);
            }
            debug_assert_eq!(
                cap_pm.width(),
                ((full_w * scale).ceil() as u32) + (pad_px * 2) as u32
            );
            *cache = Some(CapsuleCache {
                key: capsule_key,
                pixmap: cap_pm,
                pad_px,
            });
        }
    }
}

/// Window dodging: the pill `full` morphed toward the line it tucks into (anchored on the
/// side it hangs from), plus the progress 0 (shown) … 1 (line). Above `TUCK_CONTENT_MAX`
/// only the capsule is drawn.
pub(crate) fn tuck_rect(
    full: PillRect,
    tuck_permille: i32,
    lift: i32,
    align_right: bool,
) -> (PillRect, f32) {
    use isle_core::dodge::{SLIVER_H, SLIVER_W};
    let t = (tuck_permille as f32 / 1000.0).clamp(-0.1, 1.0);
    if t.abs() < 0.001 && lift == 0 {
        return (full, 0.0);
    }
    let width = full.width + (full.width.min(SLIVER_W) - full.width) * t;
    let height = full.height + (SLIVER_H - full.height) * t;
    let x = if align_right {
        full.x + full.width - width
    } else {
        full.x
    };
    (
        PillRect {
            x,
            y: full.y + lift as f32,
            width,
            height,
            radius: height * 0.5,
        },
        t,
    )
}

pub(crate) const TUCK_CONTENT_MAX: f32 = 0.15;

/// A tucked pill is a dark line; tint it light as it thins so it shows over dark windows too.
fn draw_sliver_tint(pixmap: &mut Pixmap, pill: PillRect, vis: f32, scale: f32) {
    let k = ((14.0 - pill.height) / 9.0).clamp(0.0, 1.0);
    if k <= 0.0 {
        return;
    }
    if let Some(p) = rounded_rect_path(
        pill.x * scale,
        pill.y * scale,
        pill.width * scale,
        pill.height * scale,
        pill.radius * scale,
    ) {
        fill_path(
            pixmap,
            &p,
            Rgba::rgb(255, 255, 255).with_alpha(0.34 * k * vis),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use isle_core::{CANVAS_HEIGHT, CANVAS_WIDTH, Config, IslandCommand, ResolvedTheme};
    use std::time::{Duration, Instant};

    #[test]
    fn spring_animation_frames_render_without_panicking() {
        let cfg = Config::default();
        let theme = ResolvedTheme::resolve(&cfg);
        let mut state = IslandState::new(cfg, theme.clone());
        let mut renderer = Renderer::new(&theme.font_family);
        let mut now = Instant::now();

        for scale in [1.0_f32, 1.25_f32] {
            let bw = ((CANVAS_WIDTH as f32) * scale).round() as u32;
            let bh = ((CANVAS_HEIGHT as f32) * scale).round() as u32;
            let mut buf = vec![0u8; (bw * bh * 4) as usize];

            state.apply(IslandCommand::PointerEnter(320.0, 14.0), now);

            for i in 0..100 {
                match i {
                    10 => {
                        state.apply(IslandCommand::ToggleExpand, now);
                    }
                    25 => {
                        state.apply(IslandCommand::SelectTab(ExpandedTab::Tasks), now);
                    }
                    40 => {
                        state.apply(IslandCommand::SelectTab(ExpandedTab::Clipboard), now);
                    }
                    55 => {
                        state.apply(IslandCommand::SelectTab(ExpandedTab::Calendar), now);
                    }
                    70 => {
                        state.apply(IslandCommand::SelectTab(ExpandedTab::Notifications), now);
                    }
                    76 => {
                        state.apply(
                            IslandCommand::UpdateAgyUsage(isle_core::AgyUsageState {
                                pools: vec![
                                    isle_core::UsagePool {
                                        id: "agy-gemini".to_string(),
                                        name: "Gemini".to_string(),
                                        plan: "Antigravity".to_string(),
                                        windows: vec![
                                            isle_core::UsageWindow {
                                                label: "Sesión (5 h)".to_string(),
                                                used_percent: 61.0,
                                                reset_time_rfc3339: None,
                                            },
                                            isle_core::UsageWindow {
                                                label: "Semanal".to_string(),
                                                used_percent: 77.0,
                                                reset_time_rfc3339: None,
                                            },
                                        ],
                                    },
                                    isle_core::UsagePool {
                                        id: "agy-claude-gpt".to_string(),
                                        name: "Claude & GPT".to_string(),
                                        plan: "Antigravity".to_string(),
                                        windows: vec![isle_core::UsageWindow {
                                            label: "Sesión (5 h)".to_string(),
                                            used_percent: 12.0,
                                            reset_time_rfc3339: None,
                                        }],
                                    },
                                ],
                                updated_label: "11:32".to_string(),
                                updated_epoch_secs: 1,
                                loading: false,
                                note: None,
                            }),
                            now,
                        );
                        state.apply(IslandCommand::SelectTab(ExpandedTab::Usage), now);
                    }
                    82 => {
                        state.apply(IslandCommand::Escape, now);
                        state.apply(
                            IslandCommand::TriggerTransient(
                                TransientEvent::Battery {
                                    percent: 64,
                                    state: BatteryChargeState::Charging,
                                },
                                Duration::from_millis(400),
                            ),
                            now,
                        );
                    }
                    92 => {
                        state.apply(
                            IslandCommand::TriggerTransient(
                                TransientEvent::MicMute { muted: true },
                                Duration::from_millis(400),
                            ),
                            now,
                        );
                    }
                    96 => {
                        state.apply(
                            IslandCommand::UpdateRecorderInfo {
                                recording: Some(isle_core::RecordingStatus {
                                    backend: "OBS".to_string(),
                                    label: "OBS".to_string(),
                                    elapsed_secs: 42,
                                    paused: false,
                                    can_pause: true,
                                    replay_active: true,
                                }),
                                obs_connected: true,
                                gsr_available: true,
                            },
                            now,
                        );
                    }
                    _ => {}
                }
                now += Duration::from_millis(16);
                state.tick(0.016, now);
                let (pill, _) = renderer.render(&mut state, &mut buf, bw, bh, scale);
                assert!(pill.width > 0.0);
            }
        }
    }
}
