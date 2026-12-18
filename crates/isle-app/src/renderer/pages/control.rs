//! Control tab: four quick toggles on the left, volume/brightness sliders, battery and
//! power buttons on the right. Click a tile to toggle, right click to open its System Settings page.

use super::*;
use isle_core::{
    BLUETOOTH_ROWS, BluetoothDevice, BluetoothDeviceKind, BluetoothDeviceState, ControlTile,
    GadgetKind, NetworkKind, SessionOp, Slider, WifiNetwork, WifiSecurity, WifiState,
};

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
        let split_w = 34.0;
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
        let (icon_x, text_x) = (tx + 18.0, tx + 34.0);
        if split_open.is_some() && icon_hovered {
            draw_circle(
                pixmap,
                icon_x * scale,
                cy * scale,
                13.0 * scale,
                white.with_alpha(0.18 * a),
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
            &truncate(&view.subtitle, if split_open.is_some() { 12 } else { 15 }),
            text_x,
            cy + 1.0,
            10.2,
            false,
            white.with_alpha(if view.on { 0.82 } else { 0.6 } * a),
            scale,
        );
        if split_open.is_some() {
            self.draw_text(
                pixmap,
                "›",
                tx + tw - 14.0,
                cy - 9.0,
                14.5,
                true,
                white.with_alpha(if body_hovered { 0.95 } else { 0.55 } * a),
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
    fn draw_round_button(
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

    /// Networks subview inside Control: Wi-Fi toggle, scan, active connection, nearby Wi-Fi
    /// list with scroll, forget saved profile, and inline password prompt.
    #[allow(clippy::too_many_arguments)]
    fn draw_networks_view(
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
        let white = Rgba::rgb(255, 255, 255);
        let list = &state.network_list;
        let wifi_on = list.wifi_enabled;

        // ── Header row ────────────────────────────────────────────────────────
        let hdr_h = 24.0;
        let back_w = 72.0;
        let back_hover = pointer
            .is_some_and(|(px, py)| px >= x && px <= x + back_w && py >= y && py <= y + hdr_h);
        draw_frosted_button(pixmap, x, y, back_w, hdr_h, back_hover, theme, alpha, scale);
        self.draw_text(
            pixmap,
            "‹  Redes",
            x + 11.0,
            y + 5.0,
            11.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x,
            y,
            width: back_w,
            height: hdr_h,
            action: HitAction::CloseNetworks,
        });

        // Right-aligned controls: [Wi-Fi toggle] [Buscar] [Ajustes]
        let gear_cx = x + w - 12.0;
        let gear_cy = y + hdr_h * 0.5;
        self.draw_round_button(
            pixmap,
            state,
            hits,
            CachedIconId::Sliders,
            HitAction::OpenNetworkSettings,
            (gear_cx, gear_cy),
            false,
            alpha,
            scale,
        );

        let scan_label = if list.scanning {
            "Buscando…"
        } else {
            "Buscar"
        };
        let scan_w = if list.scanning { 86.0 } else { 68.0 };
        let scan_x = gear_cx - 13.0 - 6.0 - scan_w;
        let can_scan = wifi_on && !list.scanning;
        let scan_hover = can_scan
            && pointer.is_some_and(|(px, py)| {
                px >= scan_x && px <= scan_x + scan_w && py >= y && py <= y + hdr_h
            });
        let scan_alpha = if wifi_on { alpha } else { alpha * 0.45 };
        draw_frosted_button(
            pixmap, scan_x, y, scan_w, hdr_h, scan_hover, theme, scan_alpha, scale,
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Restart,
            (scan_x + 13.0) * scale,
            (y + hdr_h * 0.5) * scale,
            12.0 * scale,
            theme.text_primary.with_alpha(0.88 * scan_alpha),
        );
        self.draw_text(
            pixmap,
            scan_label,
            scan_x + 23.0,
            y + 5.5,
            10.8,
            false,
            theme.text_primary.with_alpha(0.92 * scan_alpha),
            scale,
        );
        if can_scan {
            hits.targets.push(HitTarget {
                x: scan_x,
                y,
                width: scan_w,
                height: hdr_h,
                action: HitAction::ScanNetworks,
            });
        }

        let toggle_w = 66.0;
        let toggle_x = scan_x - 6.0 - toggle_w;
        let toggle_hover = pointer.is_some_and(|(px, py)| {
            px >= toggle_x && px <= toggle_x + toggle_w && py >= y && py <= y + hdr_h
        });
        let toggle_bg = if wifi_on {
            theme
                .signal_blue
                .with_alpha(if toggle_hover { 0.95 } else { 0.82 } * alpha)
        } else {
            let bg = if toggle_hover {
                theme.glass_button_hover
            } else {
                theme.glass_button
            };
            bg.with_alpha((bg.a as f32 / 255.0) * alpha)
        };
        if let Some(p) = rounded_rect_path(
            toggle_x * scale,
            y * scale,
            toggle_w * scale,
            hdr_h * scale,
            (hdr_h * 0.5) * scale,
        ) {
            fill_path(pixmap, &p, toggle_bg);
        }
        if wifi_on {
            draw_top_highlight_rim(
                pixmap,
                toggle_x * scale,
                y * scale,
                toggle_w * scale,
                hdr_h * scale,
                (hdr_h * 0.5) * scale,
                alpha,
                scale,
            );
        }
        self.draw_wifi(
            pixmap,
            (toggle_x + 15.0) * scale,
            (y + hdr_h * 0.5) * scale,
            13.0 * scale,
            if wifi_on { 4 } else { 0 },
            !wifi_on,
            white.with_alpha(alpha),
        );
        self.draw_text(
            pixmap,
            "Wi-Fi",
            toggle_x + 26.0,
            y + 5.5,
            10.8,
            true,
            white.with_alpha(alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: toggle_x,
            y,
            width: toggle_w,
            height: hdr_h,
            action: HitAction::ControlTile(ControlTile::Wifi),
        });

        // Error feedback right next to the Back button.
        if let Some(err) = &state.network_error {
            let err_x = x + back_w + 10.0;
            let avail_w = (toggle_x - err_x - 8.0).max(0.0);
            if avail_w > 40.0 {
                let max_chars = (avail_w / 6.2) as usize;
                self.draw_text(
                    pixmap,
                    &truncate(err, max_chars.max(8)),
                    err_x,
                    y + 5.5,
                    10.8,
                    true,
                    theme.negative.with_alpha(alpha),
                    scale,
                );
            }
        }

        // ── Scrollable network rows ───────────────────────────────────────────
        enum NetRow<'a> {
            Wired(&'a str),
            Wifi(usize, &'a WifiNetwork),
        }
        let mut rows: Vec<NetRow<'_>> = Vec::new();
        if let Some((name, _)) = &list.wired {
            rows.push(NetRow::Wired(name));
        }
        for (i, net) in list.wifi.iter().enumerate() {
            rows.push(NetRow::Wifi(i, net));
        }

        let list_y = y + 31.0;
        let visible = state.network_visible_rows();
        let has_scroll = rows.len() > visible;
        let list_w = if has_scroll { w - 9.0 } else { w };

        if !wifi_on && rows.is_empty() {
            let msg = "Wi-Fi desactivado";
            let mw = self.text_width(msg, 12.2, true, scale);
            self.draw_text(
                pixmap,
                msg,
                x + (w - mw) * 0.5,
                list_y + 34.0,
                12.2,
                true,
                theme.text_primary.with_alpha(0.75 * alpha),
                scale,
            );
            let hint = "Pulsa Wi-Fi arriba para activarlo y buscar redes";
            let hw = self.text_width(hint, 10.4, false, scale);
            self.draw_text(
                pixmap,
                hint,
                x + (w - hw) * 0.5,
                list_y + 54.0,
                10.4,
                false,
                theme.text_secondary.with_alpha(0.65 * alpha),
                scale,
            );
        } else if rows.is_empty() {
            let msg = if list.scanning {
                "Buscando redes…"
            } else if !list.wifi_available {
                "No hay adaptador Wi-Fi"
            } else {
                "No se encontraron redes"
            };
            let mw = self.text_width(msg, 11.8, false, scale);
            self.draw_text(
                pixmap,
                msg,
                x + (w - mw) * 0.5,
                list_y + 42.0,
                11.8,
                false,
                theme.text_secondary.with_alpha(0.78 * alpha),
                scale,
            );
        } else {
            let row_h = 26.0;
            let row_gap = 3.0;
            for (slot, row) in rows
                .iter()
                .skip(state.network_scroll)
                .take(visible)
                .enumerate()
            {
                let ry = list_y + slot as f32 * (row_h + row_gap);
                let row_hover = pointer.is_some_and(|(px, py)| {
                    px >= x && px <= x + list_w && py >= ry && py <= ry + row_h
                });
                match *row {
                    NetRow::Wired(name) => {
                        self.draw_wired_row(
                            pixmap, state, hits, name, x, ry, list_w, row_h, row_hover, alpha,
                            scale,
                        );
                    }
                    NetRow::Wifi(idx, net) => {
                        self.draw_wifi_row(
                            pixmap, state, hits, idx, net, x, ry, list_w, row_h, row_hover, alpha,
                            scale,
                        );
                    }
                }
            }
            if has_scroll {
                let track_h = visible as f32 * (row_h + row_gap) - row_gap;
                let max_scroll = rows.len().saturating_sub(visible).max(1);
                let thumb_h = (track_h * (visible as f32 / rows.len() as f32)).max(16.0);
                let thumb_y = list_y
                    + (track_h - thumb_h)
                        * (state.network_scroll.min(max_scroll) as f32 / max_scroll as f32);
                if let Some(p) = rounded_rect_path(
                    (x + w - 4.0) * scale,
                    thumb_y * scale,
                    3.0 * scale,
                    thumb_h * scale,
                    1.5 * scale,
                ) {
                    fill_path(pixmap, &p, white.with_alpha(0.28 * alpha));
                }
            }
        }

        // ── Inline Wi-Fi password bar ─────────────────────────────────────────
        if let Some(prompt) = &state.network_password {
            self.draw_wifi_password_bar(
                pixmap,
                state,
                hits,
                prompt,
                x,
                y + h - 29.0,
                w,
                29.0,
                alpha,
                scale,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_wired_row(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        name: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        hovered: bool,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let cy = y + h * 0.5;
        if let Some(p) = rounded_rect_path(x * scale, y * scale, w * scale, h * scale, 9.0 * scale)
        {
            fill_path(
                pixmap,
                &p,
                theme
                    .signal_blue
                    .with_alpha(if hovered { 0.28 } else { 0.20 } * alpha),
            );
        }
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Ethernet,
            (x + 15.0) * scale,
            cy * scale,
            14.0 * scale,
            theme.text_primary.with_alpha(alpha),
        );
        self.draw_text(
            pixmap,
            &truncate(name, 26),
            x + 30.0,
            cy - 6.8,
            11.4,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        let btn_w = 78.0;
        let btn_h = 20.0;
        let btn_x = x + w - btn_w - 5.0;
        let btn_y = cy - btn_h * 0.5;
        let btn_hover = state.pointer_pos.is_some_and(|(px, py)| {
            px >= btn_x && px <= btn_x + btn_w && py >= btn_y && py <= btn_y + btn_h
        });
        draw_frosted_button(
            pixmap, btn_x, btn_y, btn_w, btn_h, btn_hover, theme, alpha, scale,
        );
        self.draw_text(
            pixmap,
            "Desconectar",
            btn_x + 8.0,
            btn_y + 4.0,
            10.2,
            false,
            theme.text_primary.with_alpha(0.92 * alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: btn_x,
            y: btn_y,
            width: btn_w,
            height: btn_h,
            action: HitAction::WiredDisconnect,
        });
        let status = "Cable · Conectado";
        let sw = self.text_width(status, 10.2, false, scale);
        self.draw_text(
            pixmap,
            status,
            btn_x - sw - 10.0,
            cy - 6.0,
            10.2,
            false,
            theme.signal_green.with_alpha(0.95 * alpha),
            scale,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_wifi_row(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        idx: usize,
        net: &WifiNetwork,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        hovered: bool,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let white = Rgba::rgb(255, 255, 255);
        let cy = y + h * 0.5;
        let connected = net.state == WifiState::Connected;
        let connecting = net.state == WifiState::Connecting;
        let prompting = state
            .network_password
            .as_ref()
            .is_some_and(|p| p.ssid == net.ssid);

        let bg = if connected || prompting {
            Some(
                theme
                    .signal_blue
                    .with_alpha(if hovered { 0.30 } else { 0.22 } * alpha),
            )
        } else if hovered {
            Some(white.with_alpha(0.09 * alpha))
        } else {
            None
        };
        if let Some(bg) = bg
            && let Some(p) =
                rounded_rect_path(x * scale, y * scale, w * scale, h * scale, 9.0 * scale)
        {
            fill_path(pixmap, &p, bg);
        }

        self.draw_wifi(
            pixmap,
            (x + 15.0) * scale,
            cy * scale,
            14.5 * scale,
            net.bars,
            false,
            theme
                .text_primary
                .with_alpha(if connected { 1.0 } else { 0.88 } * alpha),
        );

        let ssid = truncate(&net.ssid, 30);
        let ssid_w = self.text_width(&ssid, 11.4, connected, scale);
        self.draw_text(
            pixmap,
            &ssid,
            x + 30.0,
            cy - 6.8,
            11.4,
            connected,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        if net.security != WifiSecurity::Open {
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Lock,
                (x + 30.0 + ssid_w + 10.0) * scale,
                cy * scale,
                11.0 * scale,
                theme.text_secondary.with_alpha(0.65 * alpha),
            );
        }

        // Right-side action buttons pushed BEFORE the row target so they capture clicks first.
        if connected {
            let btn_w = 78.0;
            let btn_h = 20.0;
            let btn_x = x + w - btn_w - 5.0;
            let btn_y = cy - btn_h * 0.5;
            let btn_hover = state.pointer_pos.is_some_and(|(px, py)| {
                px >= btn_x && px <= btn_x + btn_w && py >= btn_y && py <= btn_y + btn_h
            });
            draw_frosted_button(
                pixmap, btn_x, btn_y, btn_w, btn_h, btn_hover, theme, alpha, scale,
            );
            self.draw_text(
                pixmap,
                "Desconectar",
                btn_x + 8.0,
                btn_y + 4.0,
                10.2,
                false,
                theme.text_primary.with_alpha(0.92 * alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x: btn_x,
                y: btn_y,
                width: btn_w,
                height: btn_h,
                action: HitAction::WifiDisconnect(idx),
            });
            let status = "Conectada";
            let sw = self.text_width(status, 10.2, false, scale);
            self.draw_text(
                pixmap,
                status,
                btn_x - sw - 10.0,
                cy - 6.0,
                10.2,
                false,
                theme.signal_green.with_alpha(0.95 * alpha),
                scale,
            );
        } else if connecting {
            let status = "Conectando…";
            let sw = self.text_width(status, 10.4, false, scale);
            self.draw_text(
                pixmap,
                status,
                x + w - sw - 10.0,
                cy - 6.0,
                10.4,
                false,
                theme.signal_blue.with_alpha(alpha),
                scale,
            );
        } else if net.connection_path.is_some() {
            let del_d = 20.0;
            let del_x = x + w - del_d - 5.0;
            let del_y = cy - del_d * 0.5;
            let del_hover = state.pointer_pos.is_some_and(|(px, py)| {
                px >= del_x && px <= del_x + del_d && py >= del_y && py <= del_y + del_d
            });
            if hovered || del_hover {
                if del_hover {
                    draw_circle(
                        pixmap,
                        (del_x + del_d * 0.5) * scale,
                        cy * scale,
                        10.0 * scale,
                        theme.negative.with_alpha(0.28 * alpha),
                    );
                }
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Trash,
                    (del_x + del_d * 0.5) * scale,
                    cy * scale,
                    11.5 * scale,
                    if del_hover {
                        theme.negative
                    } else {
                        theme.text_secondary
                    }
                    .with_alpha(if del_hover { 1.0 } else { 0.65 } * alpha),
                );
            }
            hits.targets.push(HitTarget {
                x: del_x,
                y: del_y,
                width: del_d,
                height: del_d,
                action: HitAction::WifiForget(idx),
            });
            let status = if del_hover { "Olvidar" } else { "Guardada" };
            let sw = self.text_width(status, 10.0, false, scale);
            self.draw_text(
                pixmap,
                status,
                del_x - sw - 8.0,
                cy - 5.8,
                10.0,
                false,
                if del_hover {
                    theme.negative.with_alpha(0.95 * alpha)
                } else {
                    theme.text_secondary.with_alpha(0.68 * alpha)
                },
                scale,
            );
        } else if net.security == WifiSecurity::Enterprise {
            let status = "Empresarial";
            let sw = self.text_width(status, 10.0, false, scale);
            self.draw_text(
                pixmap,
                status,
                x + w - sw - 10.0,
                cy - 5.8,
                10.0,
                false,
                theme.text_secondary.with_alpha(0.65 * alpha),
                scale,
            );
        }

        hits.targets.push(HitTarget {
            x,
            y,
            width: w,
            height: h,
            action: HitAction::WifiRow(idx),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_wifi_password_bar(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        prompt: &isle_core::WifiPasswordPrompt,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let white = Rgba::rgb(255, 255, 255);
        let cy = y + h * 0.5;
        let radius = 11.0;

        if let Some(p) =
            rounded_rect_path(x * scale, y * scale, w * scale, h * scale, radius * scale)
        {
            let bg = theme.glass_button;
            fill_path(pixmap, &p, bg.with_alpha((bg.a as f32 / 255.0) * alpha));
        }
        draw_rounded_border(
            pixmap,
            x * scale,
            y * scale,
            w * scale,
            h * scale,
            radius * scale,
            1.25 * scale,
            theme.signal_blue.with_alpha(0.85 * alpha),
        );

        self.draw_cached_icon(
            pixmap,
            CachedIconId::Lock,
            (x + 15.0) * scale,
            cy * scale,
            12.5 * scale,
            theme.signal_blue.with_alpha(alpha),
        );

        // Right-side controls: [Ver/Ocultar] [Conectar] [×]
        let btn_h = 21.0;
        let btn_y = cy - btn_h * 0.5;

        let cancel_d = 21.0;
        let cancel_x = x + w - cancel_d - 5.0;
        let cancel_hover = pointer.is_some_and(|(px, py)| {
            px >= cancel_x && px <= cancel_x + cancel_d && py >= btn_y && py <= btn_y + cancel_d
        });
        draw_frosted_button(
            pixmap,
            cancel_x,
            btn_y,
            cancel_d,
            cancel_d,
            cancel_hover,
            theme,
            alpha,
            scale,
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Close,
            (cancel_x + cancel_d * 0.5) * scale,
            cy * scale,
            10.5 * scale,
            theme.text_primary.with_alpha(0.9 * alpha),
        );
        hits.targets.push(HitTarget {
            x: cancel_x,
            y: btn_y,
            width: cancel_d,
            height: cancel_d,
            action: HitAction::WifiPasswordCancel,
        });

        let can_submit = !prompt.input.is_empty();
        let go_w = 66.0;
        let go_x = cancel_x - 5.0 - go_w;
        let go_hover = can_submit
            && pointer.is_some_and(|(px, py)| {
                px >= go_x && px <= go_x + go_w && py >= btn_y && py <= btn_y + btn_h
            });
        let go_bg = if can_submit {
            theme
                .signal_blue
                .with_alpha(if go_hover { 0.98 } else { 0.85 } * alpha)
        } else {
            let bg = theme.glass_button;
            bg.with_alpha((bg.a as f32 / 255.0) * 0.6 * alpha)
        };
        if let Some(p) = rounded_rect_path(
            go_x * scale,
            btn_y * scale,
            go_w * scale,
            btn_h * scale,
            (btn_h * 0.5) * scale,
        ) {
            fill_path(pixmap, &p, go_bg);
        }
        let go_tw = self.text_width("Conectar", 10.4, true, scale);
        self.draw_text(
            pixmap,
            "Conectar",
            go_x + (go_w - go_tw) * 0.5,
            btn_y + 4.3,
            10.4,
            true,
            white.with_alpha(if can_submit { 1.0 } else { 0.45 } * alpha),
            scale,
        );
        if can_submit {
            hits.targets.push(HitTarget {
                x: go_x,
                y: btn_y,
                width: go_w,
                height: btn_h,
                action: HitAction::WifiPasswordSubmit,
            });
        }

        let rev_label = if prompt.reveal { "Ocultar" } else { "Ver" };
        let rev_w = if prompt.reveal { 54.0 } else { 38.0 };
        let rev_x = go_x - 5.0 - rev_w;
        let rev_hover = pointer.is_some_and(|(px, py)| {
            px >= rev_x && px <= rev_x + rev_w && py >= btn_y && py <= btn_y + btn_h
        });
        draw_frosted_button(
            pixmap, rev_x, btn_y, rev_w, btn_h, rev_hover, theme, alpha, scale,
        );
        let rev_tw = self.text_width(rev_label, 10.2, false, scale);
        self.draw_text(
            pixmap,
            rev_label,
            rev_x + (rev_w - rev_tw) * 0.5,
            btn_y + 4.3,
            10.2,
            false,
            theme.text_primary.with_alpha(0.88 * alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: rev_x,
            y: btn_y,
            width: rev_w,
            height: btn_h,
            action: HitAction::WifiPasswordReveal,
        });

        // Password text or placeholder.
        let text_x = x + 28.0;
        let max_text_w = (rev_x - text_x - 8.0).max(40.0);
        let max_chars = (max_text_w / 6.8) as usize;
        if prompt.input.is_empty() {
            let ph = format!(
                "Clave de {}…",
                truncate(&prompt.ssid, max_chars.saturating_sub(10).max(8))
            );
            self.draw_text(
                pixmap,
                &ph,
                text_x,
                cy - 6.6,
                11.2,
                false,
                theme.text_secondary.with_alpha(0.7 * alpha),
                scale,
            );
        } else {
            let shown = if prompt.reveal {
                let chars: Vec<char> = prompt.input.chars().collect();
                let start = chars.len().saturating_sub(max_chars.max(8));
                chars[start..].iter().collect::<String>()
            } else {
                let n = prompt.input.chars().count().min(max_chars.max(8));
                "•".repeat(n)
            };
            let display = format!("{shown}|");
            self.draw_text(
                pixmap,
                &display,
                text_x,
                cy - 6.6,
                11.4,
                false,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
        }
    }

    /// Bluetooth subview inside Control: adapter toggle, on-demand discovery, connected /
    /// paired / nearby devices with scroll, disconnect and forget.
    #[allow(clippy::too_many_arguments)]
    fn draw_bluetooth_view(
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
        let white = Rgba::rgb(255, 255, 255);
        let list = &state.bluetooth_list;
        let powered = list.powered;

        // ── Header row ────────────────────────────────────────────────────────
        let hdr_h = 24.0;
        let back_w = 94.0;
        let back_hover = pointer
            .is_some_and(|(px, py)| px >= x && px <= x + back_w && py >= y && py <= y + hdr_h);
        draw_frosted_button(pixmap, x, y, back_w, hdr_h, back_hover, theme, alpha, scale);
        self.draw_text(
            pixmap,
            "‹  Bluetooth",
            x + 11.0,
            y + 5.0,
            11.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x,
            y,
            width: back_w,
            height: hdr_h,
            action: HitAction::CloseBluetooth,
        });

        // Right-aligned controls: [Power toggle] [Buscar] [Ajustes]
        let gear_cx = x + w - 12.0;
        let gear_cy = y + hdr_h * 0.5;
        self.draw_round_button(
            pixmap,
            state,
            hits,
            CachedIconId::Sliders,
            HitAction::OpenBluetoothSettings,
            (gear_cx, gear_cy),
            false,
            alpha,
            scale,
        );

        let scan_label = if list.scanning {
            "Buscando…"
        } else {
            "Buscar"
        };
        let scan_w = if list.scanning { 86.0 } else { 68.0 };
        let scan_x = gear_cx - 13.0 - 6.0 - scan_w;
        let can_scan = powered && !list.scanning;
        let scan_hover = can_scan
            && pointer.is_some_and(|(px, py)| {
                px >= scan_x && px <= scan_x + scan_w && py >= y && py <= y + hdr_h
            });
        let scan_alpha = if powered { alpha } else { alpha * 0.45 };
        draw_frosted_button(
            pixmap, scan_x, y, scan_w, hdr_h, scan_hover, theme, scan_alpha, scale,
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Restart,
            (scan_x + 13.0) * scale,
            (y + hdr_h * 0.5) * scale,
            12.0 * scale,
            theme.text_primary.with_alpha(0.88 * scan_alpha),
        );
        self.draw_text(
            pixmap,
            scan_label,
            scan_x + 23.0,
            y + 5.5,
            10.8,
            false,
            theme.text_primary.with_alpha(0.92 * scan_alpha),
            scale,
        );
        if can_scan {
            hits.targets.push(HitTarget {
                x: scan_x,
                y,
                width: scan_w,
                height: hdr_h,
                action: HitAction::ScanBluetooth,
            });
        }

        let toggle_label = if powered { "Activo" } else { "Apagado" };
        let toggle_w = if powered { 72.0 } else { 82.0 };
        let toggle_x = scan_x - 6.0 - toggle_w;
        let toggle_hover = pointer.is_some_and(|(px, py)| {
            px >= toggle_x && px <= toggle_x + toggle_w && py >= y && py <= y + hdr_h
        });
        let toggle_bg = if powered {
            theme
                .signal_blue
                .with_alpha(if toggle_hover { 0.95 } else { 0.82 } * alpha)
        } else {
            let bg = if toggle_hover {
                theme.glass_button_hover
            } else {
                theme.glass_button
            };
            bg.with_alpha((bg.a as f32 / 255.0) * alpha)
        };
        if let Some(p) = rounded_rect_path(
            toggle_x * scale,
            y * scale,
            toggle_w * scale,
            hdr_h * scale,
            (hdr_h * 0.5) * scale,
        ) {
            fill_path(pixmap, &p, toggle_bg);
        }
        if powered {
            draw_top_highlight_rim(
                pixmap,
                toggle_x * scale,
                y * scale,
                toggle_w * scale,
                hdr_h * scale,
                (hdr_h * 0.5) * scale,
                alpha,
                scale,
            );
        }
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Bluetooth,
            (toggle_x + 14.0) * scale,
            (y + hdr_h * 0.5) * scale,
            12.5 * scale,
            white.with_alpha(alpha),
        );
        self.draw_text(
            pixmap,
            toggle_label,
            toggle_x + 24.0,
            y + 5.5,
            10.8,
            true,
            white.with_alpha(alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: toggle_x,
            y,
            width: toggle_w,
            height: hdr_h,
            action: HitAction::ControlTile(ControlTile::Bluetooth),
        });

        // Error feedback right next to the Back button.
        if let Some(err) = &state.bluetooth_error {
            let err_x = x + back_w + 10.0;
            let avail_w = (toggle_x - err_x - 8.0).max(0.0);
            if avail_w > 40.0 {
                let max_chars = (avail_w / 6.2) as usize;
                self.draw_text(
                    pixmap,
                    &truncate(err, max_chars.max(8)),
                    err_x,
                    y + 5.5,
                    10.8,
                    true,
                    theme.negative.with_alpha(alpha),
                    scale,
                );
            }
        }

        // ── Scrollable device rows ────────────────────────────────────────────
        let list_y = y + 31.0;
        let visible = BLUETOOTH_ROWS;
        let has_scroll = list.devices.len() > visible;
        let list_w = if has_scroll { w - 9.0 } else { w };

        if !powered {
            let msg = "Bluetooth desactivado";
            let mw = self.text_width(msg, 12.2, true, scale);
            self.draw_text(
                pixmap,
                msg,
                x + (w - mw) * 0.5,
                list_y + 34.0,
                12.2,
                true,
                theme.text_primary.with_alpha(0.75 * alpha),
                scale,
            );
            let hint = "Actívalo arriba para buscar dispositivos";
            let hw = self.text_width(hint, 10.4, false, scale);
            self.draw_text(
                pixmap,
                hint,
                x + (w - hw) * 0.5,
                list_y + 54.0,
                10.4,
                false,
                theme.text_secondary.with_alpha(0.65 * alpha),
                scale,
            );
        } else if list.devices.is_empty() {
            let msg = if list.scanning {
                "Buscando dispositivos…"
            } else if !list.available {
                "No hay adaptador Bluetooth"
            } else {
                "No se encontraron dispositivos"
            };
            let mw = self.text_width(msg, 11.8, false, scale);
            self.draw_text(
                pixmap,
                msg,
                x + (w - mw) * 0.5,
                list_y + 42.0,
                11.8,
                false,
                theme.text_secondary.with_alpha(0.78 * alpha),
                scale,
            );
        } else {
            let row_h = 26.0;
            let row_gap = 3.0;
            for (slot, (idx, dev)) in list
                .devices
                .iter()
                .enumerate()
                .skip(state.bluetooth_scroll)
                .take(visible)
                .enumerate()
            {
                let ry = list_y + slot as f32 * (row_h + row_gap);
                let row_hover = pointer.is_some_and(|(px, py)| {
                    px >= x && px <= x + list_w && py >= ry && py <= ry + row_h
                });
                self.draw_bluetooth_row(
                    pixmap, state, hits, idx, dev, x, ry, list_w, row_h, row_hover, alpha, scale,
                );
            }
            if has_scroll {
                let track_h = visible as f32 * (row_h + row_gap) - row_gap;
                let max_scroll = list.devices.len().saturating_sub(visible).max(1);
                let thumb_h = (track_h * (visible as f32 / list.devices.len() as f32)).max(16.0);
                let thumb_y = list_y
                    + (track_h - thumb_h)
                        * (state.bluetooth_scroll.min(max_scroll) as f32 / max_scroll as f32);
                if let Some(p) = rounded_rect_path(
                    (x + w - 4.0) * scale,
                    thumb_y * scale,
                    3.0 * scale,
                    thumb_h * scale,
                    1.5 * scale,
                ) {
                    fill_path(pixmap, &p, white.with_alpha(0.28 * alpha));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_bluetooth_row(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        idx: usize,
        dev: &BluetoothDevice,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        hovered: bool,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let white = Rgba::rgb(255, 255, 255);
        let cy = y + h * 0.5;
        let connected = dev.state == BluetoothDeviceState::Connected;
        let connecting = dev.state == BluetoothDeviceState::Connecting;

        let bg = if connected {
            Some(
                theme
                    .signal_blue
                    .with_alpha(if hovered { 0.30 } else { 0.22 } * alpha),
            )
        } else if hovered {
            Some(white.with_alpha(0.09 * alpha))
        } else {
            None
        };
        if let Some(bg) = bg
            && let Some(p) =
                rounded_rect_path(x * scale, y * scale, w * scale, h * scale, 9.0 * scale)
        {
            fill_path(pixmap, &p, bg);
        }

        let icon = match dev.kind {
            BluetoothDeviceKind::Audio => CachedIconId::Headphones,
            BluetoothDeviceKind::Mouse => CachedIconId::Mouse,
            BluetoothDeviceKind::Keyboard => CachedIconId::Keyboard,
            BluetoothDeviceKind::Gamepad => CachedIconId::Gamepad,
            BluetoothDeviceKind::Phone => CachedIconId::Phone,
            BluetoothDeviceKind::Other => CachedIconId::Bluetooth,
        };
        self.draw_cached_icon(
            pixmap,
            icon,
            (x + 15.0) * scale,
            cy * scale,
            14.5 * scale,
            theme
                .text_primary
                .with_alpha(if connected { 1.0 } else { 0.88 } * alpha),
        );

        self.draw_text(
            pixmap,
            &truncate(&dev.name, 30),
            x + 30.0,
            cy - 6.8,
            11.4,
            connected,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        // Right-side action buttons pushed BEFORE the row target so they win clicks.
        if connected {
            let btn_w = 78.0;
            let btn_h = 20.0;
            let btn_x = x + w - btn_w - 5.0;
            let btn_y = cy - btn_h * 0.5;
            let btn_hover = state.pointer_pos.is_some_and(|(px, py)| {
                px >= btn_x && px <= btn_x + btn_w && py >= btn_y && py <= btn_y + btn_h
            });
            draw_frosted_button(
                pixmap, btn_x, btn_y, btn_w, btn_h, btn_hover, theme, alpha, scale,
            );
            self.draw_text(
                pixmap,
                "Desconectar",
                btn_x + 8.0,
                btn_y + 4.0,
                10.2,
                false,
                theme.text_primary.with_alpha(0.92 * alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x: btn_x,
                y: btn_y,
                width: btn_w,
                height: btn_h,
                action: HitAction::BluetoothDisconnect(idx),
            });
            let status = match dev.battery {
                Some(pct) => format!("Conectado · {pct}%"),
                None => "Conectado".into(),
            };
            let sw = self.text_width(&status, 10.2, false, scale);
            self.draw_text(
                pixmap,
                &status,
                btn_x - sw - 10.0,
                cy - 6.0,
                10.2,
                false,
                theme.signal_green.with_alpha(0.95 * alpha),
                scale,
            );
        } else if connecting {
            let status = if dev.paired {
                "Conectando…"
            } else {
                "Emparejando…"
            };
            let sw = self.text_width(status, 10.4, false, scale);
            self.draw_text(
                pixmap,
                status,
                x + w - sw - 10.0,
                cy - 6.0,
                10.4,
                false,
                theme.signal_blue.with_alpha(alpha),
                scale,
            );
        } else if dev.paired {
            let del_d = 20.0;
            let del_x = x + w - del_d - 5.0;
            let del_y = cy - del_d * 0.5;
            let del_hover = state.pointer_pos.is_some_and(|(px, py)| {
                px >= del_x && px <= del_x + del_d && py >= del_y && py <= del_y + del_d
            });
            if hovered || del_hover {
                if del_hover {
                    draw_circle(
                        pixmap,
                        (del_x + del_d * 0.5) * scale,
                        cy * scale,
                        10.0 * scale,
                        theme.negative.with_alpha(0.28 * alpha),
                    );
                }
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Trash,
                    (del_x + del_d * 0.5) * scale,
                    cy * scale,
                    11.5 * scale,
                    if del_hover {
                        theme.negative
                    } else {
                        theme.text_secondary
                    }
                    .with_alpha(if del_hover { 1.0 } else { 0.65 } * alpha),
                );
            }
            hits.targets.push(HitTarget {
                x: del_x,
                y: del_y,
                width: del_d,
                height: del_d,
                action: HitAction::BluetoothForget(idx),
            });
            let status = if del_hover { "Olvidar" } else { "Guardado" };
            let sw = self.text_width(status, 10.0, false, scale);
            self.draw_text(
                pixmap,
                status,
                del_x - sw - 8.0,
                cy - 5.8,
                10.0,
                false,
                if del_hover {
                    theme.negative.with_alpha(0.95 * alpha)
                } else {
                    theme.text_secondary.with_alpha(0.68 * alpha)
                },
                scale,
            );
        } else {
            let status = "Disponible";
            let sw = self.text_width(status, 10.0, false, scale);
            self.draw_text(
                pixmap,
                status,
                x + w - sw - 10.0,
                cy - 5.8,
                10.0,
                false,
                theme.text_secondary.with_alpha(0.65 * alpha),
                scale,
            );
        }

        hits.targets.push(HitTarget {
            x,
            y,
            width: w,
            height: h,
            action: HitAction::BluetoothRow(idx),
        });
    }
}
