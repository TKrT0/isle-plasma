//! Control tab: nine quick actions on the left, volume/brightness sliders and battery on
//! the right. Click a tile to toggle, right click to open its System Settings page.

use super::*;
use isle_core::{ControlTile, NetworkKind, Slider};

const TILE_W: f32 = 108.0;
const TILE_H: f32 = 44.0;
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
        ControlTile::Mic => TileView {
            icon: if state.mic_muted {
                CachedIconId::MicMuted
            } else {
                CachedIconId::Mic
            },
            title: "Micrófono",
            subtitle: if state.mic_muted {
                "Silenciado"
            } else {
                "Activo"
            }
            .into(),
            on: !state.mic_muted,
            available: true,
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
        ControlTile::Screenshot => TileView {
            icon: CachedIconId::Image,
            title: "Captura",
            subtitle: "Elegir zona".into(),
            on: false,
            available: true,
        },
        ControlTile::ColorPicker => TileView {
            icon: CachedIconId::Dropper,
            title: "Color",
            subtitle: "Copiar HEX".into(),
            on: false,
            available: true,
        },
    }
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
        let pointer = state.pointer_pos;
        let grid_y = y + (h - (TILE_H * 3.0 + TILE_GAP * 2.0)) * 0.5;

        for (i, tile) in ControlTile::ALL.into_iter().enumerate() {
            let tx = x + (i % 3) as f32 * (TILE_W + TILE_GAP);
            let ty = grid_y + (i / 3) as f32 * (TILE_H + TILE_GAP);
            let view = tile_view(state, tile);
            let hovered = view.available
                && pointer.is_some_and(|(px, py)| {
                    px >= tx && px <= tx + TILE_W && py >= ty && py <= ty + TILE_H
                });
            let a = if view.available { alpha } else { alpha * 0.45 };

            if view.on {
                let bg = theme
                    .signal_blue
                    .with_alpha(if hovered { 0.95 } else { 0.82 } * a);
                if let Some(p) = rounded_rect_path(
                    tx * scale,
                    ty * scale,
                    TILE_W * scale,
                    TILE_H * scale,
                    13.0 * scale,
                ) {
                    fill_path(pixmap, &p, bg);
                }
                draw_top_highlight_rim(
                    pixmap,
                    tx * scale,
                    ty * scale,
                    TILE_W * scale,
                    TILE_H * scale,
                    13.0 * scale,
                    a,
                    scale,
                );
            } else {
                let r = 13.0;
                let bg = if hovered {
                    theme.glass_button_hover
                } else {
                    theme.glass_button
                };
                if let Some(p) = rounded_rect_path(
                    tx * scale,
                    ty * scale,
                    TILE_W * scale,
                    TILE_H * scale,
                    r * scale,
                ) {
                    fill_path(pixmap, &p, bg.with_alpha((bg.a as f32 / 255.0) * a));
                }
            }

            let fg = Rgba::rgb(255, 255, 255);
            if tile == ControlTile::Wifi {
                let (bars, off) = match &state.network {
                    Some(n) if n.wifi_enabled && n.kind == NetworkKind::Wifi => (n.bars, false),
                    Some(n) if n.wifi_enabled => (4, false),
                    _ => (0, true),
                };
                icons::draw_wifi(
                    pixmap,
                    (tx + 16.0) * scale,
                    (ty + TILE_H * 0.5) * scale,
                    14.0 * scale,
                    bars,
                    off,
                    fg.with_alpha(a),
                );
            } else {
                self.draw_cached_icon(
                    pixmap,
                    view.icon,
                    (tx + 16.0) * scale,
                    (ty + TILE_H * 0.5) * scale,
                    14.0 * scale,
                    fg.with_alpha(a),
                );
            }
            self.draw_text(
                pixmap,
                view.title,
                tx + 29.0,
                ty + 7.5,
                10.1,
                true,
                fg.with_alpha(a),
                scale,
            );
            self.draw_text(
                pixmap,
                &truncate(&view.subtitle, 13),
                tx + 29.0,
                ty + 22.5,
                9.8,
                false,
                fg.with_alpha(if view.on { 0.82 } else { 0.6 } * a),
                scale,
            );
            if view.available {
                hits.targets.push(HitTarget {
                    x: tx,
                    y: ty,
                    width: TILE_W,
                    height: TILE_H,
                    action: HitAction::ControlTile(tile),
                });
            }
        }

        // ── Right column: sliders + battery ──
        let rx = x + 3.0 * TILE_W + 2.0 * TILE_GAP + 22.0;
        let rw = x + w - rx;
        let mut rows: Vec<f32> = Vec::new();
        let has_brightness = state.brightness_percent.is_some();
        let has_battery = state.battery.is_some();
        let n = 1 + has_brightness as usize + has_battery as usize + state.phone.is_some() as usize;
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
            icons::draw_speaker(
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
        if let Some(battery) = state.battery
            && let Some(cy) = row.next()
        {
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
                (BatteryChargeState::Charging, Some(m)) => {
                    format!("Llena en {}", duration_label(m))
                }
                (BatteryChargeState::Discharging, Some(m)) => {
                    format!("Quedan {}", duration_label(m))
                }
                (BatteryChargeState::Charging, None) => "Cargando".into(),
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
        if let Some(phone) = &state.phone
            && let Some(cy) = row.next()
        {
            let low = phone.percent <= 20 && !phone.charging;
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
                phone.percent,
                phone.charging,
                color.with_alpha(alpha),
            );
            let pct = format!("{}%", phone.percent);
            self.draw_text(
                pixmap,
                &pct,
                rx + 28.0,
                cy - 7.4,
                12.4,
                true,
                color.with_alpha(alpha),
                scale,
            );
            self.draw_text(
                pixmap,
                &truncate(&phone.name, 18),
                rx + 28.0 + 7.5 * pct.len() as f32 + 6.0,
                cy - 6.6,
                11.0,
                false,
                theme.text_secondary.with_alpha(0.85 * alpha),
                scale,
            );
        }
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

/// "45 min", "2 h", "2 h 15 min".
fn duration_label(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}
