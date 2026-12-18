//! Control tab: four quick toggles on the left, volume/brightness sliders, battery and
//! power buttons on the right. Click a tile to toggle, right click to open its System Settings page.

use super::*;
use isle_core::{ControlTile, GadgetKind, NetworkKind, SessionOp, Slider};

/// Left column: four tiles.
const LEFT_W: f32 = 274.0;
const TILE_GAP: f32 = 7.0;

struct TileView {
    icon: CachedIconId,
    title: &'static str,
    subtitle: String,
    on: bool,
    available: bool,
}

fn tile_view(state: &IslandState, tile: ControlTile) -> TileView {
    let unavailable = |icon, title| TileView {
        icon,
        title,
        subtitle: "No disponible".into(),
        on: false,
        available: false,
    };
    match tile {
        ControlTile::Wifi => match &state.network {
            None => unavailable(CachedIconId::Usage, "Wi-Fi"),
            Some(net) => TileView {
                icon: CachedIconId::Usage,
                title: "Wi-Fi",
                subtitle: if !net.wifi_enabled {
                    "Desactivado".into()
                } else if net.kind == NetworkKind::Disconnected {
                    "Sin conexión".into()
                } else if net.name.is_empty() {
                    "Conectado".into()
                } else {
                    net.name.clone()
                },
                on: net.wifi_enabled,
                available: true,
            },
        },
        ControlTile::Bluetooth => match &state.bluetooth {
            None => unavailable(CachedIconId::Bluetooth, "Bluetooth"),
            Some(bt) => TileView {
                icon: CachedIconId::Bluetooth,
                title: "Bluetooth",
                subtitle: match (bt.powered, bt.connected.len()) {
                    (false, _) => "Desactivado".into(),
                    (true, 0) => "Activado".into(),
                    (true, 1) => bt.connected[0].clone(),
                    (true, n) => format!("{n} dispositivos"),
                },
                on: bt.powered,
                available: true,
            },
        },
        ControlTile::Dnd => TileView {
            icon: CachedIconId::Moon,
            title: "No molestar",
            subtitle: if state.dnd { "Activado" } else { "Desactivado" }.into(),
            on: state.dnd,
            available: true,
        },
        ControlTile::NightLight => match state.night_light {
            None => unavailable(CachedIconId::NightLight, "Luz nocturna"),
            Some(nl) => TileView {
                icon: CachedIconId::NightLight,
                title: "Luz nocturna",
                subtitle: if !nl.enabled {
                    "Configurar"
                } else if nl.inhibited {
                    "En pausa"
                } else if nl.running {
                    "Activa"
                } else {
                    "Programada"
                }
                .into(),
                on: nl.enabled && !nl.inhibited,
                available: true,
            },
        },
        ControlTile::Power => match &state.power_profile {
            None => unavailable(CachedIconId::Bolt, "Energía"),
            Some(p) => TileView {
                icon: CachedIconId::Bolt,
                title: "Energía",
                subtitle: p.active.label().into(),
                on: p.active != isle_core::PowerProfile::Balanced,
                available: true,
            },
        },
        ControlTile::KeepAwake => TileView {
            icon: CachedIconId::Cup,
            title: "No suspender",
            subtitle: if state.keep_awake {
                "Activado"
            } else {
                "Desactivado"
            }
            .into(),
            on: state.keep_awake,
            available: true,
        },
    }
}

fn power_off_label(state: &IslandState) -> String {
    let at = state.power_off_at.map(|at| at.format("%H:%M").to_string());
    format!("Se apaga {}", at.unwrap_or_default())
}

impl Renderer {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_control_page(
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
        if state.network_view {
            self.draw_networks_view(pixmap, state, hits, x, y, w, h, alpha, scale);
            return;
        }
        if state.bluetooth_view {
            self.draw_bluetooth_view(pixmap, state, hits, x, y, w, h, alpha, scale);
            return;
        }
        let pointer = state.pointer_pos;
        let tile = ((LEFT_W - TILE_GAP) * 0.5, (h - TILE_GAP) * 0.5);
        for (i, t) in ControlTile::GRID.into_iter().enumerate() {
            let tx = x + (i % 2) as f32 * (tile.0 + TILE_GAP);
            let ty = y + (i / 2) as f32 * (tile.1 + TILE_GAP);
            self.draw_tile(pixmap, state, hits, t, (tx, ty), tile, alpha, scale);
        }

        // ── Right column: sliders, battery, and other devices with the icons ──
        let rx = x + LEFT_W + 24.0;
        let rw = x + w - rx;
        let mut rows: Vec<f32> = Vec::new();
        let has_brightness = state.brightness_percent.is_some();
        let has_battery = state.battery.is_some() || state.power_off_at.is_some();
        let n = 2 + has_brightness as usize + has_battery as usize;
        let row_h = (h / n as f32).min(44.0);
        let top = y + (h - row_h * n as f32) * 0.5 + row_h * 0.5;
        for i in 0..n {
            rows.push(top + i as f32 * row_h);
        }
        let mut row = rows.into_iter();

        if let Some(cy) = row.next() {
            let percent = state.volume_percent.unwrap_or(0);
            let muted = state.volume_muted;
            let icon_hover = pointer
                .is_some_and(|(px, py)| (px - (rx + 9.0)).abs() <= 12.0 && (py - cy).abs() <= 12.0);
            self.draw_speaker(
                pixmap,
                (rx + 9.0) * scale,
                cy * scale,
                16.0 * scale,
                percent,
                muted,
                if muted {
                    theme.negative
                } else {
                    theme.text_primary
                }
                .with_alpha(if icon_hover { 1.0 } else { 0.9 } * alpha),
            );
            hits.targets.push(HitTarget {
                x: rx - 3.0,
                y: cy - 12.0,
                width: 24.0,
                height: 24.0,
                action: HitAction::ToggleMute,
            });
            self.draw_slider(
                pixmap,
                state,
                hits,
                Slider::Volume,
                rx,
                rw,
                cy,
                percent,
                muted,
                alpha,
                scale,
            );
            // Output switcher above the volume track when there is more than one device.
            if state.audio_outputs.len() > 1
                && let Some(current) = state
                    .audio_outputs
                    .iter()
                    .find(|o| o.name == state.audio_default)
            {
                let label = format!("{}  ›", truncate(&current.description, 22));
                let lx = rx + 28.0;
                let ly = cy - 21.0;
                let lw = label.chars().count() as f32 * 10.0 * 0.6;
                let hovered = pointer.is_some_and(|(px, py)| {
                    px >= lx && px <= lx + lw && py >= ly && py <= ly + 13.0
                });
                self.draw_text(
                    pixmap,
                    &label,
                    lx,
                    ly,
                    10.0,
                    false,
                    theme
                        .text_secondary
                        .with_alpha(if hovered { 1.0 } else { 0.75 } * alpha),
                    scale,
                );
                hits.targets.push(HitTarget {
                    x: lx,
                    y: ly - 1.0,
                    width: lw,
                    height: 14.0,
                    action: HitAction::NextAudioOutput,
                });
            }
        }
        if has_brightness && let Some(cy) = row.next() {
            let percent = state.brightness_percent.unwrap_or(0);
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Sun,
                (rx + 9.0) * scale,
                cy * scale,
                15.0 * scale,
                theme.text_primary.with_alpha(0.9 * alpha),
            );
            self.draw_slider(
                pixmap,
                state,
                hits,
                Slider::Brightness,
                rx,
                rw,
                cy,
                percent,
                false,
                alpha,
                scale,
            );
        }
        let battery_y = has_battery.then(|| row.next()).flatten();
        if let (None, Some(cy)) = (state.battery, battery_y) {
            self.draw_text(
                pixmap,
                &power_off_label(state),
                rx + 28.0,
                cy - 6.6,
                11.0,
                false,
                theme.text_secondary.with_alpha(0.85 * alpha),
                scale,
            );
        }
        if let (Some(battery), Some(cy)) = (state.battery, battery_y) {
            let charging = battery.state == BatteryChargeState::Charging;
            let low = battery.percent <= 20 && !charging;
            let color = if low {
                theme.negative
            } else {
                theme.text_primary
            };
            icons::draw_battery(
                pixmap,
                (rx + 9.0) * scale,
                cy * scale,
                18.0 * scale,
                battery.percent,
                charging,
                color.with_alpha(alpha),
            );
            let label = match (battery.state, state.battery_minutes) {
                _ if state.power_off_at.is_some() => power_off_label(state),
                (BatteryChargeState::Charging, Some(m)) => {
                    format!("Llena en {}", duration_label(m))
                }
                (BatteryChargeState::Discharging, Some(m)) => {
                    format!("Quedan {}", duration_label(m))
                }
                (BatteryChargeState::Charging, None) => "Cargando".into(),
                (BatteryChargeState::Full, _) if battery.percent < 95 => "Límite de carga".into(),
                (BatteryChargeState::Full, _) => "Carga completa".into(),
                (BatteryChargeState::Discharging, None) => "Con batería".into(),
                (BatteryChargeState::Unknown, _) => "Batería".into(),
            };
            self.draw_text(
                pixmap,
                &format!("{}%", battery.percent),
                rx + 28.0,
                cy - 7.4,
                12.4,
                true,
                color.with_alpha(alpha),
                scale,
            );
            self.draw_text(
                pixmap,
                &label,
                rx + 28.0 + 7.5 * format!("{}%", battery.percent).len() as f32 + 6.0,
                cy - 6.6,
                11.0,
                false,
                theme.text_secondary.with_alpha(0.85 * alpha),
                scale,
            );
        }
        if let Some(cy) = row.next() {
            if state.power_menu {
                self.draw_power_menu(pixmap, state, hits, rx, rw, cy, alpha, scale);
                return;
            }
            self.draw_gadgets(pixmap, state, hits, rx, rw - 94.0, cy, alpha, scale);
            let right = rx + rw - 14.0;
            self.draw_power_button(pixmap, state, hits, right, cy, alpha, scale);
            for (i, tile) in ControlTile::ICONS.into_iter().enumerate() {
                let at = (right - 30.0 * (2 - i) as f32, cy);
                let view = tile_view(state, tile);
                let action = HitAction::ControlTile(tile);
                let hovered = self.draw_round_button(
                    pixmap, state, hits, view.icon, action, at, view.on, alpha, scale,
                );
                if hovered {
                    self.draw_button_label(pixmap, state, view.title, at, rx, rw, alpha, scale);
                }
            }
        }
    }

    /// One toggle.
    #[allow(clippy::too_many_arguments)]
    fn draw_tile(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        tile: ControlTile,
        (tx, ty): (f32, f32),
        (tw, th): (f32, f32),
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let view = tile_view(state, tile);
        let split_open = view
            .available
            .then_some(match tile {
                ControlTile::Wifi => Some(HitAction::OpenNetworks),
                ControlTile::Bluetooth => Some(HitAction::OpenBluetooth),
                _ => None,
            })
            .flatten();
        let split_w = 38.0;
        let toggle_target = HitTarget {
            x: tx,
            y: ty,
            width: if split_open.is_some() { split_w } else { tw },
            height: th,
            action: HitAction::ControlTile(tile),
        };
        let open_target = split_open.map(|action| HitTarget {
            x: tx + split_w,
            y: ty,
            width: tw - split_w,
            height: th,
            action,
        });
        let icon_hovered = view.available
            && state
                .pointer_pos
                .is_some_and(|(px, py)| toggle_target.contains(px, py));
        let body_hovered = open_target
            .is_some_and(|t| state.pointer_pos.is_some_and(|(px, py)| t.contains(px, py)));
        let hovered = icon_hovered || body_hovered;
        let a = if view.available { alpha } else { alpha * 0.45 };
        let radius = 14.0;
        let bg = if view.on {
            theme
                .signal_blue
                .with_alpha(if hovered { 0.95 } else { 0.82 } * a)
        } else {
            let bg = if hovered {
                theme.glass_button_hover
            } else {
                theme.glass_button
            };
            bg.with_alpha((bg.a as f32 / 255.0) * a)
        };
        if let Some(p) = rounded_rect_path(
            tx * scale,
            ty * scale,
            tw * scale,
            th * scale,
            radius * scale,
        ) {
            fill_path(pixmap, &p, bg);
        }
        if view.on {
            draw_top_highlight_rim(
                pixmap,
                tx * scale,
                ty * scale,
                tw * scale,
                th * scale,
                radius * scale,
                a,
                scale,
            );
        }

        let white = Rgba::rgb(255, 255, 255);
        let cy = ty + th * 0.5;
        let (icon_x, text_x) = if split_open.is_some() {
            (tx + 20.0, tx + 40.0)
        } else {
            (tx + 18.0, tx + 34.0)
        };
        if split_open.is_some() {
            let badge_a = match (view.on, icon_hovered) {
                (true, true) => 0.28,
                (true, false) => 0.16,
                (false, true) => 0.18,
                (false, false) => 0.08,
            };
            draw_circle(
                pixmap,
                icon_x * scale,
                cy * scale,
                13.0 * scale,
                white.with_alpha(badge_a * a),
            );
        }
        if tile == ControlTile::Wifi {
            let (bars, off) = match &state.network {
                Some(n) if n.wifi_enabled && n.kind == NetworkKind::Wifi => (n.bars, false),
                Some(n) if n.wifi_enabled => (4, false),
                _ => (0, true),
            };
            self.draw_wifi(
                pixmap,
                icon_x * scale,
                cy * scale,
                16.0 * scale,
                bars,
                off,
                white.with_alpha(a),
            );
        } else {
            self.draw_cached_icon(
                pixmap,
                view.icon,
                icon_x * scale,
                cy * scale,
                16.0 * scale,
                white.with_alpha(a),
            );
        }
        self.draw_text(
            pixmap,
            view.title,
            text_x,
            cy - 15.0,
            11.2,
            true,
            white.with_alpha(a),
            scale,
        );
        self.draw_text(
            pixmap,
            &truncate(&view.subtitle, if split_open.is_some() { 11 } else { 15 }),
            text_x,
            cy + 1.0,
            10.2,
            false,
            white.with_alpha(if view.on { 0.82 } else { 0.6 } * a),
            scale,
        );
        if split_open.is_some() {
            super::control_lists::draw_chevron(
                pixmap,
                tx + tw - 12.0,
                cy,
                3.8,
                true,
                white.with_alpha(if body_hovered { 0.95 } else { 0.58 } * a),
                scale,
            );
        }
        if view.available {
            hits.targets.push(toggle_target);
            if let Some(open) = open_target {
                hits.targets.push(open);
            }
        }
    }

    /// Phone, headphones, mouse…: an icon and the charge left. One alone also says its name.
    /// Clicking the phone makes it ring.
    #[allow(clippy::too_many_arguments)]
    fn draw_gadgets(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        rx: f32,
        rw: f32,
        cy: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let phone = state.phone.iter().map(|p| {
            let icon = CachedIconId::Phone;
            (icon, p.name.as_str(), p.percent, p.charging)
        });
        let others = state.gadgets.iter().map(|g| {
            let icon = match g.kind {
                GadgetKind::Headphones => CachedIconId::Headphones,
                GadgetKind::Mouse => CachedIconId::Mouse,
                GadgetKind::Keyboard => CachedIconId::Keyboard,
                GadgetKind::Gamepad => CachedIconId::Gamepad,
                GadgetKind::Other => CachedIconId::Bluetooth,
            };
            (icon, g.name.as_str(), g.percent, false)
        });
        let all: Vec<_> = phone.chain(others).collect();
        for (i, &(icon, name, percent, charging)) in all.iter().take(3).enumerate() {
            let x = rx + i as f32 * rw / 3.0;
            let color = if percent <= 20 && !charging {
                theme.negative
            } else {
                theme.text_primary
            };
            if i == 0 && state.phone.is_some() {
                let action = HitAction::RingPhone;
                let at = (x + 9.0, cy);
                if self
                    .draw_round_button(pixmap, state, hits, icon, action, at, false, alpha, scale)
                {
                    self.draw_button_label(pixmap, state, "Hacer sonar", at, rx, rw, alpha, scale);
                }
            }
            self.draw_cached_icon(
                pixmap,
                icon,
                (x + 9.0) * scale,
                cy * scale,
                15.0 * scale,
                color.with_alpha(0.9 * alpha),
            );
            let pct = format!("{percent}%");
            let tx = x + if all.len() == 1 { 28.0 } else { 22.0 };
            self.draw_text(
                pixmap,
                &pct,
                tx,
                cy - 7.4,
                12.4,
                true,
                color.with_alpha(alpha),
                scale,
            );
            if all.len() == 1 {
                self.draw_text(
                    pixmap,
                    &truncate(name, 15),
                    tx + 7.5 * pct.len() as f32 + 6.0,
                    cy - 6.6,
                    11.0,
                    false,
                    theme.text_secondary.with_alpha(0.85 * alpha),
                    scale,
                );
            }
        }
    }

    /// The quiet icon in the corner.
    #[allow(clippy::too_many_arguments)]
    fn draw_power_button(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        cx: f32,
        cy: f32,
        alpha: f32,
        scale: f32,
    ) {
        self.draw_round_button(
            pixmap,
            state,
            hits,
            if state.power_menu {
                CachedIconId::Close
            } else {
                CachedIconId::PowerOff
            },
            HitAction::PowerMenu,
            (cx, cy),
            false,
            alpha,
            scale,
        );
    }

    /// Lock, suspend, restart and power off, in the place of the last row.
    #[allow(clippy::too_many_arguments)]
    fn draw_power_menu(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        rx: f32,
        rw: f32,
        cy: f32,
        alpha: f32,
        scale: f32,
    ) {
        let ops = [
            (SessionOp::Lock, CachedIconId::Lock, "Bloquear"),
            (SessionOp::Suspend, CachedIconId::Moon, "Suspender"),
            (
                SessionOp::Restart,
                CachedIconId::Restart,
                "Mantén: reiniciar",
            ),
            (
                SessionOp::PowerOff,
                CachedIconId::PowerOff,
                "Mantén: apagar",
            ),
        ];
        let last = rx + rw - 14.0;
        let first = rx + 12.0;
        let step = (last - first) / ops.len() as f32;
        self.draw_power_button(pixmap, state, hits, last, cy, alpha, scale);
        for (i, (op, icon, label)) in ops.into_iter().enumerate() {
            let cx = first + step * i as f32;
            let action = HitAction::Session(op);
            let hovered = self.draw_round_button(
                pixmap,
                state,
                hits,
                icon,
                action,
                (cx, cy),
                false,
                alpha,
                scale,
            );
            let held = state.power_hold_progress(op);
            if held > 0.0 {
                let white = Rgba::rgb(255, 255, 255);
                icons::draw_progress_ring(
                    pixmap,
                    cx * scale,
                    cy * scale,
                    13.0 * scale,
                    2.0 * scale,
                    held,
                    white.with_alpha(0.18 * alpha),
                    white.with_alpha(alpha),
                );
            }
            if hovered {
                self.draw_button_label(pixmap, state, label, (cx, cy), rx, rw, alpha, scale);
            }
        }
    }

    /// What a round button does, under it.
    #[allow(clippy::too_many_arguments)]
    fn draw_button_label(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        label: &str,
        (cx, cy): (f32, f32),
        rx: f32,
        rw: f32,
        alpha: f32,
        scale: f32,
    ) {
        let w = self.text_width(label, 9.6, false, scale);
        self.draw_text(
            pixmap,
            label,
            (cx - w * 0.5).clamp(rx, rx + rw - w),
            cy + 13.0,
            9.6,
            false,
            state.theme.text_secondary.with_alpha(0.9 * alpha),
            scale,
        );
    }

    /// Returns whether the pointer is on it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_round_button(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        icon: CachedIconId,
        action: HitAction,
        (cx, cy): (f32, f32),
        on: bool,
        alpha: f32,
        scale: f32,
    ) -> bool {
        let target = HitTarget {
            x: cx - 13.0,
            y: cy - 13.0,
            width: 26.0,
            height: 26.0,
            action,
        };
        let hovered = state
            .pointer_pos
            .is_some_and(|(px, py)| target.contains(px, py));
        if on || hovered {
            let bg = if on {
                state.theme.signal_blue.with_alpha(0.82 * alpha)
            } else {
                let bg = state.theme.glass_button_hover;
                bg.with_alpha((bg.a as f32 / 255.0) * alpha)
            };
            draw_circle(pixmap, cx * scale, cy * scale, 13.0 * scale, bg);
        }
        self.draw_cached_icon(
            pixmap,
            icon,
            cx * scale,
            cy * scale,
            14.0 * scale,
            state
                .theme
                .text_primary
                .with_alpha(if on || hovered { 1.0 } else { 0.6 } * alpha),
        );
        hits.targets.push(target);
        hovered
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slider(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        slider: Slider,
        rx: f32,
        rw: f32,
        cy: f32,
        percent: u8,
        dimmed: bool,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let track_x = rx + 28.0;
        let track_w = rw - 28.0 - 40.0;
        let ratio = percent as f32 / 100.0;
        let fill = if dimmed {
            Rgba::rgb(255, 255, 255).with_alpha(0.45)
        } else {
            Rgba::rgb(255, 255, 255)
        };
        draw_isle_level_bar(
            pixmap,
            track_x,
            cy - 3.0,
            track_w,
            6.0,
            ratio,
            fill,
            alpha,
            scale,
        );
        let knob_x = track_x + track_w * ratio;
        let hovered = state.pointer_pos.is_some_and(|(px, py)| {
            px >= track_x - 6.0 && px <= track_x + track_w + 6.0 && (py - cy).abs() <= 11.0
        });
        draw_circle(
            pixmap,
            knob_x * scale,
            cy * scale,
            if hovered { 7.5 } else { 6.5 } * scale,
            Rgba::rgb(255, 255, 255).with_alpha(alpha),
        );
        let text = format!("{percent}%");
        let text_w = text.chars().count() as f32 * 11.6 * 0.6;
        self.draw_text(
            pixmap,
            &text,
            rx + rw - text_w,
            cy - 7.0,
            11.6,
            true,
            theme.text_primary.with_alpha(0.9 * alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: track_x,
            y: cy - 11.0,
            width: track_w,
            height: 22.0,
            action: HitAction::Slider(slider),
        });
    }
}
