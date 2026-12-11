use crate::icons;
use chrono::{Datelike, NaiveDate};
use cosmic_text::{
    Attrs, Buffer, Color as CosmicColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use isle_core::clock;
use isle_core::state::{HitAction, HitTarget};
use isle_core::{
    BatteryChargeState, ClipboardFilter, ClipboardKind, ExpandedTab, IslandMode, IslandState,
    PillRect, ResolvedTheme, Rgba, TransientEvent,
};
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, Point, Rect,
    SpreadMode, Transform,
};

struct UiHits {
    targets: Vec<HitTarget>,
    cards: Vec<(f32, f32, f32, f32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CachedIconId {
    Sun,
    Mic,
    MicMuted,
    Play,
    Pause,
    Reset,
    Timer,
    Clipboard,
    Calendar,
    Usage,
    AgyMark,
    Bell,
    Check,
    Bolt,
    Trash,
    Shelf,
    Reminders,
    Image,
    File,
    TextLines,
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
    pixmap: Option<Pixmap>,
    capsule_cache: Option<CapsuleCache>,
    last_buf_dims: (u32, u32),
    pixmap_dirty: Option<PixelRect>,
    last_committed_dirty: Option<PixelRect>,
    slot_dirty: HashMap<usize, PixelRect>,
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
            pixmap: None,
            capsule_cache: None,
            last_buf_dims: (0, 0),
            pixmap_dirty: None,
            last_committed_dirty: None,
            slot_dirty: HashMap::new(),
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
        let Some(mut pixmap) = self.pixmap.take() else {
            state.hit_targets = hits.targets;
            state.hover_cards = hits.cards;
            dst_argb8888.fill(0);
            return (
                PillRect {
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                    radius: 0.0,
                },
                None,
            );
        };

        let row_stride = (buf_w * 4) as usize;
        if let Some(prev) = self.pixmap_dirty.take() {
            clear_rgba_rect(pixmap.data_mut(), row_stride, prev);
        }

        let pill = state.current_pill();
        let vis = state.opacity_spring.value.clamp(0.0, 1.0);

        let cur_dirty = if !pill.is_empty() && vis > 0.01 {
            self.draw_island(&mut pixmap, state, &mut hits, pill, vis, scale);
            let pad = 14.0 * scale;
            let x0 = ((pill.x * scale - pad).floor().max(0.0) as u32).min(buf_w);
            let y0 = ((pill.y * scale - pad).floor().max(0.0) as u32).min(buf_h);
            let x1 = (((pill.x + pill.width) * scale + pad).ceil().max(0.0) as u32).min(buf_w);
            let y1 = (((pill.y + pill.height) * scale + pad).ceil().max(0.0) as u32).min(buf_h);
            let r = PixelRect { x0, y0, x1, y1 };
            if r.is_empty() { None } else { Some(r) }
        } else {
            None
        };
        self.pixmap_dirty = cur_dirty;

        state.hit_targets = hits.targets;
        state.hover_cards = hits.cards;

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
            self.slot_dirty.insert(slot_key, cur);
        } else {
            self.slot_dirty.insert(
                slot_key,
                PixelRect {
                    x0: 0,
                    y0: 0,
                    x1: 0,
                    y1: 0,
                },
            );
        }

        let damage = match (self.last_committed_dirty, cur_dirty) {
            (Some(a), Some(b)) => Some(a.union(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        self.last_committed_dirty = cur_dirty;

        self.pixmap = Some(pixmap);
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
        let need_rebuild = self
            .capsule_cache
            .as_ref()
            .is_none_or(|c| c.key != capsule_key);
        if need_rebuild {
            let pad_px = (12.0 * scale).ceil() as i32;
            let cw = ((pill.width * scale).ceil() as u32)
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

                self.capsule_cache = Some(CapsuleCache {
                    key: capsule_key,
                    pixmap: cap_pm,
                    pad_px,
                });
            }
        }

        if let Some(cap) = &self.capsule_cache {
            let dst_x = (pill.x * scale).round() as i32 - cap.pad_px;
            let dst_y = (pill.y * scale).round() as i32 - cap.pad_px;
            copy_pixmap_opaque(pixmap, &cap.pixmap, dst_x, dst_y);
        }

        if vis < 0.25 {
            return;
        }

        match state.mode {
            IslandMode::Expanded if pill.height > 125.0 => {
                let content_alpha = smoothstep((pill.height - 125.0) / 72.0) * vis;
                self.draw_expanded(pixmap, state, hits, pill, content_alpha, scale);
            }
            IslandMode::Transient if pill.width > 180.0 && pill.height > 36.0 => {
                let content_alpha = smoothstep((pill.height - 36.0) / 12.0) * vis;
                self.draw_peek_alert(pixmap, state, pill, content_alpha, scale);
            }
            IslandMode::Compact if pill.width > 155.0 && pill.height < 64.0 => {
                let content_alpha = smoothstep((64.0 - pill.height) / 22.0) * vis;
                self.draw_compact(pixmap, state, hits, pill, content_alpha, scale);
            }
            _ if pill.height < 68.0 => {
                let content_alpha = smoothstep((68.0 - pill.height) / 26.0) * vis;
                self.draw_idle(pixmap, state, pill, content_alpha, scale);
            }
            _ => {}
        }
    }

    /// zickrian/isle closed idle pill (32 px tall, centered bold clock + quiet date + subtle side dot).
    fn draw_idle(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        pill: PillRect,
        alpha: f32,
        scale: f32,
    ) {
        let now = clock::now();
        let time_str = now.format("%H:%M").to_string();
        let date_str = format!("{} {}", spanish_weekday_short(now.weekday()), now.day());

        let theme = &state.theme;
        let cy = pill.y + pill.height * 0.5;

        // Unseen notification white dot on left (exact .isle-unseen-dot: 6px white)
        if state.unread_notifications > 0 {
            draw_circle(
                pixmap,
                (pill.x + 15.0) * scale,
                cy * scale,
                3.0 * scale,
                Rgba::rgb(255, 255, 255).with_alpha(0.95 * alpha),
            );
        }

        // Date + Time centered cleanly like zickrian/isle's .isle-compact-date + .isle-compact-clock
        let content_x = pill.x + 24.0;
        self.draw_text(
            pixmap,
            &date_str,
            content_x,
            cy - 7.5,
            12.2,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );
        self.draw_text(
            pixmap,
            &time_str,
            content_x + 54.0,
            cy - 8.2,
            13.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        // Soft breathing emerald charging orb on the right edge while plugged in.
        if state.is_charging() {
            draw_breathing_dot(
                pixmap,
                pill.x + pill.width - 14.5,
                cy,
                3.2,
                theme.signal_green,
                state.anim_time,
                2.6,
                alpha,
                scale,
                state.pulse_amp(),
            );
        }
    }

    /// Compact pill while Recording, Microphone, or Pomodoro is active.
    fn draw_compact(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        pill: PillRect,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let cy = pill.y + pill.height * 0.5;
        let charging_pad = if state.is_charging() { 16.0 } else { 0.0 };

        if state.is_charging() {
            draw_breathing_dot(
                pixmap,
                pill.x + pill.width - 14.5,
                cy,
                3.0,
                theme.signal_green,
                state.anim_time,
                2.6,
                alpha,
                scale,
                state.pulse_amp(),
            );
        }

        if let Some(rec) = &state.recording_active {
            let dot_col = if rec.paused {
                theme.reminders_orange
            } else {
                theme.calendar_today_bg
            };
            draw_breathing_dot(
                pixmap,
                pill.x + 16.0,
                cy,
                3.6,
                dot_col,
                state.anim_time,
                1.5,
                alpha,
                scale,
                if rec.paused { 0.0 } else { state.pulse_amp() },
            );
            let mins = rec.elapsed_secs / 60;
            let secs = rec.elapsed_secs % 60;
            let elapsed = format!("{mins:02}:{secs:02}");
            let lbl = truncate(&rec.label, 9);
            self.draw_text(
                pixmap,
                &lbl,
                pill.x + 28.0,
                cy - 7.0,
                11.6,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );

            // Live / muted microphone status icon beside the recording label (e.g. OBS + mic)
            let label_end_x = pill.x + 28.0 + (lbl.chars().count() as f32) * 7.6 + 10.0;
            if state.mic_active.is_some() || rec.backend == "OBS" {
                if state.mic_muted {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::MicMuted,
                        label_end_x * scale,
                        cy * scale,
                        12.0 * scale,
                        theme.negative.with_alpha(0.96 * alpha),
                    );
                } else {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Mic,
                        label_end_x * scale,
                        cy * scale,
                        12.0 * scale,
                        theme.reminders_orange.with_alpha(0.95 * alpha),
                    );
                }
            }

            // Right-aligned interactive Stop button (+ Pause button when OBS supports it)
            let btn_d = 20.0;
            let stop_x = pill.x + pill.width - btn_d - 8.0 - charging_pad;
            let btn_y = cy - btn_d * 0.5;
            let stop_hov = pointer.is_some_and(|(px, py)| {
                px >= stop_x && px <= stop_x + btn_d && py >= btn_y && py <= btn_y + btn_d
            });
            if let Some(sb) = rounded_rect_path(
                stop_x * scale,
                btn_y * scale,
                btn_d * scale,
                btn_d * scale,
                (btn_d * 0.5) * scale,
            ) {
                fill_path(
                    pixmap,
                    &sb,
                    theme
                        .calendar_today_bg
                        .with_alpha(if stop_hov { 0.44 } else { 0.28 } * alpha),
                );
            }
            if let Some(sq) = rounded_rect_path(
                (stop_x + 6.5) * scale,
                (btn_y + 6.5) * scale,
                7.0 * scale,
                7.0 * scale,
                1.8 * scale,
            ) {
                fill_path(
                    pixmap,
                    &sq,
                    Rgba::rgb(255, 255, 255).with_alpha(0.96 * alpha),
                );
            }
            hits.targets.push(HitTarget {
                x: stop_x - 2.0,
                y: btn_y - 2.0,
                width: btn_d + 4.0,
                height: btn_d + 4.0,
                action: HitAction::RecordingToggle,
            });

            let mut controls_left = stop_x - 6.0;
            if rec.can_pause {
                let pause_x = stop_x - btn_d - 5.0;
                let pause_hov = pointer.is_some_and(|(px, py)| {
                    px >= pause_x && px <= pause_x + btn_d && py >= btn_y && py <= btn_y + btn_d
                });
                draw_frosted_button(
                    pixmap, pause_x, btn_y, btn_d, btn_d, pause_hov, theme, alpha, scale,
                );
                self.draw_cached_icon(
                    pixmap,
                    if !rec.paused {
                        CachedIconId::Pause
                    } else {
                        CachedIconId::Play
                    },
                    (pause_x + btn_d * 0.5) * scale,
                    cy * scale,
                    9.5 * scale,
                    theme.text_primary.with_alpha(0.94 * alpha),
                );
                hits.targets.push(HitTarget {
                    x: pause_x - 1.0,
                    y: btn_y - 2.0,
                    width: btn_d + 2.0,
                    height: btn_d + 4.0,
                    action: HitAction::RecordingPause,
                });
                controls_left = pause_x - 6.0;
            }

            self.draw_text(
                pixmap,
                &elapsed,
                (controls_left - 40.0).max(pill.x + 88.0),
                cy - 7.0,
                12.0,
                true,
                dot_col.with_alpha(0.96 * alpha),
                scale,
            );
            return;
        }

        if let Some(app) = state.visible_mic_active().map(str::to_string) {
            if state.mic_muted {
                // Muted microphone: calm red indicator + crossed mic icon + dimmed app + Mute badge
                draw_circle(
                    pixmap,
                    (pill.x + 16.0) * scale,
                    cy * scale,
                    3.2 * scale,
                    theme.negative.with_alpha(0.92 * alpha),
                );
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::MicMuted,
                    (pill.x + 30.0) * scale,
                    cy * scale,
                    12.5 * scale,
                    theme.negative.with_alpha(0.96 * alpha),
                );
                self.draw_text(
                    pixmap,
                    &truncate(&app, 10),
                    pill.x + 42.0,
                    cy - 6.8,
                    11.5,
                    true,
                    theme.text_secondary.with_alpha(0.86 * alpha),
                    scale,
                );
                let pill_w = 42.0;
                let pill_x = pill.x + pill.width - pill_w - 10.0 - charging_pad;
                if let Some(badge) = rounded_rect_path(
                    pill_x * scale,
                    (cy - 8.5) * scale,
                    pill_w * scale,
                    17.0 * scale,
                    8.5 * scale,
                ) {
                    fill_path(pixmap, &badge, theme.negative.with_alpha(0.22 * alpha));
                }
                self.draw_text(
                    pixmap,
                    "Mute",
                    pill_x + 7.5,
                    cy - 6.2,
                    10.2,
                    true,
                    theme.negative.with_alpha(0.98 * alpha),
                    scale,
                );
            } else {
                // Live microphone: softly breathing orange privacy dot + mic icon + app name
                draw_breathing_dot(
                    pixmap,
                    pill.x + 16.0,
                    cy,
                    3.5,
                    theme.reminders_orange,
                    state.anim_time,
                    2.0,
                    alpha,
                    scale,
                    state.pulse_amp(),
                );
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Mic,
                    (pill.x + 30.0) * scale,
                    cy * scale,
                    12.5 * scale,
                    theme.text_primary.with_alpha(0.92 * alpha),
                );
                self.draw_text(
                    pixmap,
                    &truncate(&app, 14),
                    pill.x + 42.0,
                    cy - 6.8,
                    11.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
            }
            return;
        }

        // Active Pomodoro compact pill: mini circular ring + tabular countdown + clock
        let ring_color = if state.pomodoro.is_break {
            theme.signal_blue
        } else {
            theme.signal_green
        };
        icons::draw_progress_ring(
            pixmap,
            (pill.x + 17.0) * scale,
            cy * scale,
            7.0 * scale,
            2.0 * scale,
            state.pomodoro.progress(),
            Rgba::rgb(255, 255, 255).with_alpha(0.20 * alpha),
            ring_color.with_alpha(alpha),
        );

        let timer_str = state.pomodoro.formatted();
        self.draw_text(
            pixmap,
            &timer_str,
            pill.x + 32.0,
            cy - 7.5,
            13.0,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        let time_str = clock::now().format("%H:%M").to_string();
        self.draw_text(
            pixmap,
            &time_str,
            pill.x + pill.width - 52.0 - charging_pad,
            cy - 7.0,
            12.0,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );
    }

    /// Exact zickrian/isle Peek Alerts (`pill-charging.webp`, `pill-notification.webp`, Volume/Brightness).
    fn draw_peek_alert(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        pill: PillRect,
        alpha: f32,
        scale: f32,
    ) {
        let Some((event, _)) = &state.transient else {
            return;
        };
        let theme = &state.theme;
        let cy = pill.y + pill.height * 0.5;
        let badge_cx = pill.x + 9.0 + 16.0; // PADDING (9) + badge radius (16)

        match event {
            TransientEvent::Battery {
                percent,
                state: charge_state,
            } => {
                // 1:1 replica of pill-charging.webp: 32px ring around 22px lit green badge + lightning bolt,
                // bold title + muted subtitle, and large 18px right-aligned percentage!
                let charging = *charge_state == BatteryChargeState::Charging;
                let ring_col = match charge_state {
                    BatteryChargeState::Charging | BatteryChargeState::Full => theme.signal_green,
                    BatteryChargeState::Discharging if *percent <= 20 => theme.negative,
                    _ => theme.text_primary,
                };

                // 32px ring (radius 14.5, stroke 2.8)
                icons::draw_progress_ring(
                    pixmap,
                    badge_cx * scale,
                    cy * scale,
                    14.5 * scale,
                    2.8 * scale,
                    (*percent as f32 / 100.0).clamp(0.05, 1.0),
                    Rgba::rgb(255, 255, 255).with_alpha(0.18 * alpha),
                    ring_col.with_alpha(alpha),
                );
                // 22px inner lit badge (gently pulses when actively charging)
                let badge_amp = if charging { state.pulse_amp() } else { 0.0 };
                let badge_pulse = 0.24
                    + (0.20 + 0.14 * (0.5 - 0.5 * (state.anim_time * TAU / 2.2).cos()) - 0.24)
                        * badge_amp;
                draw_circle(
                    pixmap,
                    badge_cx * scale,
                    cy * scale,
                    10.5 * scale,
                    ring_col.with_alpha(badge_pulse * alpha),
                );
                if charging {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Bolt,
                        badge_cx * scale,
                        cy * scale,
                        11.5 * scale,
                        Rgba::rgb(255, 255, 255).with_alpha(alpha),
                    );
                } else {
                    icons::draw_battery(
                        pixmap,
                        badge_cx * scale,
                        cy * scale,
                        11.5 * scale,
                        *percent,
                        false,
                        Rgba::rgb(255, 255, 255).with_alpha(alpha),
                    );
                }

                let (title, sub) = match charge_state {
                    BatteryChargeState::Charging => ("Cargando", "Cargador conectado"),
                    BatteryChargeState::Full => ("Carga completa", "Batería al máximo"),
                    BatteryChargeState::Discharging if *percent <= 20 => {
                        ("Batería baja", "Conecta el cargador")
                    }
                    _ => ("Batería", "Con batería"),
                };
                self.draw_text(
                    pixmap,
                    title,
                    pill.x + 51.0,
                    cy - 15.0,
                    13.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                self.draw_text(
                    pixmap,
                    sub,
                    pill.x + 51.0,
                    cy + 1.5,
                    11.2,
                    false,
                    theme.text_secondary.with_alpha(0.84 * alpha),
                    scale,
                );

                // Large 18px right-aligned percentage (exact .isle-peek-value)
                let pct = format!("{percent}%");
                let pct_x = pill.x + pill.width - if *percent >= 100 { 64.0 } else { 54.0 };
                self.draw_text(
                    pixmap,
                    &pct,
                    pct_x,
                    cy - 10.5,
                    17.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
            }
            TransientEvent::Volume { percent, muted } => {
                let tone = if *muted || *percent == 0 {
                    theme.negative
                } else {
                    Rgba::rgb(255, 255, 255)
                };
                draw_top_lit_badge(
                    pixmap,
                    badge_cx,
                    cy,
                    16.0,
                    tone,
                    *muted || *percent == 0,
                    alpha,
                    scale,
                );
                icons::draw_speaker(
                    pixmap,
                    badge_cx * scale,
                    cy * scale,
                    14.5 * scale,
                    *percent,
                    *muted,
                    if *muted {
                        theme.negative
                    } else {
                        theme.text_primary
                    }
                    .with_alpha(alpha),
                );

                let title = if *muted { "Silencio" } else { "Volumen" };
                self.draw_text(
                    pixmap,
                    title,
                    pill.x + 51.0,
                    cy - 14.5,
                    12.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );

                // Exact zickrian/isle .isle-level (5px tall, white fill #ffffff on 0.22 track)
                let bar_x = pill.x + 51.0;
                let bar_w = (pill.width - 106.0).max(76.0);
                let ratio = if *muted {
                    0.0
                } else {
                    (*percent as f32 / 100.0).clamp(0.0, 1.0)
                };
                draw_isle_level_bar(
                    pixmap,
                    bar_x,
                    cy + 5.0,
                    bar_w,
                    5.0,
                    ratio,
                    if *muted {
                        theme.negative
                    } else {
                        Rgba::rgb(255, 255, 255)
                    },
                    alpha,
                    scale,
                );

                let right_lbl = if *muted {
                    "0%".to_string()
                } else {
                    format!("{percent}%")
                };
                self.draw_text(
                    pixmap,
                    &right_lbl,
                    pill.x + pill.width - 46.0,
                    cy - 6.5,
                    12.0,
                    true,
                    theme.text_primary.with_alpha(0.95 * alpha),
                    scale,
                );
            }
            TransientEvent::Brightness { percent } => {
                draw_top_lit_badge(
                    pixmap,
                    badge_cx,
                    cy,
                    16.0,
                    theme.reminders_orange,
                    true,
                    alpha,
                    scale,
                );
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Sun,
                    badge_cx * scale,
                    cy * scale,
                    14.5 * scale,
                    theme.reminders_orange.with_alpha(alpha),
                );

                self.draw_text(
                    pixmap,
                    "Brillo",
                    pill.x + 51.0,
                    cy - 14.5,
                    12.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );

                let bar_x = pill.x + 51.0;
                let bar_w = (pill.width - 106.0).max(76.0);
                draw_isle_level_bar(
                    pixmap,
                    bar_x,
                    cy + 5.0,
                    bar_w,
                    5.0,
                    (*percent as f32 / 100.0).clamp(0.0, 1.0),
                    Rgba::rgb(255, 255, 255),
                    alpha,
                    scale,
                );

                let pct = format!("{percent}%");
                self.draw_text(
                    pixmap,
                    &pct,
                    pill.x + pill.width - 46.0,
                    cy - 6.5,
                    12.0,
                    true,
                    theme.text_primary.with_alpha(0.95 * alpha),
                    scale,
                );
            }
            TransientEvent::MicMute { muted } => {
                let tone = if *muted {
                    theme.negative
                } else {
                    theme.signal_green
                };
                draw_top_lit_badge(pixmap, badge_cx, cy, 16.0, tone, true, alpha, scale);
                if *muted {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::MicMuted,
                        badge_cx * scale,
                        cy * scale,
                        14.5 * scale,
                        tone.with_alpha(alpha),
                    );
                } else {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Mic,
                        badge_cx * scale,
                        cy * scale,
                        14.5 * scale,
                        tone.with_alpha(alpha),
                    );
                }

                let (title, sub) = if *muted {
                    ("Micrófono silenciado", "Entrada desactivada")
                } else {
                    ("Micrófono activo", "Entrada habilitada")
                };
                self.draw_text(
                    pixmap,
                    title,
                    pill.x + 51.0,
                    cy - 15.0,
                    13.2,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                self.draw_text(
                    pixmap,
                    sub,
                    pill.x + 51.0,
                    cy + 1.5,
                    11.2,
                    false,
                    theme.text_secondary.with_alpha(0.84 * alpha),
                    scale,
                );
            }
            TransientEvent::Notification { app, summary, body } => {
                // 1:1 replica of pill-notification.webp: 32px rounded icon badge + bold sender/summary + muted body
                draw_top_lit_badge(
                    pixmap,
                    badge_cx,
                    cy,
                    16.0,
                    theme.signal_blue,
                    true,
                    alpha,
                    scale,
                );
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Bell,
                    badge_cx * scale,
                    cy * scale,
                    14.5 * scale,
                    Rgba::rgb(255, 255, 255).with_alpha(alpha),
                );

                let title = if summary.trim().is_empty() {
                    truncate(app, 30)
                } else {
                    truncate(summary, 30)
                };
                let subtitle = if body.trim().is_empty() {
                    truncate(app, 36)
                } else {
                    truncate(body, 38)
                };

                self.draw_text(
                    pixmap,
                    &title,
                    pill.x + 51.0,
                    cy - 15.0,
                    13.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                self.draw_text(
                    pixmap,
                    &subtitle,
                    pill.x + 51.0,
                    cy + 1.5,
                    11.5,
                    false,
                    theme.text_secondary.with_alpha(0.84 * alpha),
                    scale,
                );
            }
            TransientEvent::Info { title, subtitle } => {
                draw_top_lit_badge(
                    pixmap,
                    badge_cx,
                    cy,
                    16.0,
                    theme.signal_green,
                    true,
                    alpha,
                    scale,
                );
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Check,
                    badge_cx * scale,
                    cy * scale,
                    13.5 * scale,
                    theme.signal_green.with_alpha(alpha),
                );
                self.draw_text(
                    pixmap,
                    &truncate(title, 26),
                    pill.x + 51.0,
                    cy - 14.5,
                    13.0,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                self.draw_text(
                    pixmap,
                    &truncate(subtitle, 32),
                    pill.x + 51.0,
                    cy + 1.5,
                    11.2,
                    false,
                    theme.text_secondary.with_alpha(0.84 * alpha),
                    scale,
                );
            }
        }
    }

    /// 1:1 replica of zickrian/isle Expanded Island (`600 × 216`, `radius = 32px`):
    /// - Top header bar (y+10..y+36): icon-only tabs where active tab expands into a frosted pill `[icon Label]`,
    ///   plus date + bold time on the right.
    /// - Page area (y+48..y+196, 20px left/right/bottom padding concentric with 32px outer radius).
    fn draw_expanded(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        pill: PillRect,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let pad_x = 20.0;

        // ── Top Header Row (zickrian/isle `.isle-header`: padding 0 16px 0 20px) ──
        let tab_h = 26.0;
        let tab_y = pill.y + 11.0;
        let mut tx = pill.x + pad_x;

        for tab in ExpandedTab::ALL {
            let active = state.active_tab == tab;
            let short_lbl = match tab {
                ExpandedTab::Notifications => "Notifications",
                ExpandedTab::Overview => "Timer",
                ExpandedTab::Tasks => "Reminders",
                ExpandedTab::Clipboard => "Shelf",
                ExpandedTab::Calendar => "Calendar",
                ExpandedTab::Usage => "Usage",
            };
            let tw = if active {
                // Exact fit for icon + 6px gap + label + 10px side padding
                34.0 + (short_lbl.chars().count() as f32) * 7.6 + 8.0
            } else {
                32.0
            };
            let hovered = pointer.is_some_and(|(px, py)| {
                px >= tx && px <= tx + tw && py >= tab_y && py <= tab_y + tab_h
            });

            if active || hovered {
                let bg = if active {
                    theme
                        .glass_tab_active
                        .with_alpha((theme.glass_tab_active.a as f32 / 255.0) * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.08 * alpha)
                };
                if let Some(p) = rounded_rect_path(
                    tx * scale,
                    tab_y * scale,
                    tw * scale,
                    tab_h * scale,
                    (tab_h * 0.5) * scale,
                ) {
                    fill_path(pixmap, &p, bg);
                }
                if active && theme.translucent {
                    draw_top_highlight_rim(
                        pixmap,
                        tx * scale,
                        tab_y * scale,
                        tw * scale,
                        tab_h * scale,
                        (tab_h * 0.5) * scale,
                        alpha,
                        scale,
                    );
                }
            }

            let icon_alpha = if active {
                1.0
            } else if hovered {
                0.82
            } else {
                0.56
            };
            let icon_col = Rgba::rgb(255, 255, 255).with_alpha(icon_alpha * alpha);
            let icon_cx = if active { tx + 16.0 } else { tx + tw * 0.5 };
            let icon_cy = tab_y + tab_h * 0.5;

            match tab {
                ExpandedTab::Notifications => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Bell,
                        icon_cx * scale,
                        icon_cy * scale,
                        14.5 * scale,
                        icon_col,
                    );
                    if state.unread_notifications > 0 && !active {
                        draw_circle(
                            pixmap,
                            (icon_cx + 6.0) * scale,
                            (icon_cy - 5.5) * scale,
                            3.0 * scale,
                            Rgba::rgb(255, 69, 58).with_alpha(alpha),
                        );
                    }
                }
                ExpandedTab::Overview => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Timer,
                        icon_cx * scale,
                        icon_cy * scale,
                        14.5 * scale,
                        icon_col,
                    );
                }
                ExpandedTab::Tasks => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Reminders,
                        icon_cx * scale,
                        icon_cy * scale,
                        14.5 * scale,
                        icon_col,
                    );
                }
                ExpandedTab::Clipboard => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Shelf,
                        icon_cx * scale,
                        icon_cy * scale,
                        14.5 * scale,
                        icon_col,
                    );
                }
                ExpandedTab::Calendar => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Calendar,
                        icon_cx * scale,
                        icon_cy * scale,
                        14.5 * scale,
                        icon_col,
                    );
                }
                ExpandedTab::Usage => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Usage,
                        icon_cx * scale,
                        icon_cy * scale,
                        14.5 * scale,
                        icon_col,
                    );
                }
            }

            if active {
                self.draw_text(
                    pixmap,
                    short_lbl,
                    tx + 28.0,
                    tab_y + 5.5,
                    12.2,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
            }

            hits.targets.push(HitTarget {
                x: tx,
                y: tab_y,
                width: tw,
                height: tab_h,
                action: HitAction::SelectTab(tab),
            });

            tx += tw + 3.0;
        }

        // Right side of header: mini timer ring (if running) + "Jue 10 dic" + bold "10:54" (exact zickrian/isle header)
        let now = clock::now();
        let time_str = now.format("%H:%M").to_string();
        let date_str = format!(
            "{} {} {}",
            spanish_weekday_short(now.weekday()),
            now.day(),
            spanish_month_short(now.month())
        );

        let right_edge = pill.x + pill.width - 20.0;
        let time_x = right_edge - 42.0;
        let date_x = time_x - 74.0;
        self.draw_text(
            pixmap,
            &date_str,
            date_x,
            tab_y + 5.5,
            12.0,
            false,
            Rgba::rgb(255, 255, 255).with_alpha(0.86 * alpha),
            scale,
        );
        self.draw_text(
            pixmap,
            &time_str,
            time_x,
            tab_y + 5.5,
            12.2,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        // Mini timer ring beside date (just like the circle next to "Sat 7 Nov 10:54" in zickrian/isle!)
        let ring_cx = date_x - 16.0;
        let ring_cy = tab_y + tab_h * 0.5;
        icons::draw_progress_ring(
            pixmap,
            ring_cx * scale,
            ring_cy * scale,
            6.0 * scale,
            1.8 * scale,
            if state.pomodoro.running {
                state.pomodoro.progress()
            } else {
                0.0
            },
            Rgba::rgb(255, 255, 255).with_alpha(0.28 * alpha),
            if state.pomodoro.is_break {
                theme.signal_blue
            } else {
                theme.signal_green
            }
            .with_alpha(alpha),
        );

        // Quick 1-click Record / Stop button in the header (controls OBS when open, else gpu-screen-recorder / Spectacle)
        if state.config.recorder.enabled {
            let rec_d = 22.0;
            let rec_x = ring_cx - 10.0 - rec_d;
            let rec_y = ring_cy - rec_d * 0.5;
            let rec_cx = rec_x + rec_d * 0.5;
            let rec_hov = pointer.is_some_and(|(px, py)| {
                px >= rec_x && px <= rec_x + rec_d && py >= rec_y && py <= rec_y + rec_d
            });
            let is_rec = state.recording_active.is_some();

            if let Some(bg_p) = rounded_rect_path(
                rec_x * scale,
                rec_y * scale,
                rec_d * scale,
                rec_d * scale,
                (rec_d * 0.5) * scale,
            ) {
                let bg = if is_rec {
                    theme
                        .calendar_today_bg
                        .with_alpha(if rec_hov { 0.46 } else { 0.30 } * alpha)
                } else if rec_hov {
                    Rgba::rgb(255, 255, 255).with_alpha(0.16 * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.08 * alpha)
                };
                fill_path(pixmap, &bg_p, bg);
            }

            if is_rec {
                if let Some(sq) = rounded_rect_path(
                    (rec_cx - 3.6) * scale,
                    (ring_cy - 3.6) * scale,
                    7.2 * scale,
                    7.2 * scale,
                    1.8 * scale,
                ) {
                    fill_path(
                        pixmap,
                        &sq,
                        Rgba::rgb(255, 255, 255).with_alpha(0.96 * alpha),
                    );
                }
            } else {
                // Red record dot inside subtle outer ring (brighter when OBS is linked!)
                let dot_a = if state.obs_connected || rec_hov {
                    0.96
                } else {
                    0.78
                };
                draw_circle(
                    pixmap,
                    rec_cx * scale,
                    ring_cy * scale,
                    3.8 * scale,
                    theme.calendar_today_bg.with_alpha(dot_a * alpha),
                );
            }

            hits.targets.push(HitTarget {
                x: rec_x - 2.0,
                y: rec_y - 2.0,
                width: rec_d + 4.0,
                height: rec_d + 4.0,
                action: HitAction::RecordingToggle,
            });
        }

        // ── Page Area (y = pill.y + 46, height = 150, padding 20px sides & bottom) ──
        let page_x = pill.x + pad_x;
        let page_y = pill.y + 46.0;
        let page_w = pill.width - pad_x * 2.0; // 560 px
        let page_h = pill.height - 46.0 - 20.0; // 150 px

        match state.active_tab {
            ExpandedTab::Notifications => {
                self.draw_notifications_page(
                    pixmap, state, hits, page_x, page_y, page_w, page_h, alpha, scale,
                );
            }
            ExpandedTab::Overview => {
                self.draw_timer_page(
                    pixmap, state, hits, page_x, page_y, page_w, page_h, alpha, scale,
                );
            }
            ExpandedTab::Tasks => {
                self.draw_reminders_page(
                    pixmap, state, hits, page_x, page_y, page_w, page_h, alpha, scale,
                );
            }
            ExpandedTab::Clipboard => {
                self.draw_shelf_page(
                    pixmap, state, hits, page_x, page_y, page_w, page_h, alpha, scale,
                );
            }
            ExpandedTab::Calendar => {
                self.draw_calendar_page(
                    pixmap, state, hits, page_x, page_y, page_w, page_h, alpha, scale,
                );
            }
            ExpandedTab::Usage => {
                self.draw_usage_page(
                    pixmap, state, hits, page_x, page_y, page_w, page_h, alpha, scale,
                );
            }
        }
    }

    /// 1:1 replica of `usage.webp` (Antigravity quota pools, 5h + weekly bars, reset countdown & right rail).
    #[allow(clippy::too_many_arguments)]
    fn draw_usage_page(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let usage = &state.agy_usage;
        let agy_blue = if theme.translucent {
            Rgba::rgb(77, 155, 255)
        } else {
            Rgba::rgb(49, 134, 255)
        };

        let content_w = if usage.pools.len() > 1 { w - 22.0 } else { w };

        // Top row: Antigravity spark + Pool name + frosted plan badge | Updated HH:MM + refresh btn
        let hdr_cy = y + 18.0;
        self.draw_cached_icon(
            pixmap,
            CachedIconId::AgyMark,
            (x + 9.0) * scale,
            hdr_cy * scale,
            16.5 * scale,
            agy_blue.with_alpha(alpha),
        );

        let active_idx = state
            .usage_pool_index
            .min(usage.pools.len().saturating_sub(1));
        let active_pool = usage.pools.get(active_idx);

        let title_str = active_pool
            .map(|p| p.name.as_str())
            .unwrap_or("Antigravity");
        self.draw_text(
            pixmap,
            title_str,
            x + 25.0,
            hdr_cy - 8.5,
            14.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        // Frosted plan badge ("Antigravity" / pool switcher hint)
        let badge_x = x + 25.0 + (title_str.chars().count() as f32) * 8.6 + 10.0;
        let badge_w = 82.0;
        let badge_h = 20.0;
        let badge_y = hdr_cy - badge_h * 0.5;
        if let Some(bp) = rounded_rect_path(
            badge_x * scale,
            badge_y * scale,
            badge_w * scale,
            badge_h * scale,
            6.5 * scale,
        ) {
            fill_path(
                pixmap,
                &bp,
                Rgba::rgb(255, 255, 255).with_alpha(0.11 * alpha),
            );
        }
        self.draw_text(
            pixmap,
            "Antigravity",
            badge_x + 8.5,
            badge_y + 3.8,
            10.5,
            true,
            theme.text_secondary.with_alpha(0.92 * alpha),
            scale,
        );

        // Clicking the header pool title/badge cycles pools when >1 pool exists
        if usage.pools.len() > 1 {
            let next_idx = (active_idx + 1) % usage.pools.len();
            hits.targets.push(HitTarget {
                x,
                y: y + 4.0,
                width: (badge_x + badge_w) - x,
                height: 28.0,
                action: HitAction::SelectUsagePool(next_idx),
            });
        }

        // Right side: Refresh circular button + "Actualizado HH:MM" / "Actualizando…"
        let ref_d = 24.0;
        let ref_x = x + content_w - ref_d;
        let ref_y = hdr_cy - ref_d * 0.5;
        let ref_hov = pointer.is_some_and(|(px, py)| {
            px >= ref_x && px <= ref_x + ref_d && py >= ref_y && py <= ref_y + ref_d
        });
        draw_frosted_button(
            pixmap, ref_x, ref_y, ref_d, ref_d, ref_hov, theme, alpha, scale,
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Reset,
            (ref_x + ref_d * 0.5) * scale,
            (ref_y + ref_d * 0.5) * scale,
            11.5 * scale,
            theme
                .text_primary
                .with_alpha(if usage.loading { 0.48 } else { 0.88 } * alpha),
        );
        hits.targets.push(HitTarget {
            x: ref_x,
            y: ref_y,
            width: ref_d,
            height: ref_d,
            action: HitAction::RefreshAgyUsage,
        });

        let status_lbl = if usage.loading {
            "Actualizando…".to_string()
        } else if !usage.updated_label.is_empty() {
            format!("Actualizado {}", usage.updated_label)
        } else {
            String::new()
        };
        if !status_lbl.is_empty() {
            let approx_w = (status_lbl.chars().count() as f32) * 6.5;
            self.draw_text(
                pixmap,
                &status_lbl,
                (ref_x - approx_w - 10.0).max(badge_x + badge_w + 8.0),
                hdr_cy - 6.5,
                11.0,
                false,
                theme.text_secondary.with_alpha(0.76 * alpha),
                scale,
            );
        }

        // Body: either usage bars for the selected pool, or clean status/empty card
        let Some(pool) = active_pool else {
            let msg = if usage.loading {
                "Consultando límites de Antigravity (agy)…"
            } else if let Some(note) = &usage.note {
                note.as_str()
            } else {
                "Pulsa actualizar para leer tu cuota de Antigravity"
            };
            self.draw_text(
                pixmap,
                msg,
                x + 2.0,
                y + 62.0,
                12.5,
                false,
                theme.text_secondary.with_alpha(0.86 * alpha),
                scale,
            );
            let btn_w = 104.0;
            let btn_h = 28.0;
            let btn_y = y + 96.0;
            let btn_hov = pointer.is_some_and(|(px, py)| {
                px >= x && px <= x + btn_w && py >= btn_y && py <= btn_y + btn_h
            });
            draw_frosted_button(pixmap, x, btn_y, btn_w, btn_h, btn_hov, theme, alpha, scale);
            self.draw_text(
                pixmap,
                "Actualizar",
                x + 19.0,
                btn_y + 6.5,
                12.0,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x,
                y: btn_y,
                width: btn_w,
                height: btn_h,
                action: HitAction::RefreshAgyUsage,
            });
            return;
        };

        let mut row_y = y + 48.0;
        let row_step = 50.0;
        for window in pool.windows.iter().take(2) {
            let pct_rounded = window.used_percent.round().clamp(0.0, 100.0) as u32;
            let ratio = (window.used_percent / 100.0).clamp(0.0, 1.0);
            let bar_color = if pct_rounded >= 95 {
                theme.calendar_today_bg
            } else if pct_rounded >= 80 {
                theme.reminders_orange
            } else {
                agy_blue
            };

            // Window label on left
            self.draw_text(
                pixmap,
                &window.label,
                x,
                row_y,
                13.0,
                true,
                theme.text_primary.with_alpha(0.95 * alpha),
                scale,
            );

            // Bold percentage on right
            let pct_str = format!("{pct_rounded}%");
            let pct_w = (pct_str.chars().count() as f32) * 8.2;
            let pct_x = x + content_w - pct_w;
            self.draw_text(
                pixmap,
                &pct_str,
                pct_x,
                row_y - 0.5,
                13.5,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );

            // Muted reset countdown right next to the percentage (exact usage.webp alignment)
            let reset_str = format_reset_countdown(window.reset_time_rfc3339.as_deref());
            if !reset_str.is_empty() {
                let rw = (reset_str.chars().count() as f32) * 6.4;
                self.draw_text(
                    pixmap,
                    &reset_str,
                    (pct_x - rw - 14.0).max(x + 120.0),
                    row_y + 1.0,
                    11.2,
                    false,
                    theme.text_secondary.with_alpha(0.78 * alpha),
                    scale,
                );
            }

            // Sleek 6px horizontal progress bar (matches usage.webp track + fill)
            draw_isle_level_bar(
                pixmap,
                x,
                row_y + 23.0,
                content_w,
                6.0,
                ratio,
                bar_color,
                alpha,
                scale,
            );

            row_y += row_step;
        }

        // Subtle error note at bottom if a background refresh failed while showing cached pools
        if let Some(note) = &usage.note {
            self.draw_text(
                pixmap,
                &truncate(note, 54),
                x,
                y + h - 14.0,
                10.5,
                false,
                theme.reminders_orange.with_alpha(0.88 * alpha),
                scale,
            );
        }

        // Right vertical pool indicator rail (exact usage.webp dots/pill on far right!)
        if usage.pools.len() > 1 {
            let rail_cx = x + w - 5.0;
            let total_h: f32 = usage
                .pools
                .iter()
                .enumerate()
                .map(|(i, _)| if i == active_idx { 22.0 } else { 6.0 })
                .sum::<f32>()
                + (usage.pools.len().saturating_sub(1) as f32) * 8.0;
            let mut dy = y + (h - total_h) * 0.5;
            for (i, _) in usage.pools.iter().enumerate() {
                let is_cur = i == active_idx;
                let dh = if is_cur { 22.0 } else { 6.0 };
                let dw = 5.0;
                if let Some(dp) = rounded_rect_path(
                    (rail_cx - dw * 0.5) * scale,
                    dy * scale,
                    dw * scale,
                    dh * scale,
                    (dw * 0.5) * scale,
                ) {
                    fill_path(
                        pixmap,
                        &dp,
                        Rgba::rgb(255, 255, 255)
                            .with_alpha(if is_cur { 0.94 } else { 0.30 } * alpha),
                    );
                }
                hits.targets.push(HitTarget {
                    x: rail_cx - 12.0,
                    y: dy - 4.0,
                    width: 22.0,
                    height: dh + 8.0,
                    action: HitAction::SelectUsagePool(i),
                });
                dy += dh + 8.0;
            }
        }
    }

    /// 1:1 replica of `timer.webp`:
    /// Left: large 104×104 ring with 24:58 & Focus centered inside + glowing tip dot
    /// Center: stacked `Work 25 - +` and `Break 5 - +` glass stepper pills
    /// Right: round Reset button + pill Start/Pause button
    #[allow(clippy::too_many_arguments)]
    fn draw_timer_page(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let cy = y + h * 0.5;

        // 1. Large circular timer ring on left
        let ring_r = 49.0;
        let ring_cx = x + 60.0;
        let prog = state.pomodoro.progress();
        let ring_col = if state.pomodoro.running {
            if state.pomodoro.is_break {
                theme.signal_blue
            } else {
                Rgba::rgb(255, 255, 255)
            }
        } else {
            Rgba::rgb(255, 255, 255).with_alpha(0.55)
        };

        icons::draw_progress_ring(
            pixmap,
            ring_cx * scale,
            cy * scale,
            ring_r * scale,
            2.8 * scale,
            prog,
            Rgba::rgb(255, 255, 255).with_alpha(0.24 * alpha),
            ring_col.with_alpha(alpha),
        );

        // Glowing tip dot on ring perimeter (signature detail in timer.webp!)
        let tip_angle = -FRAC_PI_2 + TAU * prog;
        let tip_x = ring_cx + tip_angle.cos() * ring_r;
        let tip_y = cy + tip_angle.sin() * ring_r;
        draw_circle(
            pixmap,
            tip_x * scale,
            tip_y * scale,
            3.2 * scale,
            Rgba::rgb(255, 255, 255).with_alpha(alpha),
        );

        // Centered time & phase inside ring
        let timer_str = state.pomodoro.formatted();
        self.draw_text(
            pixmap,
            &timer_str,
            ring_cx - 33.0,
            cy - 16.0,
            21.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        let phase = if state.pomodoro.is_break {
            "Break"
        } else {
            "Focus"
        };
        self.draw_text(
            pixmap,
            phase,
            ring_cx - 17.0,
            cy + 9.0,
            11.2,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );

        // 2. Center stacked stepper pills: "Work  25  -  +" and "Break  5  -  +"
        let step_w = 148.0;
        let step_h = 32.0;
        let step_x = x + (w - step_w) * 0.5 - 12.0;
        let work_y = cy - step_h - 4.0;
        let break_y = cy + 4.0;
        let locked = state.pomodoro.running;

        self.draw_stepper_pill(
            pixmap,
            state,
            hits,
            step_x,
            work_y,
            step_w,
            step_h,
            "Work",
            state.pomodoro.work_mins,
            locked,
            HitAction::PomodoroWorkDelta(-5),
            HitAction::PomodoroWorkDelta(5),
            alpha,
            scale,
        );
        self.draw_stepper_pill(
            pixmap,
            state,
            hits,
            step_x,
            break_y,
            step_w,
            step_h,
            "Break",
            state.pomodoro.break_mins,
            locked,
            HitAction::PomodoroBreakDelta(-1),
            HitAction::PomodoroBreakDelta(1),
            alpha,
            scale,
        );

        // 3. Right controls: circular Reset (38×38) + pill Start/Pause (104×38)
        let ctrl_h = 38.0;
        let ctrl_y = cy - ctrl_h * 0.5;
        let start_w = 104.0;
        let start_x = x + w - start_w - 8.0;
        let reset_d = 38.0;
        let reset_x = start_x - reset_d - 10.0;

        let reset_hover = pointer.is_some_and(|(px, py)| {
            px >= reset_x && px <= reset_x + reset_d && py >= ctrl_y && py <= ctrl_y + reset_d
        });
        draw_frosted_button(
            pixmap,
            reset_x,
            ctrl_y,
            reset_d,
            reset_d,
            reset_hover,
            theme,
            alpha,
            scale,
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Reset,
            (reset_x + reset_d * 0.5) * scale,
            (ctrl_y + reset_d * 0.5) * scale,
            14.5 * scale,
            theme.text_primary.with_alpha(0.92 * alpha),
        );
        hits.targets.push(HitTarget {
            x: reset_x,
            y: ctrl_y,
            width: reset_d,
            height: reset_d,
            action: HitAction::PomodoroReset,
        });

        let start_hover = pointer.is_some_and(|(px, py)| {
            px >= start_x && px <= start_x + start_w && py >= ctrl_y && py <= ctrl_y + ctrl_h
        });
        draw_frosted_button(
            pixmap,
            start_x,
            ctrl_y,
            start_w,
            ctrl_h,
            start_hover,
            theme,
            alpha,
            scale,
        );
        self.draw_cached_icon(
            pixmap,
            if state.pomodoro.running {
                CachedIconId::Pause
            } else {
                CachedIconId::Play
            },
            (start_x + 26.0) * scale,
            (ctrl_y + ctrl_h * 0.5) * scale,
            13.5 * scale,
            theme.text_primary.with_alpha(alpha),
        );
        self.draw_text(
            pixmap,
            if state.pomodoro.running {
                "Pause"
            } else {
                "Start"
            },
            start_x + 42.0,
            ctrl_y + 10.5,
            13.2,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: start_x,
            y: ctrl_y,
            width: start_w,
            height: ctrl_h,
            action: HitAction::PomodoroToggle,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_stepper_pill(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        value: u32,
        locked: bool,
        dec_action: HitAction,
        inc_action: HitAction,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        if let Some(p) = rounded_rect_path(
            x * scale,
            y * scale,
            w * scale,
            h * scale,
            (h * 0.5) * scale,
        ) {
            fill_path(
                pixmap,
                &p,
                theme
                    .glass_card
                    .with_alpha((theme.glass_card.a as f32 / 255.0) * alpha),
            );
        }

        self.draw_text(
            pixmap,
            label,
            x + 14.0,
            y + 9.0,
            11.5,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );
        let val_str = format!("{value:>2}");
        self.draw_text(
            pixmap,
            &val_str,
            x + 62.0,
            y + 7.5,
            13.8,
            true,
            theme
                .text_primary
                .with_alpha((if locked { 0.65 } else { 1.0 }) * alpha),
            scale,
        );

        let btn_d = 24.0;
        let btn_y = y + (h - btn_d) * 0.5;
        let dec_x = x + w - btn_d * 2.0 - 8.0;
        let inc_x = x + w - btn_d - 4.0;
        let btn_alpha = if locked { 0.30 } else { 0.85 };

        for (bx, sym, act) in [(dec_x, "−", dec_action), (inc_x, "+", inc_action)] {
            let hov = !locked
                && pointer.is_some_and(|(px, py)| {
                    px >= bx && px <= bx + btn_d && py >= btn_y && py <= btn_y + btn_d
                });
            if hov {
                draw_circle(
                    pixmap,
                    (bx + btn_d * 0.5) * scale,
                    (btn_y + btn_d * 0.5) * scale,
                    (btn_d * 0.5) * scale,
                    Rgba::rgb(255, 255, 255).with_alpha(0.14 * alpha),
                );
            }
            self.draw_text(
                pixmap,
                sym,
                bx + 7.5,
                btn_y + 4.5,
                13.0,
                true,
                theme.text_primary.with_alpha(btn_alpha * alpha),
                scale,
            );
            if !locked {
                hits.targets.push(HitTarget {
                    x: bx,
                    y: btn_y,
                    width: btn_d,
                    height: btn_d,
                    action: act,
                });
            }
        }
    }

    /// 1:1 replica of `reminders.webp`:
    /// Orange title + orange pending count + circular `+` button,
    /// clean frameless rows with 16px circle ring + 1px bottom hairline under text,
    /// and bottom inline "New reminder" field!
    #[allow(clippy::too_many_arguments)]
    fn draw_reminders_page(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        x: f32,
        y: f32,
        w: f32,
        _h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let pending_count = state.tasks.iter().filter(|t| !t.completed).count();

        // Header row: "Reminders" (orange) on left, count (orange) + round "+" button on right
        self.draw_text(
            pixmap,
            "Reminders",
            x,
            y + 2.0,
            13.8,
            true,
            theme.reminders_orange.with_alpha(alpha),
            scale,
        );

        let plus_d = 24.0;
        let plus_x = x + w - plus_d;
        let plus_y = y;
        let plus_hover = pointer.is_some_and(|(px, py)| {
            px >= plus_x && px <= plus_x + plus_d && py >= plus_y && py <= plus_y + plus_d
        });
        draw_frosted_button(
            pixmap, plus_x, plus_y, plus_d, plus_d, plus_hover, theme, alpha, scale,
        );
        self.draw_text(
            pixmap,
            "+",
            plus_x + 7.5,
            plus_y + 4.0,
            13.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: plus_x,
            y: plus_y,
            width: plus_d,
            height: plus_d,
            action: HitAction::FocusTaskInput,
        });

        let cnt_str = format!("{pending_count}");
        self.draw_text(
            pixmap,
            &cnt_str,
            plus_x - 20.0,
            y + 2.5,
            13.8,
            true,
            theme.reminders_orange.with_alpha(alpha),
            scale,
        );

        // Task rows (up to 4 rows + inline "New reminder" row at bottom, 26px each)
        let row_h = 26.0;
        let mut ry = y + 32.0;

        for task in state.tasks.iter().take(4) {
            let row_hover = pointer
                .is_some_and(|(px, py)| px >= x && px <= x + w && py >= ry && py <= ry + row_h);
            let ring_cx = x + 9.0;
            let ring_cy = ry + row_h * 0.5 - 1.0;
            let ring_r = 7.5;

            // 16px hollow ring; checked = orange ring with 8px solid orange dot inside
            draw_rounded_border(
                pixmap,
                (ring_cx - ring_r) * scale,
                (ring_cy - ring_r) * scale,
                (ring_r * 2.0) * scale,
                (ring_r * 2.0) * scale,
                ring_r * scale,
                1.5 * scale,
                if task.completed {
                    theme.reminders_orange.with_alpha(alpha)
                } else if row_hover {
                    Rgba::rgb(255, 255, 255).with_alpha(0.72 * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.46 * alpha)
                },
            );
            if task.completed {
                draw_circle(
                    pixmap,
                    ring_cx * scale,
                    ring_cy * scale,
                    4.0 * scale,
                    theme.reminders_orange.with_alpha(alpha),
                );
            }

            self.draw_text(
                pixmap,
                &truncate(&task.title, 54),
                x + 26.0,
                ry + 4.5,
                12.5,
                false,
                if task.completed {
                    Rgba::rgb(255, 255, 255).with_alpha(0.50 * alpha)
                } else {
                    theme.text_primary.with_alpha(alpha)
                },
                scale,
            );

            // Subtle hairline running under the text (exact .isle-reminder-line)
            fill_rect(
                pixmap,
                (x + 26.0) * scale,
                (ry + row_h - 1.0) * scale,
                (w - 26.0) * scale,
                1.0 * scale,
                theme
                    .divider
                    .with_alpha((theme.divider.a as f32 / 255.0) * alpha),
            );

            // Quiet × on right on hover
            let del_w = 22.0;
            let del_x = x + w - del_w;
            let del_hover = pointer.is_some_and(|(px, py)| {
                px >= del_x && px <= del_x + del_w && py >= ry && py <= ry + row_h
            });
            if row_hover || del_hover {
                if del_hover {
                    draw_circle(
                        pixmap,
                        (del_x + del_w * 0.5) * scale,
                        ring_cy * scale,
                        9.0 * scale,
                        Rgba::rgb(255, 255, 255).with_alpha(0.12 * alpha),
                    );
                }
                self.draw_text(
                    pixmap,
                    "×",
                    del_x + 7.0,
                    ry + 3.5,
                    12.5,
                    false,
                    Rgba::rgb(255, 255, 255)
                        .with_alpha((if del_hover { 1.0 } else { 0.65 }) * alpha),
                    scale,
                );
            }
            hits.targets.push(HitTarget {
                x: del_x,
                y: ry,
                width: del_w,
                height: row_h,
                action: HitAction::DeleteTask(task.id),
            });
            hits.targets.push(HitTarget {
                x,
                y: ry,
                width: w - del_w - 2.0,
                height: row_h,
                action: HitAction::ToggleTask(task.id),
            });

            ry += row_h;
        }

        // Bottom inline "New reminder" row (faint ring + plain transparent field, exact reminders.webp!)
        if ry + row_h <= y + 154.0 {
            let ring_cx = x + 9.0;
            let ring_cy = ry + row_h * 0.5 - 1.0;
            let ring_r = 7.5;
            draw_rounded_border(
                pixmap,
                (ring_cx - ring_r) * scale,
                (ring_cy - ring_r) * scale,
                (ring_r * 2.0) * scale,
                (ring_r * 2.0) * scale,
                ring_r * scale,
                1.5 * scale,
                if state.task_input_focused {
                    theme.reminders_orange.with_alpha(0.80 * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.22 * alpha)
                },
            );

            let field_txt = if state.task_input_focused {
                if state.task_input.is_empty() {
                    "|".to_string()
                } else {
                    format!("{}|", truncate(&state.task_input, 50))
                }
            } else if !state.task_input.is_empty() {
                truncate(&state.task_input, 50)
            } else {
                "New reminder".to_string()
            };
            self.draw_text(
                pixmap,
                &field_txt,
                x + 26.0,
                ry + 4.5,
                12.5,
                false,
                if state.task_input.is_empty() && !state.task_input_focused {
                    Rgba::rgb(255, 255, 255).with_alpha(0.55 * alpha)
                } else {
                    theme.text_primary.with_alpha(alpha)
                },
                scale,
            );
            hits.targets.push(HitTarget {
                x,
                y: ry,
                width: w,
                height: row_h,
                action: HitAction::FocusTaskInput,
            });
        }
    }

    /// 1:1 replica of `clipboard.webp`:
    /// Top bar: segmented `[ Clipboard | Files ]` + icon filter strip + circular Clear button on right.
    /// Below: horizontal row of up to 4 glass cards (`134 × 103 px`, `radius = 12px`, `8px` gap).
    #[allow(clippy::too_many_arguments)]
    fn draw_shelf_page(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        x: f32,
        y: f32,
        w: f32,
        _h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let bar_h = 28.0;

        // 1. Segmented pill: [ Clipboard | Files ]
        let seg_w = 136.0;
        if let Some(p) = rounded_rect_path(
            x * scale,
            y * scale,
            seg_w * scale,
            bar_h * scale,
            (bar_h * 0.5) * scale,
        ) {
            fill_path(
                pixmap,
                &p,
                theme
                    .glass_card
                    .with_alpha((theme.glass_card.a as f32 / 255.0) * alpha),
            );
        }
        let files_mode = state.clipboard_filter == ClipboardFilter::Files;
        let inner_h = bar_h - 6.0;
        let inner_y = y + 3.0;
        for (idx, (lbl, sw, target_filter, active)) in [
            ("Clipboard", 78.0, ClipboardFilter::All, !files_mode),
            ("Files", 50.0, ClipboardFilter::Files, files_mode),
        ]
        .into_iter()
        .enumerate()
        {
            let sx = if idx == 0 { x + 3.0 } else { x + 83.0 };
            if active
                && let Some(p) = rounded_rect_path(
                    sx * scale,
                    inner_y * scale,
                    sw * scale,
                    inner_h * scale,
                    (inner_h * 0.5) * scale,
                )
            {
                fill_path(
                    pixmap,
                    &p,
                    theme
                        .glass_segment_active
                        .with_alpha((theme.glass_segment_active.a as f32 / 255.0) * alpha),
                );
            }
            self.draw_text(
                pixmap,
                lbl,
                sx + 10.0,
                inner_y + 4.5,
                11.2,
                true,
                Rgba::rgb(255, 255, 255).with_alpha((if active { 1.0 } else { 0.68 }) * alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x: sx,
                y: inner_y,
                width: sw,
                height: inner_h,
                action: HitAction::SetClipboardFilter(target_filter),
            });
        }

        // 2. Icon filter pill strip beside segmented control (All / Text / Image / Files)
        let filt_x = x + seg_w + 10.0;
        let filt_w = 112.0;
        if let Some(p) = rounded_rect_path(
            filt_x * scale,
            y * scale,
            filt_w * scale,
            bar_h * scale,
            (bar_h * 0.5) * scale,
        ) {
            fill_path(
                pixmap,
                &p,
                theme
                    .glass_card
                    .with_alpha((theme.glass_card.a as f32 / 255.0) * alpha),
            );
        }
        let filters = [
            ClipboardFilter::All,
            ClipboardFilter::Text,
            ClipboardFilter::Image,
            ClipboardFilter::Files,
        ];
        for (i, flt) in filters.iter().enumerate() {
            let fx = filt_x + 3.0 + (i as f32) * 26.5;
            let fw = 26.0;
            let active = state.clipboard_filter == *flt;
            let hov = pointer.is_some_and(|(px, py)| {
                px >= fx && px <= fx + fw && py >= inner_y && py <= inner_y + inner_h
            });
            if (active || hov)
                && let Some(p) = rounded_rect_path(
                    fx * scale,
                    inner_y * scale,
                    fw * scale,
                    inner_h * scale,
                    (inner_h * 0.5) * scale,
                )
            {
                fill_path(
                    pixmap,
                    &p,
                    if active {
                        theme
                            .glass_segment_active
                            .with_alpha((theme.glass_segment_active.a as f32 / 255.0) * alpha)
                    } else {
                        Rgba::rgb(255, 255, 255).with_alpha(0.08 * alpha)
                    },
                );
            }
            let ic = Rgba::rgb(255, 255, 255).with_alpha((if active { 1.0 } else { 0.65 }) * alpha);
            let fcx = fx + fw * 0.5;
            let fcy = inner_y + inner_h * 0.5;
            let icon_id = match flt {
                ClipboardFilter::All => CachedIconId::Clipboard,
                ClipboardFilter::Text => CachedIconId::TextLines,
                ClipboardFilter::Image => CachedIconId::Image,
                ClipboardFilter::Files => CachedIconId::File,
            };
            self.draw_cached_icon(pixmap, icon_id, fcx * scale, fcy * scale, 12.0 * scale, ic);
            hits.targets.push(HitTarget {
                x: fx,
                y: inner_y,
                width: fw,
                height: inner_h,
                action: HitAction::SetClipboardFilter(*flt),
            });
        }

        // 3. Circular Trash/Clear button on right (2-click safety confirm!)
        let confirming = state.clear_confirm_until.is_some();
        let trash_w = if confirming { 64.0 } else { 28.0 };
        let trash_x = x + w - trash_w;
        let trash_hover = pointer.is_some_and(|(px, py)| {
            px >= trash_x && px <= trash_x + trash_w && py >= y && py <= y + bar_h
        });
        if confirming {
            if let Some(p) = rounded_rect_path(
                trash_x * scale,
                y * scale,
                trash_w * scale,
                bar_h * scale,
                (bar_h * 0.5) * scale,
            ) {
                fill_path(
                    pixmap,
                    &p,
                    Rgba::rgb(255, 69, 58)
                        .with_alpha((if trash_hover { 0.75 } else { 0.55 }) * alpha),
                );
            }
            self.draw_text(
                pixmap,
                "¿Seguro?",
                trash_x + 8.0,
                y + 7.5,
                10.5,
                true,
                Rgba::rgb(255, 255, 255).with_alpha(alpha),
                scale,
            );
        } else {
            draw_frosted_button(
                pixmap,
                trash_x,
                y,
                trash_w,
                bar_h,
                trash_hover,
                theme,
                alpha,
                scale,
            );
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Trash,
                (trash_x + trash_w * 0.5) * scale,
                (y + bar_h * 0.5) * scale,
                13.0 * scale,
                theme.text_primary.with_alpha(0.90 * alpha),
            );
        }
        hits.targets.push(HitTarget {
            x: trash_x,
            y,
            width: trash_w,
            height: bar_h,
            action: HitAction::ClearClipboard,
        });

        // 4. Horizontal row of up to 4 glass cards (134 × 104, radius 12px, gap 8px — exact clipboard.webp!)
        let filtered: Vec<_> = state
            .clipboard_items
            .iter()
            .filter(|e| match state.clipboard_filter {
                ClipboardFilter::All => true,
                ClipboardFilter::Text => e.kind == ClipboardKind::Text,
                ClipboardFilter::Image => e.kind == ClipboardKind::Image,
                ClipboardFilter::Files => e.kind == ClipboardKind::Files,
            })
            .take(4)
            .collect();

        let cards_y = y + bar_h + 12.0;
        let card_w = 134.0;
        let card_h = 104.0;
        let card_gap = 8.0;

        if filtered.is_empty() {
            self.draw_text(
                pixmap,
                "Sin elementos en el portapapeles",
                x + 4.0,
                cards_y + 34.0,
                13.0,
                true,
                Rgba::rgb(255, 255, 255).with_alpha(0.75 * alpha),
                scale,
            );
            self.draw_text(
                pixmap,
                "Copia texto, capturas o archivos y aparecerán aquí",
                x + 4.0,
                cards_y + 54.0,
                11.2,
                false,
                theme.text_secondary.with_alpha(0.76 * alpha),
                scale,
            );
            return;
        }

        for (i, entry) in filtered.iter().enumerate() {
            let cx = x + (i as f32) * (card_w + card_gap);
            let hovered = pointer.is_some_and(|(px, py)| {
                px >= cx && px <= cx + card_w && py >= cards_y && py <= cards_y + card_h
            });
            let bg = if hovered {
                theme.glass_card_hover
            } else {
                theme.glass_card
            };
            if let Some(p) = rounded_rect_path(
                cx * scale,
                cards_y * scale,
                card_w * scale,
                card_h * scale,
                12.0 * scale,
            ) {
                fill_path(pixmap, &p, bg.with_alpha((bg.a as f32 / 255.0) * alpha));
            }

            // Card header: tiny colored type icon + tag
            let (tag, tag_col) = match entry.kind {
                ClipboardKind::Image => ("Imagen", theme.signal_green),
                ClipboardKind::Files => ("Archivo", theme.reminders_orange),
                ClipboardKind::Text => ("Texto", theme.signal_blue),
            };
            let badge_x = cx + 10.0;
            let badge_y = cards_y + 10.0;
            if let Some(bp) = rounded_rect_path(
                badge_x * scale,
                badge_y * scale,
                16.0 * scale,
                16.0 * scale,
                5.0 * scale,
            ) {
                fill_path(pixmap, &bp, tag_col.with_alpha(0.28 * alpha));
            }
            let kind_icon = match entry.kind {
                ClipboardKind::Image => CachedIconId::Image,
                ClipboardKind::Files => CachedIconId::File,
                ClipboardKind::Text => CachedIconId::TextLines,
            };
            self.draw_cached_icon(
                pixmap,
                kind_icon,
                (badge_x + 8.0) * scale,
                (badge_y + 8.0) * scale,
                10.0 * scale,
                tag_col.with_alpha(alpha),
            );
            self.draw_text(
                pixmap,
                tag,
                badge_x + 22.0,
                badge_y + 2.0,
                10.5,
                false,
                theme.text_secondary.with_alpha(0.84 * alpha),
                scale,
            );

            // Multi-line wrapped card body (up to 3 crisp lines, 16 chars/line)
            for (line_idx, line) in wrap_lines(&entry.preview, 16, 3).iter().enumerate() {
                self.draw_text(
                    pixmap,
                    line,
                    cx + 10.0,
                    cards_y + 34.0 + (line_idx as f32) * 16.5,
                    11.5,
                    line_idx == 0 && entry.kind != ClipboardKind::Text,
                    theme.text_primary.with_alpha(0.95 * alpha),
                    scale,
                );
            }

            hits.targets.push(HitTarget {
                x: cx,
                y: cards_y,
                width: card_w,
                height: card_h,
                action: HitAction::SelectClipboardItem(entry.index),
            });
        }
    }

    /// 1:1 replica of `calendar.webp`:
    /// Left (196px): RED UPPERCASE month + grey year + `<` `>` + 7-col grid with solid red `#ff453a` today circle.
    /// Right (344px): "Hoy, 10 Diciembre" + event rows (`rgba(255,255,255,0.08)`, `7px` radius) + quiet bottom strip.
    #[allow(clippy::too_many_arguments)]
    fn draw_calendar_page(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let today = clock::now().date_naive();
        let view_year = state.calendar_year;
        let view_month = state.calendar_month;
        let viewing_current = view_year == today.year() && view_month == today.month();
        let selected_day =
            state
                .calendar_selected_day
                .unwrap_or(if viewing_current { today.day() } else { 1 });

        // ── Left Month Column (196px wide, exact .isle-cal-month) ──
        let month_w = 196.0;
        let month_name = spanish_month_full(view_month).to_uppercase();
        self.draw_text(
            pixmap,
            &month_name,
            x,
            y + 2.0,
            11.5,
            true,
            theme.calendar_red.with_alpha(alpha),
            scale,
        );
        let year_x = x + (month_name.chars().count() as f32) * 7.6 + 6.0;
        self.draw_text(
            pixmap,
            &format!("{view_year}"),
            year_x,
            y + 2.0,
            11.5,
            true,
            theme.text_secondary.with_alpha(0.75 * alpha),
            scale,
        );

        // `<` and `>` arrows on right of month column
        let arrow_w = 18.0;
        let next_x = x + month_w - arrow_w;
        let prev_x = next_x - arrow_w - 2.0;
        for (ax, sym, act) in [
            (prev_x, "‹", HitAction::CalendarPrevMonth),
            (next_x, "›", HitAction::CalendarNextMonth),
        ] {
            let hov = pointer.is_some_and(|(px, py)| {
                px >= ax && px <= ax + arrow_w && py >= y && py <= y + 18.0
            });
            if hov {
                draw_circle(
                    pixmap,
                    (ax + arrow_w * 0.5) * scale,
                    (y + 9.0) * scale,
                    9.0 * scale,
                    Rgba::rgb(255, 255, 255).with_alpha(0.12 * alpha),
                );
            }
            self.draw_text(
                pixmap,
                sym,
                ax + 6.0,
                y,
                13.0,
                true,
                theme.text_primary.with_alpha(0.84 * alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x: ax,
                y,
                width: arrow_w,
                height: 18.0,
                action: act,
            });
        }

        // Weekday headers
        let cell_w = 28.0;
        let weekdays = ["L", "M", "X", "J", "V", "S", "D"];
        for (i, wd) in weekdays.iter().enumerate() {
            self.draw_text(
                pixmap,
                wd,
                x + 9.0 + (i as f32) * cell_w,
                y + 22.0,
                9.5,
                true,
                theme.text_secondary.with_alpha(0.72 * alpha),
                scale,
            );
        }

        // Days grid (exact 19px circular pills, solid red #ff453a on today)
        let first = NaiveDate::from_ymd_opt(view_year, view_month, 1).unwrap_or(today);
        let start_col = first.weekday().num_days_from_monday() as i32;
        let days_count = days_in_month(view_year, view_month);
        let total_rows = ((start_col + days_count as i32 + 6) / 7).max(5);
        let row_step = if total_rows >= 6 { 18.5 } else { 21.0 };
        let day_d = if total_rows >= 6 { 17.0 } else { 19.0 };

        for day in 1..=days_count {
            let idx = start_col + (day as i32) - 1;
            let col = (idx % 7) as f32;
            let row = (idx / 7) as f32;
            let cx = x + col * cell_w + (cell_w - day_d) * 0.5;
            let cy = y + 38.0 + row * row_step;
            let is_today = viewing_current && day == today.day();
            let is_selected = day == selected_day && !is_today;
            let has_event = state
                .calendar_event_days
                .contains(&(view_year, view_month, day));
            let hovered = pointer.is_some_and(|(px, py)| {
                px >= cx && px <= cx + day_d && py >= cy && py <= cy + day_d
            });

            if is_today || is_selected || hovered {
                let disc_col = if is_today {
                    theme.calendar_today_bg.with_alpha(alpha)
                } else if is_selected {
                    Rgba::rgb(255, 255, 255).with_alpha(0.24 * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.14 * alpha)
                };
                draw_circle(
                    pixmap,
                    (cx + day_d * 0.5) * scale,
                    (cy + day_d * 0.5) * scale,
                    (day_d * 0.5) * scale,
                    disc_col,
                );
            }

            let is_weekend = (idx % 7) >= 5;
            let lbl = format!("{day}");
            let tx_off = if day < 10 { 6.0 } else { 3.0 };
            self.draw_text(
                pixmap,
                &lbl,
                cx + tx_off,
                cy + 2.5,
                10.2,
                true,
                if is_today {
                    Rgba::rgb(255, 255, 255).with_alpha(alpha)
                } else if is_weekend {
                    theme.text_secondary.with_alpha(0.75 * alpha)
                } else {
                    theme.text_primary.with_alpha(alpha)
                },
                scale,
            );

            if has_event {
                draw_circle(
                    pixmap,
                    (cx + day_d * 0.5) * scale,
                    (cy + day_d - 1.5) * scale,
                    1.5 * scale,
                    if is_today {
                        Rgba::rgb(255, 255, 255).with_alpha(alpha)
                    } else {
                        Rgba::rgb(255, 255, 255).with_alpha(0.70 * alpha)
                    },
                );
            }

            hits.targets.push(HitTarget {
                x: cx,
                y: cy,
                width: day_d,
                height: day_d,
                action: HitAction::SelectCalendarDay(day),
            });
        }

        // ── Right Agenda Column (exact calendar.webp right column) ──
        let rx = x + month_w + 22.0;
        let rw = w - month_w - 22.0;

        let day_heading = if viewing_current && selected_day == today.day() {
            format!("Hoy, {} {}", today.day(), spanish_month_full(today.month()))
        } else {
            format!("{selected_day} {}", spanish_month_full(view_month))
        };
        self.draw_text(
            pixmap,
            &day_heading,
            rx,
            y,
            13.8,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        if !viewing_current || selected_day != today.day() {
            let today_w = 42.0;
            let today_h = 20.0;
            let today_x = rx + rw - today_w;
            let hov = pointer.is_some_and(|(px, py)| {
                px >= today_x && px <= today_x + today_w && py >= y && py <= y + today_h
            });
            draw_frosted_button(
                pixmap, today_x, y, today_w, today_h, hov, theme, alpha, scale,
            );
            self.draw_text(
                pixmap,
                "Hoy",
                today_x + 10.0,
                y + 3.5,
                10.5,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x: today_x,
                y,
                width: today_w,
                height: today_h,
                action: HitAction::CalendarToday,
            });
        }

        // Selected day event info / clean status rows
        let has_selected_event =
            state
                .calendar_event_days
                .contains(&(view_year, view_month, selected_day));

        let row_y = y + 28.0;
        if has_selected_event {
            if let Some(p) = rounded_rect_path(
                rx * scale,
                row_y * scale,
                rw * scale,
                28.0 * scale,
                8.0 * scale,
            ) {
                fill_path(
                    pixmap,
                    &p,
                    theme
                        .glass_card
                        .with_alpha((theme.glass_card.a as f32 / 255.0) * alpha),
                );
            }
            draw_circle(
                pixmap,
                (rx + 14.0) * scale,
                (row_y + 14.0) * scale,
                3.5 * scale,
                theme.reminders_orange.with_alpha(alpha),
            );
            self.draw_text(
                pixmap,
                "Evento programado (.ics)",
                rx + 26.0,
                row_y + 7.5,
                12.0,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
        } else {
            self.draw_text(
                pixmap,
                "Sin eventos para este día",
                rx,
                row_y + 10.0,
                12.2,
                true,
                theme.text_secondary.with_alpha(0.75 * alpha),
                scale,
            );
            self.draw_text(
                pixmap,
                "Coloca archivos .ics en ~/.local/share/isle/",
                rx,
                row_y + 30.0,
                10.8,
                false,
                theme.text_secondary.with_alpha(0.58 * alpha),
                scale,
            );
        }

        // Subtle bottom world-clock / system strip (exact .isle-cal-world-strip!)
        let strip_y = y + h - 22.0;
        fill_rect(
            pixmap,
            rx * scale,
            strip_y * scale,
            rw * scale,
            1.0 * scale,
            theme
                .divider
                .with_alpha((theme.divider.a as f32 / 255.0) * alpha),
        );
        let mut parts: Vec<String> = vec![format!("Local {}", clock::now().format("%H:%M"))];
        if let Some(b) = state.brightness_percent {
            parts.push(format!("Brillo {b}%"));
        }
        if let Some(bat) = state.battery {
            parts.push(format!("Batería {}%", bat.percent));
        }
        self.draw_text(
            pixmap,
            &parts.join("   ·   "),
            rx + 2.0,
            strip_y + 6.0,
            10.5,
            false,
            theme.text_secondary.with_alpha(0.78 * alpha),
            scale,
        );
    }

    /// 1:1 replica of `notifications.webp`:
    /// Header: "Notifications" + frosted "Clear" pill on right.
    /// Stacked glass notification cards (`radius = 12px`, `rgba(255,255,255,0.08)`).
    #[allow(clippy::too_many_arguments)]
    fn draw_notifications_page(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        x: f32,
        y: f32,
        w: f32,
        _h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;

        self.draw_text(
            pixmap,
            "Notifications",
            x,
            y + 2.0,
            13.5,
            true,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );

        if !state.recent_notifications.is_empty() {
            let clear_w = 56.0;
            let clear_h = 24.0;
            let clear_x = x + w - clear_w;
            let clear_hover = pointer.is_some_and(|(px, py)| {
                px >= clear_x && px <= clear_x + clear_w && py >= y && py <= y + clear_h
            });
            draw_frosted_button(
                pixmap,
                clear_x,
                y,
                clear_w,
                clear_h,
                clear_hover,
                theme,
                alpha,
                scale,
            );
            self.draw_text(
                pixmap,
                "Clear",
                clear_x + 12.0,
                y + 5.0,
                11.5,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x: clear_x,
                y,
                width: clear_w,
                height: clear_h,
                action: HitAction::ClearNotifications,
            });
        }

        if state.recent_notifications.is_empty() {
            self.draw_text(
                pixmap,
                "Sin notificaciones recientes",
                x,
                y + 46.0,
                13.2,
                true,
                theme.text_primary.with_alpha(0.84 * alpha),
                scale,
            );
            self.draw_text(
                pixmap,
                "Modo Monitor activo — las alertas entrantes aparecerán aquí",
                x,
                y + 66.0,
                11.2,
                false,
                theme.text_secondary.with_alpha(0.72 * alpha),
                scale,
            );
            return;
        }

        let card_h = 52.0;
        let card_gap = 6.0;
        let start_y = y + 32.0;

        for (i, n) in state.recent_notifications.iter().take(2).enumerate() {
            let cy = start_y + (i as f32) * (card_h + card_gap);
            hits.cards.push((x, cy, w, card_h));
            let hov = pointer
                .is_some_and(|(px, py)| px >= x && px <= x + w && py >= cy && py <= cy + card_h);
            let bg = if hov {
                theme.glass_card_hover
            } else {
                theme.glass_card
            };
            if let Some(p) = rounded_rect_path(
                x * scale,
                cy * scale,
                w * scale,
                card_h * scale,
                12.0 * scale,
            ) {
                fill_path(pixmap, &p, bg.with_alpha((bg.a as f32 / 255.0) * alpha));
            }

            // 22×22 rounded icon tile (exact .isle-notification-glyph)
            let tile_x = x + 10.0;
            let tile_y = cy + 10.0;
            if let Some(tp) = rounded_rect_path(
                tile_x * scale,
                tile_y * scale,
                22.0 * scale,
                22.0 * scale,
                6.0 * scale,
            ) {
                fill_path(pixmap, &tp, theme.signal_blue.with_alpha(0.32 * alpha));
            }
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Bell,
                (tile_x + 11.0) * scale,
                (tile_y + 11.0) * scale,
                12.5 * scale,
                Rgba::rgb(255, 255, 255).with_alpha(alpha),
            );

            let title = if n.summary.is_empty() {
                truncate(&n.app, 42)
            } else {
                format!("{} · {}", truncate(&n.app, 16), truncate(&n.summary, 32))
            };
            self.draw_text(
                pixmap,
                &title,
                x + 42.0,
                cy + 9.0,
                12.2,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
            if !n.body.is_empty() {
                self.draw_text(
                    pixmap,
                    &truncate(&n.body, 58),
                    x + 42.0,
                    cy + 27.0,
                    11.5,
                    false,
                    theme.text_secondary.with_alpha(0.80 * alpha),
                    scale,
                );
            }
            self.draw_text(
                pixmap,
                &n.time_label,
                x + w - 44.0,
                cy + 10.0,
                10.8,
                false,
                theme.text_secondary.with_alpha(0.72 * alpha),
                scale,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        font_size_logical: f32,
        bold: bool,
        color: Rgba,
        scale: f32,
    ) {
        if color.a == 0 || text.is_empty() {
            return;
        }
        let font_px = font_size_logical * scale;
        let style_key = (((font_px * 100.0).round().max(1.0) as u32) << 1) | u32::from(bold);
        self.text_cache_gen = self.text_cache_gen.wrapping_add(1);
        let current_gen = self.text_cache_gen;

        let origin_x = (x * scale).round() as i32;
        let origin_y = (y * scale).round() as i32;

        // Fast path: blit cached rasterized glyph mask with dynamic color/alpha tinting.
        if let Some(entry) = self
            .text_cache
            .get_mut(&style_key)
            .and_then(|m| m.get_mut(text))
        {
            entry.last_used = current_gen;
            blit_cached_text(pixmap, entry, origin_x, origin_y, color);
            return;
        }

        // Cache miss: shape & rasterize once with white base color so monochrome text is reusable across all colors/alphas.
        let line_h = (font_px * 1.25).ceil();
        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_px, line_h));
        buffer.set_size(
            &mut self.font_system,
            Some(800.0 * scale),
            Some(line_h * 2.0),
        );

        let family =
            if self.font_family.eq_ignore_ascii_case("sans serif") || self.font_family.is_empty() {
                Family::SansSerif
            } else {
                Family::Name(&self.font_family)
            };
        let mut attrs = Attrs::new().family(family);
        if bold {
            attrs = attrs.weight(Weight::SEMIBOLD);
        }

        buffer.set_text(&mut self.font_system, text, &attrs, Shaping::Advanced);
        buffer.shape_until_scroll(&mut self.font_system, false);

        let mut samples: Vec<(i32, i32, u8, u8, u8, u8)> = Vec::new();
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        let mut is_mono = true;

        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            CosmicColor::rgba(255, 255, 255, 255),
            |gx, gy, _gw, _gh, glyph_color| {
                let sa = glyph_color.a();
                if sa == 0 {
                    return;
                }
                let (r, g, b) = (glyph_color.r(), glyph_color.g(), glyph_color.b());
                if r != 255 || g != 255 || b != 255 {
                    is_mono = false;
                }
                if gx < min_x {
                    min_x = gx;
                }
                if gy < min_y {
                    min_y = gy;
                }
                if gx > max_x {
                    max_x = gx;
                }
                if gy > max_y {
                    max_y = gy;
                }
                samples.push((gx, gy, r, g, b, sa));
            },
        );

        let cached = if samples.is_empty() {
            CachedText {
                min_x: 0,
                min_y: 0,
                width: 0,
                height: 0,
                pixels: CachedPixels::Alpha(Vec::new()),
                last_used: current_gen,
            }
        } else {
            let cw = max_x - min_x + 1;
            let ch = max_y - min_y + 1;
            let pixels = if is_mono {
                let mut mask = vec![0u8; (cw * ch) as usize];
                for &(gx, gy, _, _, _, sa) in &samples {
                    let idx = ((gy - min_y) * cw + (gx - min_x)) as usize;
                    let dst_a = mask[idx] as u32;
                    let src_a = sa as u32;
                    mask[idx] = (src_a + (dst_a * (255 - src_a) + 127) / 255).min(255) as u8;
                }
                CachedPixels::Alpha(mask)
            } else {
                let mut rgba = vec![0u8; (cw * ch * 4) as usize];
                for &(gx, gy, r, g, b, sa) in &samples {
                    let idx = (((gy - min_y) * cw + (gx - min_x)) * 4) as usize;
                    blend_premul_pixel(&mut rgba[idx..idx + 4], r, g, b, sa);
                }
                CachedPixels::Rgba(rgba)
            };
            CachedText {
                min_x,
                min_y,
                width: cw,
                height: ch,
                pixels,
                last_used: current_gen,
            }
        };

        blit_cached_text(pixmap, &cached, origin_x, origin_y, color);

        // Keep cache bounded (~256 unique strings, < ~400 KB) by evicting cold entries.
        if self.text_cache_count >= 256 {
            let cutoff = current_gen.saturating_sub(96);
            let mut kept = 0usize;
            self.text_cache.retain(|_, bucket| {
                bucket.retain(|_, v| v.last_used >= cutoff);
                kept += bucket.len();
                !bucket.is_empty()
            });
            self.text_cache_count = kept;
            if self.text_cache_count >= 224 {
                self.text_cache.clear();
                self.text_cache_count = 0;
            }
        }

        let bucket = self.text_cache.entry(style_key).or_default();
        if bucket.insert(text.to_string(), cached).is_none() {
            self.text_cache_count += 1;
        }
    }

    fn draw_cached_icon(
        &mut self,
        pixmap: &mut Pixmap,
        icon: CachedIconId,
        cx_px: f32,
        cy_px: f32,
        size_px: f32,
        color: Rgba,
    ) {
        if color.a == 0 || size_px <= 0.5 {
            return;
        }
        let size_tenths = (size_px * 10.0).round().max(1.0) as u32;
        let key = (icon, size_tenths);
        let origin_x = cx_px.round() as i32;
        let origin_y = cy_px.round() as i32;

        if let Some(cached) = self.icon_cache.get(&key) {
            blit_cached_text(pixmap, cached, origin_x, origin_y, color);
            return;
        }

        // Rasterize the icon once into a tiny scratch pixmap in white; its alpha channel
        // becomes a reusable coverage mask for any tint/opacity.
        let dim = (size_px.ceil() as u32 + 12).max(16);
        let half = (dim / 2) as f32;
        let Some(mut scratch) = Pixmap::new(dim, dim) else {
            return;
        };
        let white = Rgba::rgb(255, 255, 255);
        match icon {
            CachedIconId::Sun => icons::draw_sun(&mut scratch, half, half, size_px, white),
            CachedIconId::Mic => icons::draw_mic(&mut scratch, half, half, size_px, white),
            CachedIconId::MicMuted => {
                icons::draw_mic_muted(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Play => {
                icons::draw_play_pause(&mut scratch, half, half, size_px, false, white)
            }
            CachedIconId::Pause => {
                icons::draw_play_pause(&mut scratch, half, half, size_px, true, white)
            }
            CachedIconId::Reset => icons::draw_reset(&mut scratch, half, half, size_px, white),
            CachedIconId::Timer => icons::draw_timer_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::Clipboard => {
                icons::draw_clipboard_icon(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Calendar => {
                icons::draw_calendar_icon(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Usage => icons::draw_usage_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::AgyMark => icons::draw_agy_mark(&mut scratch, half, half, size_px, white),
            CachedIconId::Bell => icons::draw_bell(&mut scratch, half, half, size_px, white),
            CachedIconId::Check => icons::draw_check(&mut scratch, half, half, size_px, white),
            CachedIconId::Bolt => icons::draw_bolt(&mut scratch, half, half, size_px, white),
            CachedIconId::Trash => icons::draw_trash(&mut scratch, half, half, size_px, white),
            CachedIconId::Shelf => icons::draw_shelf_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::Reminders => {
                icons::draw_reminders_icon(&mut scratch, half, half, size_px, white)
            }
            CachedIconId::Image => icons::draw_image_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::File => icons::draw_file_icon(&mut scratch, half, half, size_px, white),
            CachedIconId::TextLines => {
                icons::draw_text_lines_icon(&mut scratch, half, half, size_px, white)
            }
        }

        let data = scratch.data();
        let dim_i = dim as i32;
        let half_i = (dim / 2) as i32;
        let mut min_x = dim_i;
        let mut min_y = dim_i;
        let mut max_x = -1i32;
        let mut max_y = -1i32;

        for y in 0..dim_i {
            for x in 0..dim_i {
                let a = data[((y * dim_i + x) * 4 + 3) as usize];
                if a > 0 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }

        let cached = if max_x < min_x {
            CachedText {
                min_x: 0,
                min_y: 0,
                width: 0,
                height: 0,
                pixels: CachedPixels::Alpha(Vec::new()),
                last_used: 0,
            }
        } else {
            let cw = max_x - min_x + 1;
            let ch = max_y - min_y + 1;
            let mut mask = vec![0u8; (cw * ch) as usize];
            for y in min_y..=max_y {
                for x in min_x..=max_x {
                    let a = data[((y * dim_i + x) * 4 + 3) as usize];
                    mask[((y - min_y) * cw + (x - min_x)) as usize] = a;
                }
            }
            CachedText {
                min_x: min_x - half_i,
                min_y: min_y - half_i,
                width: cw,
                height: ch,
                pixels: CachedPixels::Alpha(mask),
                last_used: 0,
            }
        };

        blit_cached_text(pixmap, &cached, origin_x, origin_y, color);
        if self.icon_cache.len() >= 128 {
            self.icon_cache.clear();
        }
        self.icon_cache.insert(key, cached);
    }
}

/// Builds a slim `FontSystem` loading only the configured family (regular/semibold/bold) plus
/// sans-serif and emoji fallbacks via `fc-match`, avoiding indexing hundreds of unused system fonts.
fn build_slim_font_system(font_family: &str) -> FontSystem {
    let mut queries: Vec<String> = Vec::with_capacity(7);
    let trimmed = font_family.trim();
    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("sans serif") {
        queries.push(trimmed.to_string());
        queries.push(format!("{trimmed}:weight=semibold"));
        queries.push(format!("{trimmed}:weight=bold"));
    }
    queries.push("sans-serif".to_string());
    queries.push("sans-serif:weight=semibold".to_string());
    queries.push("sans-serif:weight=bold".to_string());
    queries.push("Noto Color Emoji".to_string());

    let mut seen = HashSet::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for q in &queries {
        if let Ok(out) = Command::new("fc-match")
            .args(["--format=%{file}", q])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            && out.status.success()
            && let Ok(raw) = String::from_utf8(out.stdout)
        {
            let p = PathBuf::from(raw.trim());
            if p.is_file() && seen.insert(p.clone()) {
                paths.push(p);
            }
        }
    }

    if paths.is_empty() {
        return FontSystem::new();
    }

    let mut db = cosmic_text::fontdb::Database::new();
    for path in &paths {
        let _ = db.load_font_file(path);
    }
    if db.is_empty() {
        return FontSystem::new();
    }

    let first_family = db
        .faces()
        .next()
        .and_then(|f| f.families.first())
        .map(|(name, _)| name.clone());
    if let Some(first_family) = first_family {
        db.set_sans_serif_family(first_family);
    }

    let locale = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .ok()
        .and_then(|s| s.split('.').next().map(|l| l.replace('_', "-")))
        .filter(|s| !s.is_empty() && s != "C" && s != "POSIX")
        .unwrap_or_else(|| "en-US".to_string());

    FontSystem::new_with_locale_and_db(locale, db)
}

/// Copies a pre-rendered capsule pixmap directly into a freshly cleared target pixmap.
fn copy_pixmap_opaque(dst: &mut Pixmap, src: &Pixmap, dst_x: i32, dst_y: i32) {
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    let sw = src.width() as i32;
    let sh = src.height() as i32;

    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + sw).min(dw);
    let y1 = (dst_y + sh).min(dh);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let src_data = src.data();
    let dst_data = dst.data_mut();
    let src_stride = (sw * 4) as usize;
    let dst_stride = (dw * 4) as usize;
    let copy_bytes = ((x1 - x0) * 4) as usize;
    let src_x_off = ((x0 - dst_x) * 4) as usize;
    let dst_x_off = (x0 * 4) as usize;

    for row in y0..y1 {
        let s_off = ((row - dst_y) as usize) * src_stride + src_x_off;
        let d_off = (row as usize) * dst_stride + dst_x_off;
        dst_data[d_off..d_off + copy_bytes].copy_from_slice(&src_data[s_off..s_off + copy_bytes]);
    }
}

fn clear_rgba_rect(buf: &mut [u8], row_stride: usize, rect: PixelRect) {
    if rect.is_empty() {
        return;
    }
    let bx0 = (rect.x0 * 4) as usize;
    let bx1 = (rect.x1 * 4) as usize;
    for row in rect.y0..rect.y1 {
        let off = (row as usize) * row_stride;
        buf[off + bx0..off + bx1].fill(0);
    }
}

fn blit_cached_text(
    pixmap: &mut Pixmap,
    cached: &CachedText,
    origin_x: i32,
    origin_y: i32,
    color: Rgba,
) {
    if cached.width <= 0 || cached.height <= 0 {
        return;
    }
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let base_x = origin_x + cached.min_x;
    let base_y = origin_y + cached.min_y;
    let x_start = base_x.max(0);
    let y_start = base_y.max(0);
    let x_end = (base_x + cached.width).min(w);
    let y_end = (base_y + cached.height).min(h);
    if x_start >= x_end || y_start >= y_end {
        return;
    }

    let pixels = pixmap.data_mut();
    let cw = cached.width;
    let ca = color.a as u32;

    match &cached.pixels {
        CachedPixels::Alpha(mask) => {
            for row in y_start..y_end {
                let src_row = ((row - base_y) * cw) as usize;
                let dst_row = (row * w) as usize;
                for col in x_start..x_end {
                    let cov = mask[src_row + (col - base_x) as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let sa = if ca == 255 {
                        cov
                    } else {
                        (cov * ca + 127) / 255
                    };
                    if sa == 0 {
                        continue;
                    }
                    let idx = (dst_row + col as usize) * 4;
                    blend_premul_pixel(
                        &mut pixels[idx..idx + 4],
                        color.r,
                        color.g,
                        color.b,
                        sa as u8,
                    );
                }
            }
        }
        CachedPixels::Rgba(rgba) => {
            for row in y_start..y_end {
                let src_row = ((row - base_y) * cw) as usize;
                let dst_row = (row * w) as usize;
                for col in x_start..x_end {
                    let s_idx = (src_row + (col - base_x) as usize) * 4;
                    let sa = rgba[s_idx + 3] as u32;
                    if sa == 0 {
                        continue;
                    }
                    let eff_a = if ca == 255 { sa } else { (sa * ca + 127) / 255 };
                    if eff_a == 0 {
                        continue;
                    }
                    let sr = if ca == 255 {
                        rgba[s_idx] as u32
                    } else {
                        (rgba[s_idx] as u32 * ca + 127) / 255
                    };
                    let sg = if ca == 255 {
                        rgba[s_idx + 1] as u32
                    } else {
                        (rgba[s_idx + 1] as u32 * ca + 127) / 255
                    };
                    let sb = if ca == 255 {
                        rgba[s_idx + 2] as u32
                    } else {
                        (rgba[s_idx + 2] as u32 * ca + 127) / 255
                    };
                    let inv = 255 - eff_a;
                    let idx = (dst_row + col as usize) * 4;
                    pixels[idx] = (sr + (pixels[idx] as u32 * inv + 127) / 255).min(255) as u8;
                    pixels[idx + 1] =
                        (sg + (pixels[idx + 1] as u32 * inv + 127) / 255).min(255) as u8;
                    pixels[idx + 2] =
                        (sb + (pixels[idx + 2] as u32 * inv + 127) / 255).min(255) as u8;
                    pixels[idx + 3] =
                        (eff_a + (pixels[idx + 3] as u32 * inv + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

#[inline]
fn blend_premul_pixel(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: u8) {
    let alpha = sa as u32;
    let inv = 255 - alpha;
    let sr_p = (sr as u32 * alpha + 127) / 255;
    let sg_p = (sg as u32 * alpha + 127) / 255;
    let sb_p = (sb as u32 * alpha + 127) / 255;

    dst[0] = (sr_p + (dst[0] as u32 * inv + 127) / 255).min(255) as u8;
    dst[1] = (sg_p + (dst[1] as u32 * inv + 127) / 255).min(255) as u8;
    dst[2] = (sb_p + (dst[2] as u32 * inv + 127) / 255).min(255) as u8;
    dst[3] = (alpha + (dst[3] as u32 * inv + 127) / 255).min(255) as u8;
}

fn to_skia_color(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn fill_path(pixmap: &mut Pixmap, path: &Path, color: Rgba) {
    if color.a == 0 {
        return;
    }
    let mut paint = Paint::default();
    paint.set_color(to_skia_color(color));
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Draws zickrian/isle's signature specular glass edge (brighter on top, gentler on bottom)
/// via `FillRule::EvenOdd` + vertical `LinearGradient` (100% immune to hairline_aa panics).
#[allow(clippy::too_many_arguments)]
fn draw_glass_rim_gradient(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    thickness: f32,
    top_color: Rgba,
    bottom_color: Rgba,
) {
    if (top_color.a == 0 && bottom_color.a == 0) || w <= thickness * 2.0 || h <= thickness * 2.0 {
        return;
    }
    let mut pb = PathBuilder::new();
    append_rounded_rect(&mut pb, x, y, w, h, r);
    append_rounded_rect(
        &mut pb,
        x + thickness,
        y + thickness,
        w - thickness * 2.0,
        h - thickness * 2.0,
        (r - thickness).max(0.0),
    );
    let Some(path) = pb.finish() else {
        return;
    };
    let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x, y + h),
        vec![
            GradientStop::new(0.0, to_skia_color(top_color)),
            GradientStop::new(1.0, to_skia_color(bottom_color)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::EvenOdd,
        Transform::identity(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_top_highlight_rim(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    alpha: f32,
    scale: f32,
) {
    draw_glass_rim_gradient(
        pixmap,
        x,
        y,
        w,
        h,
        r,
        1.0 * scale,
        Rgba::rgb(255, 255, 255).with_alpha(0.14 * alpha),
        Rgba::new(255, 255, 255, 0),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_rounded_border(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    thickness: f32,
    color: Rgba,
) {
    if color.a == 0 || w <= thickness * 2.0 || h <= thickness * 2.0 || thickness <= 0.0 {
        return;
    }
    let mut pb = PathBuilder::new();
    append_rounded_rect(&mut pb, x, y, w, h, r);
    append_rounded_rect(
        &mut pb,
        x + thickness,
        y + thickness,
        w - thickness * 2.0,
        h - thickness * 2.0,
        (r - thickness).max(0.0),
    );
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(color));
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::EvenOdd,
            Transform::identity(),
            None,
        );
    }
}

fn fill_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
    let sx = x.round();
    let sy = y.round();
    let sw = w.round().max(1.0);
    let sh = h.round().max(1.0);
    if let Some(rect) = Rect::from_xywh(sx, sy, sw, sh) {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(color));
        paint.anti_alias = false;
        pixmap.fill_rect(rect, &paint, Transform::identity(), None);
    }
}

fn draw_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Rgba) {
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        fill_path(pixmap, &path, color);
    }
}

/// Top-lit circular alert badge matching `badgeStyle()` in `zickrian/isle/src/peek.js`.
#[allow(clippy::too_many_arguments)]
fn draw_top_lit_badge(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Rgba,
    tinted: bool,
    alpha: f32,
    scale: f32,
) {
    let (top_a, bot_a) = if tinted { (0.34, 0.16) } else { (0.16, 0.08) };
    let Some(path) = PathBuilder::from_circle(cx * scale, cy * scale, radius * scale) else {
        return;
    };
    let Some(shader) = LinearGradient::new(
        Point::from_xy(cx * scale, (cy - radius) * scale),
        Point::from_xy(cx * scale, (cy + radius) * scale),
        vec![
            GradientStop::new(0.0, to_skia_color(color.with_alpha(top_a * alpha))),
            GradientStop::new(1.0, to_skia_color(color.with_alpha(bot_a * alpha))),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    draw_top_highlight_rim(
        pixmap,
        (cx - radius) * scale,
        (cy - radius) * scale,
        (radius * 2.0) * scale,
        (radius * 2.0) * scale,
        radius * scale,
        alpha,
        scale,
    );
}

/// Exact zickrian/isle frosted pill button (`.isle-start-pill`, `.isle-button-round`, `.isle-pill-small`).
#[allow(clippy::too_many_arguments)]
fn draw_frosted_button(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    hovered: bool,
    theme: &ResolvedTheme,
    alpha: f32,
    scale: f32,
) {
    let r = h * 0.5;
    let bg = if hovered {
        theme.glass_button_hover
    } else {
        theme.glass_button
    };
    if let Some(p) = rounded_rect_path(x * scale, y * scale, w * scale, h * scale, r * scale) {
        fill_path(pixmap, &p, bg.with_alpha((bg.a as f32 / 255.0) * alpha));
    }
    if theme.translucent {
        draw_top_highlight_rim(
            pixmap,
            x * scale,
            y * scale,
            w * scale,
            h * scale,
            r * scale,
            alpha,
            scale,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_isle_level_bar(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    ratio: f32,
    fill_color: Rgba,
    alpha: f32,
    scale: f32,
) {
    let r = h * 0.5;
    if let Some(track) = rounded_rect_path(x * scale, y * scale, w * scale, h * scale, r * scale) {
        fill_path(
            pixmap,
            &track,
            Rgba::rgb(255, 255, 255).with_alpha(0.22 * alpha),
        );
    }
    let fw = (w * ratio.clamp(0.0, 1.0)).max(0.0);
    if fw >= 2.0
        && let Some(fill) =
            rounded_rect_path(x * scale, y * scale, fw * scale, h * scale, r * scale)
    {
        fill_path(pixmap, &fill, fill_color.with_alpha(0.96 * alpha));
    }
}

fn append_rounded_rect(pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let r = r.clamp(0.0, (w * 0.5).min(h * 0.5));
    let k = 0.552_284_8 * r;
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut pb = PathBuilder::new();
    append_rounded_rect(&mut pb, x, y, w, h, r);
    pb.finish()
}

fn wrap_lines(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let word_len = word.chars().count();
        let cur_len = current.chars().count();
        if cur_len > 0 && cur_len + 1 + word_len > max_chars {
            lines.push(std::mem::take(&mut current));
            if lines.len() >= max_lines {
                break;
            }
        }
        if !current.is_empty() {
            current.push(' ');
        }
        if current.chars().count() + word_len > max_chars {
            let take = max_chars.saturating_sub(current.chars().count());
            current.extend(word.chars().take(take));
            lines.push(std::mem::take(&mut current));
            if lines.len() >= max_lines {
                break;
            }
        } else {
            current.push_str(word);
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    if lines.len() == max_lines
        && text.chars().count() > max_chars * max_lines
        && let Some(last) = lines.last_mut()
    {
        let trimmed: String = last.chars().take(max_chars.saturating_sub(1)).collect();
        *last = format!("{trimmed}…");
    }
    lines
}

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Draws a silky sinusoidal breathing orb (outer soft halo + mid bloom + bright core).
/// Rests as a calm static dot when `amp` is 0 (settled orb or reduced motion).
#[allow(clippy::too_many_arguments)]
fn draw_breathing_dot(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    core_r: f32,
    color: Rgba,
    anim_time: f32,
    period_secs: f32,
    alpha: f32,
    scale: f32,
    amp: f32,
) {
    // `amp` blends between the calm static glow (0) and the full breath (1).
    let breath = if amp <= 0.0 || period_secs <= 0.0 {
        0.55
    } else {
        let wave = 0.5 - 0.5 * (anim_time * TAU / period_secs).cos();
        0.55 + (wave - 0.55) * amp.min(1.0)
    };

    // Soft expanding outer halo
    let outer_r = core_r * (1.55 + 0.95 * breath);
    let outer_a = (0.07 + 0.23 * breath) * alpha;
    draw_circle(
        pixmap,
        cx * scale,
        cy * scale,
        outer_r * scale,
        color.with_alpha(outer_a),
    );

    // Mid bloom ring
    let mid_r = core_r * (1.22 + 0.30 * breath);
    let mid_a = (0.18 + 0.24 * breath) * alpha;
    draw_circle(
        pixmap,
        cx * scale,
        cy * scale,
        mid_r * scale,
        color.with_alpha(mid_a),
    );

    // Crisp luminous core
    let inner_r = core_r * (0.90 + 0.14 * breath);
    let inner_a = (0.76 + 0.24 * breath) * alpha;
    draw_circle(
        pixmap,
        cx * scale,
        cy * scale,
        inner_r * scale,
        color.with_alpha(inner_a),
    );
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn spanish_weekday_short(wd: chrono::Weekday) -> &'static str {
    match wd {
        chrono::Weekday::Mon => "Lun",
        chrono::Weekday::Tue => "Mar",
        chrono::Weekday::Wed => "Mié",
        chrono::Weekday::Thu => "Jue",
        chrono::Weekday::Fri => "Vie",
        chrono::Weekday::Sat => "Sáb",
        chrono::Weekday::Sun => "Dom",
    }
}

fn spanish_month_short(m: u32) -> &'static str {
    match m {
        1 => "ene",
        2 => "feb",
        3 => "mar",
        4 => "abr",
        5 => "may",
        6 => "jun",
        7 => "jul",
        8 => "ago",
        9 => "sep",
        10 => "oct",
        11 => "nov",
        _ => "dic",
    }
}

fn spanish_month_full(m: u32) -> &'static str {
    match m {
        1 => "Enero",
        2 => "Febrero",
        3 => "Marzo",
        4 => "Abril",
        5 => "Mayo",
        6 => "Junio",
        7 => "Julio",
        8 => "Agosto",
        9 => "Septiembre",
        10 => "Octubre",
        11 => "Noviembre",
        _ => "Diciembre",
    }
}

fn format_reset_countdown(rfc3339: Option<&str>) -> String {
    let Some(raw) = rfc3339 else {
        return "disponible".to_string();
    };
    let Ok(target) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return String::new();
    };
    let secs = target.timestamp() - clock::now_utc().timestamp();
    if secs <= 60 {
        return "reinicia pronto".to_string();
    }
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("reinicia en {days}d {hours}h")
    } else if hours > 0 {
        format!("reinicia en {hours}h {mins}m")
    } else {
        format!("reinicia en {mins}m")
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let next = NaiveDate::from_ymd_opt(ny, nm, 1).unwrap();
    let curr = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    (next - curr).num_days() as u32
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
