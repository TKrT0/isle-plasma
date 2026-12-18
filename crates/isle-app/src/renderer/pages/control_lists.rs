//! Networks and Bluetooth subviews inside the Control tab.
//! Both share the same header (circular back button with vector chevron, clean title,
//! toggle switch, scan and settings icons) and grouped frosted list container.

use super::*;
use isle_core::{
    BLUETOOTH_ROWS, BluetoothDevice, BluetoothDeviceKind, BluetoothDeviceState, ControlTile,
    WifiNetwork, WifiPasswordPrompt, WifiSecurity, WifiState,
};

/// Draws a crisp vector chevron centred on (`cx`, `cy`), avoiding font baseline drift.
pub(super) fn draw_chevron(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    half_h: f32,
    right: bool,
    color: Rgba,
    scale: f32,
) {
    let dir = if right { 1.0 } else { -1.0 };
    let dx = half_h * 0.62 * dir;
    let mut pb = PathBuilder::new();
    pb.move_to((cx - dx * 0.5) * scale, (cy - half_h) * scale);
    pb.line_to((cx + dx * 0.5) * scale, cy * scale);
    pb.line_to((cx - dx * 0.5) * scale, (cy + half_h) * scale);
    if let Some(path) = pb.finish() {
        icons::stroke_safe(pixmap, &path, color, 1.65 * scale);
    }
}

struct HeaderSpec<'a> {
    title: &'a str,
    back: HitAction,
    toggle: HitAction,
    scan: HitAction,
    settings: HitAction,
    on: bool,
    scanning: bool,
    error: Option<&'a str>,
}

impl Renderer {
    /// Vertically centred text helper used across Control subviews.
    #[allow(clippy::too_many_arguments)]
    fn draw_label_cy(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        cy: f32,
        size: f32,
        bold: bool,
        color: Rgba,
        scale: f32,
    ) {
        self.draw_text(pixmap, text, x, cy - size * 0.6, size, bold, color, scale);
    }

    /// Unified subview header: `[‹] Title  status/error        [switch] [scan] [settings]`.
    #[allow(clippy::too_many_arguments)]
    fn draw_subview_header(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        spec: &HeaderSpec<'_>,
        x: f32,
        y: f32,
        w: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let white = Rgba::rgb(255, 255, 255);
        let hdr_h = 24.0;
        let cy = y + hdr_h * 0.5;

        // ── Left: circular Back button + clean title ──────────────────────────
        let back_d = 24.0;
        let back_hover = pointer
            .is_some_and(|(px, py)| px >= x && px <= x + back_d && py >= y && py <= y + back_d);
        draw_frosted_button(
            pixmap, x, y, back_d, back_d, back_hover, theme, alpha, scale,
        );
        draw_chevron(
            pixmap,
            x + back_d * 0.5 - 0.6,
            cy,
            3.8,
            false,
            theme
                .text_primary
                .with_alpha(if back_hover { 1.0 } else { 0.88 } * alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x,
            y,
            width: back_d,
            height: back_d,
            action: spec.back,
        });

        let title_x = x + back_d + 9.0;
        self.draw_label_cy(
            pixmap,
            spec.title,
            title_x,
            cy,
            13.2,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        let title_w = self.text_width(spec.title, 13.2, true, scale);

        // ── Right: [switch] [scan] [settings] ─────────────────────────────────
        let gear_cx = x + w - 12.0;
        self.draw_round_button(
            pixmap,
            state,
            hits,
            CachedIconId::Sliders,
            spec.settings,
            (gear_cx, cy),
            false,
            alpha,
            scale,
        );

        let scan_cx = gear_cx - 28.0;
        let can_scan = spec.on && !spec.scanning;
        let scan_target = HitTarget {
            x: scan_cx - 12.0,
            y: cy - 12.0,
            width: 24.0,
            height: 24.0,
            action: spec.scan,
        };
        let scan_hover = can_scan && pointer.is_some_and(|(px, py)| scan_target.contains(px, py));
        let scan_a = if spec.on { alpha } else { alpha * 0.35 };
        if scan_hover || spec.scanning {
            let bg = if spec.scanning {
                theme.signal_blue.with_alpha(0.28 * scan_a)
            } else {
                let bg = theme.glass_button_hover;
                bg.with_alpha((bg.a as f32 / 255.0) * scan_a)
            };
            draw_circle(pixmap, scan_cx * scale, cy * scale, 12.0 * scale, bg);
        }
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Restart,
            scan_cx * scale,
            cy * scale,
            13.5 * scale,
            if spec.scanning {
                theme.signal_blue.with_alpha(scan_a)
            } else {
                theme
                    .text_primary
                    .with_alpha(if scan_hover { 1.0 } else { 0.72 } * scan_a)
            },
        );
        if can_scan {
            hits.targets.push(scan_target);
        }

        // Toggle switch pill (36×20) with animated-style white knob.
        let sw_w = 36.0;
        let sw_h = 20.0;
        let sw_x = scan_cx - 12.0 - 10.0 - sw_w;
        let sw_y = cy - sw_h * 0.5;
        let sw_target = HitTarget {
            x: sw_x - 2.0,
            y,
            width: sw_w + 4.0,
            height: hdr_h,
            action: spec.toggle,
        };
        let sw_hover = pointer.is_some_and(|(px, py)| sw_target.contains(px, py));
        let track_bg = if spec.on {
            theme
                .signal_blue
                .with_alpha(if sw_hover { 0.98 } else { 0.86 } * alpha)
        } else {
            let bg = if sw_hover {
                theme.glass_button_hover
            } else {
                theme.glass_button
            };
            bg.with_alpha((bg.a as f32 / 255.0) * alpha)
        };
        if let Some(p) = rounded_rect_path(
            sw_x * scale,
            sw_y * scale,
            sw_w * scale,
            sw_h * scale,
            (sw_h * 0.5) * scale,
        ) {
            fill_path(pixmap, &p, track_bg);
        }
        if spec.on {
            draw_top_highlight_rim(
                pixmap,
                sw_x * scale,
                sw_y * scale,
                sw_w * scale,
                sw_h * scale,
                (sw_h * 0.5) * scale,
                alpha,
                scale,
            );
        } else {
            draw_rounded_border(
                pixmap,
                sw_x * scale,
                sw_y * scale,
                sw_w * scale,
                sw_h * scale,
                (sw_h * 0.5) * scale,
                1.0 * scale,
                white.with_alpha(0.16 * alpha),
            );
        }
        let knob_cx = if spec.on {
            sw_x + sw_w - 10.0
        } else {
            sw_x + 10.0
        };
        draw_circle(
            pixmap,
            knob_cx * scale,
            cy * scale,
            7.2 * scale,
            white.with_alpha(if spec.on { 1.0 } else { 0.85 } * alpha),
        );
        hits.targets.push(sw_target);

        // ── Status or error message beside title ──────────────────────────────
        let msg_x = title_x + title_w + 10.0;
        let avail_w = (sw_x - msg_x - 10.0).max(0.0);
        if avail_w > 40.0 {
            let max_chars = (avail_w / 6.2) as usize;
            if let Some(err) = spec.error {
                self.draw_label_cy(
                    pixmap,
                    &truncate(err, max_chars.max(8)),
                    msg_x,
                    cy,
                    10.6,
                    true,
                    theme.negative.with_alpha(alpha),
                    scale,
                );
            } else if spec.scanning {
                self.draw_label_cy(
                    pixmap,
                    "Buscando…",
                    msg_x,
                    cy,
                    10.6,
                    false,
                    theme.text_secondary.with_alpha(0.76 * alpha),
                    scale,
                );
            }
        }
    }

    /// Rounded translucent container wrapping the scrollable rows.
    #[allow(clippy::too_many_arguments)]
    fn draw_list_container(
        &self,
        pixmap: &mut Pixmap,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let white = Rgba::rgb(255, 255, 255);
        let radius = 13.0;
        if let Some(p) =
            rounded_rect_path(x * scale, y * scale, w * scale, h * scale, radius * scale)
        {
            fill_path(pixmap, &p, white.with_alpha(0.055 * alpha));
        }
        draw_rounded_border(
            pixmap,
            x * scale,
            y * scale,
            w * scale,
            h * scale,
            radius * scale,
            1.0 * scale,
            white.with_alpha(0.09 * alpha),
        );
    }

    /// Green status dot + bright readable text + frosted Disconnect pill.
    #[allow(clippy::too_many_arguments)]
    fn draw_connected_controls(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        status: &str,
        disconnect: HitAction,
        right_x: f32,
        cy: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let btn_w = 76.0;
        let btn_h = 20.0;
        let btn_x = right_x - btn_w;
        let btn_y = cy - btn_h * 0.5;
        let btn_hover = state.pointer_pos.is_some_and(|(px, py)| {
            px >= btn_x && px <= btn_x + btn_w && py >= btn_y && py <= btn_y + btn_h
        });
        draw_frosted_button(
            pixmap, btn_x, btn_y, btn_w, btn_h, btn_hover, theme, alpha, scale,
        );
        let lbl_w = self.text_width("Desconectar", 10.0, false, scale);
        self.draw_label_cy(
            pixmap,
            "Desconectar",
            btn_x + (btn_w - lbl_w) * 0.5,
            cy,
            10.0,
            false,
            theme.text_primary.with_alpha(0.92 * alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: btn_x,
            y: btn_y,
            width: btn_w,
            height: btn_h,
            action: disconnect,
        });

        let sw = self.text_width(status, 10.2, false, scale);
        let text_x = btn_x - sw - 10.0;
        draw_circle(
            pixmap,
            (text_x - 8.0) * scale,
            cy * scale,
            3.0 * scale,
            theme.signal_green.with_alpha(alpha),
        );
        self.draw_label_cy(
            pixmap,
            status,
            text_x,
            cy,
            10.2,
            false,
            theme.text_primary.with_alpha(0.86 * alpha),
            scale,
        );
    }

    /// Shows `saved_label` flush right at rest; on row hover swaps cleanly to an `Olvidar`
    /// pill with trash icon so rest labels stay aligned with non-saved rows.
    #[allow(clippy::too_many_arguments)]
    fn draw_saved_or_forget(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        saved_label: &str,
        forget: HitAction,
        right_x: f32,
        cy: f32,
        row_hovered: bool,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let btn_w = 64.0;
        let btn_h = 20.0;
        let btn_x = right_x - btn_w;
        let btn_y = cy - btn_h * 0.5;
        let btn_hover = state.pointer_pos.is_some_and(|(px, py)| {
            px >= btn_x && px <= btn_x + btn_w && py >= btn_y && py <= btn_y + btn_h
        });
        if row_hovered || btn_hover {
            if let Some(p) = rounded_rect_path(
                btn_x * scale,
                btn_y * scale,
                btn_w * scale,
                btn_h * scale,
                (btn_h * 0.5) * scale,
            ) {
                let bg = if btn_hover {
                    theme.negative.with_alpha(0.28 * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.10 * alpha)
                };
                fill_path(pixmap, &p, bg);
            }
            let fg = if btn_hover {
                theme.negative.with_alpha(alpha)
            } else {
                theme.text_primary.with_alpha(0.82 * alpha)
            };
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Trash,
                (btn_x + 12.0) * scale,
                cy * scale,
                11.0 * scale,
                fg,
            );
            self.draw_label_cy(pixmap, "Olvidar", btn_x + 21.0, cy, 10.0, false, fg, scale);
        } else {
            let sw = self.text_width(saved_label, 10.0, false, scale);
            self.draw_label_cy(
                pixmap,
                saved_label,
                right_x - sw - 4.0,
                cy,
                10.0,
                false,
                theme.text_secondary.with_alpha(0.70 * alpha),
                scale,
            );
        }
        hits.targets.push(HitTarget {
            x: btn_x,
            y: btn_y,
            width: btn_w,
            height: btn_h,
            action: forget,
        });
    }

    /// Networks subview inside Control.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_networks_view(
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

        self.draw_subview_header(
            pixmap,
            state,
            hits,
            &HeaderSpec {
                title: "Redes",
                back: HitAction::CloseNetworks,
                toggle: HitAction::ControlTile(ControlTile::Wifi),
                scan: HitAction::ScanNetworks,
                settings: HitAction::OpenNetworkSettings,
                on: list.wifi_enabled,
                scanning: list.scanning,
                error: state.network_error.as_deref(),
            },
            x,
            y,
            w,
            alpha,
            scale,
        );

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

        let card_y = y + 30.0;
        let pass_space = if state.network_password.is_some() {
            34.0
        } else {
            0.0
        };
        let card_h = (h - 30.0 - pass_space).max(52.0);
        self.draw_list_container(pixmap, x, card_y, w, card_h, alpha, scale);

        let visible = state.network_visible_rows();
        if !list.wifi_enabled && rows.is_empty() {
            let cy = card_y + card_h * 0.5;
            let msg = "Wi-Fi desactivado";
            let mw = self.text_width(msg, 12.0, true, scale);
            self.draw_label_cy(
                pixmap,
                msg,
                x + (w - mw) * 0.5,
                cy - 9.0,
                12.0,
                true,
                theme.text_primary.with_alpha(0.8 * alpha),
                scale,
            );
            let hint = "Activa el interruptor arriba para buscar redes";
            let hw = self.text_width(hint, 10.4, false, scale);
            self.draw_label_cy(
                pixmap,
                hint,
                x + (w - hw) * 0.5,
                cy + 9.0,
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
            let mw = self.text_width(msg, 11.6, false, scale);
            self.draw_label_cy(
                pixmap,
                msg,
                x + (w - mw) * 0.5,
                card_y + card_h * 0.5,
                11.6,
                false,
                theme.text_secondary.with_alpha(0.78 * alpha),
                scale,
            );
        } else {
            let pad = 4.0;
            let row_gap = 1.0;
            let has_scroll = rows.len() > visible;
            let rx = x + pad;
            let rw = w - pad * 2.0 - if has_scroll { 7.0 } else { 0.0 };
            let row_h = (card_h - pad * 2.0 - row_gap * (visible - 1) as f32) / visible as f32;

            let shown: Vec<_> = rows
                .iter()
                .skip(state.network_scroll)
                .take(visible)
                .collect();
            for (slot, row) in shown.iter().enumerate() {
                let ry = card_y + pad + slot as f32 * (row_h + row_gap);
                let row_hover = pointer.is_some_and(|(px, py)| {
                    px >= rx && px <= rx + rw && py >= ry && py <= ry + row_h
                });
                let is_highlighted = match row {
                    NetRow::Wired(_) => true,
                    NetRow::Wifi(_, net) => {
                        net.state == WifiState::Connected
                            || state
                                .network_password
                                .as_ref()
                                .is_some_and(|p| p.ssid == net.ssid)
                    }
                };
                if slot > 0 && !row_hover && !is_highlighted {
                    let prev_highlighted = match shown[slot - 1] {
                        NetRow::Wired(_) => true,
                        NetRow::Wifi(_, net) => {
                            net.state == WifiState::Connected
                                || state
                                    .network_password
                                    .as_ref()
                                    .is_some_and(|p| p.ssid == net.ssid)
                        }
                    };
                    if !prev_highlighted {
                        fill_rect(
                            pixmap,
                            (rx + 10.0) * scale,
                            (ry - row_gap * 0.5) * scale,
                            (rw - 20.0) * scale,
                            1.0_f32.max(scale.round()),
                            white.with_alpha(0.06 * alpha),
                        );
                    }
                }
                match row {
                    NetRow::Wired(name) => {
                        self.draw_wired_row(
                            pixmap, state, hits, name, rx, ry, rw, row_h, row_hover, alpha, scale,
                        );
                    }
                    NetRow::Wifi(idx, net) => {
                        self.draw_wifi_row(
                            pixmap, state, hits, *idx, net, rx, ry, rw, row_h, row_hover, alpha,
                            scale,
                        );
                    }
                }
            }
            if has_scroll {
                let track_y = card_y + pad + 2.0;
                let track_h = card_h - pad * 2.0 - 4.0;
                let max_scroll = rows.len().saturating_sub(visible).max(1);
                let thumb_h = (track_h * (visible as f32 / rows.len() as f32)).max(16.0);
                let thumb_y = track_y
                    + (track_h - thumb_h)
                        * (state.network_scroll.min(max_scroll) as f32 / max_scroll as f32);
                if let Some(p) = rounded_rect_path(
                    (x + w - 6.0) * scale,
                    thumb_y * scale,
                    2.8 * scale,
                    thumb_h * scale,
                    1.4 * scale,
                ) {
                    fill_path(pixmap, &p, white.with_alpha(0.28 * alpha));
                }
            }
        }

        if let Some(prompt) = &state.network_password {
            self.draw_wifi_password_bar(
                pixmap,
                state,
                hits,
                prompt,
                x,
                y + h - 28.0,
                w,
                28.0,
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
        let white = Rgba::rgb(255, 255, 255);
        let cy = y + h * 0.5;
        if let Some(p) = rounded_rect_path(x * scale, y * scale, w * scale, h * scale, 9.0 * scale)
        {
            fill_path(
                pixmap,
                &p,
                white.with_alpha(if hovered { 0.14 } else { 0.10 } * alpha),
            );
        }
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Ethernet,
            (x + 14.0) * scale,
            cy * scale,
            14.0 * scale,
            theme.text_primary.with_alpha(alpha),
        );
        self.draw_label_cy(
            pixmap,
            &truncate(name, 26),
            x + 28.0,
            cy,
            11.4,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        self.draw_connected_controls(
            pixmap,
            state,
            hits,
            "Cable",
            HitAction::WiredDisconnect,
            x + w - 4.0,
            cy,
            alpha,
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

        let bg = if prompting {
            Some(theme.signal_blue.with_alpha(0.24 * alpha))
        } else if connected {
            Some(white.with_alpha(if hovered { 0.14 } else { 0.10 } * alpha))
        } else if hovered {
            Some(white.with_alpha(0.08 * alpha))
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
            (x + 14.0) * scale,
            cy * scale,
            14.5 * scale,
            net.bars,
            false,
            theme
                .text_primary
                .with_alpha(if connected { 1.0 } else { 0.86 } * alpha),
        );

        let ssid = truncate(&net.ssid, 30);
        let ssid_w = self.text_width(&ssid, 11.4, connected, scale);
        self.draw_label_cy(
            pixmap,
            &ssid,
            x + 28.0,
            cy,
            11.4,
            connected,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        if net.security != WifiSecurity::Open {
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Lock,
                (x + 28.0 + ssid_w + 10.0) * scale,
                cy * scale,
                10.8 * scale,
                theme.text_secondary.with_alpha(0.62 * alpha),
            );
        }

        let right_x = x + w - 4.0;
        if connected {
            self.draw_connected_controls(
                pixmap,
                state,
                hits,
                "Conectada",
                HitAction::WifiDisconnect(idx),
                right_x,
                cy,
                alpha,
                scale,
            );
        } else if connecting {
            let status = "Conectando…";
            let sw = self.text_width(status, 10.2, false, scale);
            self.draw_label_cy(
                pixmap,
                status,
                right_x - sw - 4.0,
                cy,
                10.2,
                false,
                theme.signal_blue.with_alpha(alpha),
                scale,
            );
        } else if net.connection_path.is_some() {
            self.draw_saved_or_forget(
                pixmap,
                state,
                hits,
                "Guardada",
                HitAction::WifiForget(idx),
                right_x,
                cy,
                hovered,
                alpha,
                scale,
            );
        } else if net.security == WifiSecurity::Enterprise {
            let status = "Empresarial";
            let sw = self.text_width(status, 10.0, false, scale);
            self.draw_label_cy(
                pixmap,
                status,
                right_x - sw - 4.0,
                cy,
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

    /// Separated inline password input on the left, external action buttons on the right.
    #[allow(clippy::too_many_arguments)]
    fn draw_wifi_password_bar(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        prompt: &WifiPasswordPrompt,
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
        let radius = 10.0;
        let gap = 5.0;

        // ── External right-side buttons: [Ver/Ocultar] [Conectar] [×] ─────────
        let cancel_w = h;
        let cancel_x = x + w - cancel_w;
        let cancel_hover = pointer.is_some_and(|(px, py)| {
            px >= cancel_x && px <= cancel_x + cancel_w && py >= y && py <= y + h
        });
        draw_frosted_button(
            pixmap,
            cancel_x,
            y,
            cancel_w,
            h,
            cancel_hover,
            theme,
            alpha,
            scale,
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Close,
            (cancel_x + cancel_w * 0.5) * scale,
            cy * scale,
            11.0 * scale,
            theme.text_primary.with_alpha(0.9 * alpha),
        );
        hits.targets.push(HitTarget {
            x: cancel_x,
            y,
            width: cancel_w,
            height: h,
            action: HitAction::WifiPasswordCancel,
        });

        let can_submit = !prompt.input.is_empty();
        let go_w = 72.0;
        let go_x = cancel_x - gap - go_w;
        let go_hover = can_submit
            && pointer
                .is_some_and(|(px, py)| px >= go_x && px <= go_x + go_w && py >= y && py <= y + h);
        let go_bg = if can_submit {
            theme
                .signal_blue
                .with_alpha(if go_hover { 0.98 } else { 0.86 } * alpha)
        } else {
            let bg = theme.glass_button;
            bg.with_alpha((bg.a as f32 / 255.0) * 0.55 * alpha)
        };
        if let Some(p) = rounded_rect_path(
            go_x * scale,
            y * scale,
            go_w * scale,
            h * scale,
            radius * scale,
        ) {
            fill_path(pixmap, &p, go_bg);
        }
        if can_submit {
            draw_top_highlight_rim(
                pixmap,
                go_x * scale,
                y * scale,
                go_w * scale,
                h * scale,
                radius * scale,
                alpha,
                scale,
            );
        }
        let go_tw = self.text_width("Conectar", 10.6, true, scale);
        self.draw_label_cy(
            pixmap,
            "Conectar",
            go_x + (go_w - go_tw) * 0.5,
            cy,
            10.6,
            true,
            white.with_alpha(if can_submit { 1.0 } else { 0.45 } * alpha),
            scale,
        );
        if can_submit {
            hits.targets.push(HitTarget {
                x: go_x,
                y,
                width: go_w,
                height: h,
                action: HitAction::WifiPasswordSubmit,
            });
        }

        let rev_label = if prompt.reveal { "Ocultar" } else { "Ver" };
        let rev_w = if prompt.reveal { 56.0 } else { 40.0 };
        let rev_x = go_x - gap - rev_w;
        let rev_hover = pointer
            .is_some_and(|(px, py)| px >= rev_x && px <= rev_x + rev_w && py >= y && py <= y + h);
        draw_frosted_button(pixmap, rev_x, y, rev_w, h, rev_hover, theme, alpha, scale);
        let rev_tw = self.text_width(rev_label, 10.4, false, scale);
        self.draw_label_cy(
            pixmap,
            rev_label,
            rev_x + (rev_w - rev_tw) * 0.5,
            cy,
            10.4,
            false,
            theme.text_primary.with_alpha(0.9 * alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: rev_x,
            y,
            width: rev_w,
            height: h,
            action: HitAction::WifiPasswordReveal,
        });

        // ── Dedicated password input field on the left ────────────────────────
        let field_w = (rev_x - x - 6.0).max(80.0);
        if let Some(p) = rounded_rect_path(
            x * scale,
            y * scale,
            field_w * scale,
            h * scale,
            radius * scale,
        ) {
            fill_path(pixmap, &p, Rgba::rgb(0, 0, 0).with_alpha(0.24 * alpha));
        }
        draw_rounded_border(
            pixmap,
            x * scale,
            y * scale,
            field_w * scale,
            h * scale,
            radius * scale,
            1.35 * scale,
            theme.signal_blue.with_alpha(0.88 * alpha),
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Lock,
            (x + 14.0) * scale,
            cy * scale,
            12.0 * scale,
            theme.signal_blue.with_alpha(alpha),
        );

        let text_x = x + 27.0;
        let max_text_w = (field_w - 36.0).max(40.0);
        let max_chars = (max_text_w / 6.8) as usize;
        if prompt.input.is_empty() {
            let ph = format!(
                "Clave de {}…",
                truncate(&prompt.ssid, max_chars.saturating_sub(10).max(8))
            );
            self.draw_label_cy(
                pixmap,
                &ph,
                text_x,
                cy,
                11.0,
                false,
                theme.text_secondary.with_alpha(0.72 * alpha),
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
            self.draw_label_cy(
                pixmap,
                &display,
                text_x,
                cy,
                11.2,
                false,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
        }
    }

    /// Bluetooth subview inside Control.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_bluetooth_view(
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
        let list = &state.bluetooth_list;

        self.draw_subview_header(
            pixmap,
            state,
            hits,
            &HeaderSpec {
                title: "Bluetooth",
                back: HitAction::CloseBluetooth,
                toggle: HitAction::ControlTile(ControlTile::Bluetooth),
                scan: HitAction::ScanBluetooth,
                settings: HitAction::OpenBluetoothSettings,
                on: list.powered,
                scanning: list.scanning,
                error: state.bluetooth_error.as_deref(),
            },
            x,
            y,
            w,
            alpha,
            scale,
        );

        let card_y = y + 30.0;
        let card_h = (h - 30.0).max(52.0);
        self.draw_list_container(pixmap, x, card_y, w, card_h, alpha, scale);

        let visible = BLUETOOTH_ROWS;
        if !list.powered {
            let cy = card_y + card_h * 0.5;
            let msg = "Bluetooth desactivado";
            let mw = self.text_width(msg, 12.0, true, scale);
            self.draw_label_cy(
                pixmap,
                msg,
                x + (w - mw) * 0.5,
                cy - 9.0,
                12.0,
                true,
                theme.text_primary.with_alpha(0.8 * alpha),
                scale,
            );
            let hint = "Activa el interruptor arriba para buscar dispositivos";
            let hw = self.text_width(hint, 10.4, false, scale);
            self.draw_label_cy(
                pixmap,
                hint,
                x + (w - hw) * 0.5,
                cy + 9.0,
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
            let mw = self.text_width(msg, 11.6, false, scale);
            self.draw_label_cy(
                pixmap,
                msg,
                x + (w - mw) * 0.5,
                card_y + card_h * 0.5,
                11.6,
                false,
                theme.text_secondary.with_alpha(0.78 * alpha),
                scale,
            );
        } else {
            let pad = 4.0;
            let row_gap = 1.0;
            let has_scroll = list.devices.len() > visible;
            let rx = x + pad;
            let rw = w - pad * 2.0 - if has_scroll { 7.0 } else { 0.0 };
            let row_h = (card_h - pad * 2.0 - row_gap * (visible - 1) as f32) / visible as f32;

            let shown: Vec<_> = list
                .devices
                .iter()
                .enumerate()
                .skip(state.bluetooth_scroll)
                .take(visible)
                .collect();
            for (slot, &(idx, dev)) in shown.iter().enumerate() {
                let ry = card_y + pad + slot as f32 * (row_h + row_gap);
                let row_hover = pointer.is_some_and(|(px, py)| {
                    px >= rx && px <= rx + rw && py >= ry && py <= ry + row_h
                });
                let is_connected = dev.state == BluetoothDeviceState::Connected;
                if slot > 0
                    && !row_hover
                    && !is_connected
                    && shown[slot - 1].1.state != BluetoothDeviceState::Connected
                {
                    fill_rect(
                        pixmap,
                        (rx + 10.0) * scale,
                        (ry - row_gap * 0.5) * scale,
                        (rw - 20.0) * scale,
                        1.0_f32.max(scale.round()),
                        white.with_alpha(0.06 * alpha),
                    );
                }
                self.draw_bluetooth_row(
                    pixmap, state, hits, idx, dev, rx, ry, rw, row_h, row_hover, alpha, scale,
                );
            }
            if has_scroll {
                let track_y = card_y + pad + 2.0;
                let track_h = card_h - pad * 2.0 - 4.0;
                let max_scroll = list.devices.len().saturating_sub(visible).max(1);
                let thumb_h = (track_h * (visible as f32 / list.devices.len() as f32)).max(16.0);
                let thumb_y = track_y
                    + (track_h - thumb_h)
                        * (state.bluetooth_scroll.min(max_scroll) as f32 / max_scroll as f32);
                if let Some(p) = rounded_rect_path(
                    (x + w - 6.0) * scale,
                    thumb_y * scale,
                    2.8 * scale,
                    thumb_h * scale,
                    1.4 * scale,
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
            Some(white.with_alpha(if hovered { 0.14 } else { 0.10 } * alpha))
        } else if hovered {
            Some(white.with_alpha(0.08 * alpha))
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
            (x + 14.0) * scale,
            cy * scale,
            14.5 * scale,
            theme
                .text_primary
                .with_alpha(if connected { 1.0 } else { 0.86 } * alpha),
        );

        self.draw_label_cy(
            pixmap,
            &truncate(&dev.name, 30),
            x + 28.0,
            cy,
            11.4,
            connected,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        let right_x = x + w - 4.0;
        if connected {
            let status = match dev.battery {
                Some(pct) => format!("Conectado · {pct}%"),
                None => "Conectado".into(),
            };
            self.draw_connected_controls(
                pixmap,
                state,
                hits,
                &status,
                HitAction::BluetoothDisconnect(idx),
                right_x,
                cy,
                alpha,
                scale,
            );
        } else if connecting {
            let status = if dev.paired {
                "Conectando…"
            } else {
                "Emparejando…"
            };
            let sw = self.text_width(status, 10.2, false, scale);
            self.draw_label_cy(
                pixmap,
                status,
                right_x - sw - 4.0,
                cy,
                10.2,
                false,
                theme.signal_blue.with_alpha(alpha),
                scale,
            );
        } else if dev.paired {
            self.draw_saved_or_forget(
                pixmap,
                state,
                hits,
                "Guardado",
                HitAction::BluetoothForget(idx),
                right_x,
                cy,
                hovered,
                alpha,
                scale,
            );
        } else {
            let status = "Disponible";
            let sw = self.text_width(status, 10.0, false, scale);
            self.draw_label_cy(
                pixmap,
                status,
                right_x - sw - 4.0,
                cy,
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
