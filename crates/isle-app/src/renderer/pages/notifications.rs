//! Notifications tab (recent notification cards).

use super::*;
use isle_core::{NOTIFICATION_PAGE_ROWS, NotifButton, notification_buttons};

/// Horizontal padding inside a notification button and gap between buttons.
const NOTIF_BTN_PAD: f32 = 10.0;
const NOTIF_BTN_GAP: f32 = 8.0;
const NOTIF_BTN_FONT: f32 = 11.5;

impl Renderer {
    /// Widths of a row of notification buttons (label + padding each).
    pub(in crate::renderer) fn notif_button_widths(
        &mut self,
        buttons: &[NotifButton],
        scale: f32,
    ) -> Vec<f32> {
        buttons
            .iter()
            .map(|b| self.text_width(&b.label, NOTIF_BTN_FONT, true, scale) + 2.0 * NOTIF_BTN_PAD)
            .collect()
    }

    /// Total width of the row `notif_button_widths` measured.
    pub(in crate::renderer) fn notif_row_width(widths: &[f32]) -> f32 {
        widths.iter().sum::<f32>() + NOTIF_BTN_GAP * widths.len().saturating_sub(1) as f32
    }

    /// Frosted notification buttons from `x`, registered as hit targets.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_notif_buttons(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        buttons: &[NotifButton],
        widths: &[f32],
        mut x: f32,
        y: f32,
        h: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        for (button, &bw) in buttons.iter().zip(widths) {
            let hovered = state
                .pointer_pos
                .is_some_and(|(px, py)| px >= x && px <= x + bw && py >= y && py <= y + h);
            draw_frosted_button(pixmap, x, y, bw, h, hovered, theme, alpha, scale);
            self.draw_text(
                pixmap,
                &button.label,
                x + NOTIF_BTN_PAD,
                y + (h - NOTIF_BTN_FONT) * 0.5 - 1.5,
                NOTIF_BTN_FONT,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x,
                y,
                width: bw,
                height: h,
                action: button.action,
            });
            x += bw + NOTIF_BTN_GAP;
        }
    }

    /// 1:1 replica of `notifications.webp`:
    /// Header: "Notifications" + frosted "Clear" pill on right.
    /// Stacked glass notification cards (`radius = 12px`, `rgba(255,255,255,0.08)`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_notifications_page(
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
            "Notificaciones",
            x,
            y + 2.0,
            13.5,
            true,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );

        // Header actions, right to left: Clear (when there is something) and Do Not Disturb.
        let btn_h = 24.0;
        let mut right = x + w;
        if !state.recent_notifications.is_empty() {
            let clear_w = 64.0;
            let clear_x = right - clear_w;
            let clear_hover = pointer.is_some_and(|(px, py)| {
                px >= clear_x && px <= clear_x + clear_w && py >= y && py <= y + btn_h
            });
            draw_frosted_button(
                pixmap,
                clear_x,
                y,
                clear_w,
                btn_h,
                clear_hover,
                theme,
                alpha,
                scale,
            );
            self.draw_text(
                pixmap,
                "Borrar",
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
                height: btn_h,
                action: HitAction::ClearNotifications,
            });
            right = clear_x - 6.0;
        }

        let dnd_w = if state.dnd { 104.0 } else { 30.0 };
        let dnd_x = right - dnd_w;
        let dnd_hover = pointer.is_some_and(|(px, py)| {
            px >= dnd_x && px <= dnd_x + dnd_w && py >= y && py <= y + btn_h
        });
        if state.dnd {
            // Lit pill while Do Not Disturb is on, so its state reads at a glance.
            if let Some(pp) = rounded_rect_path(
                dnd_x * scale,
                y * scale,
                dnd_w * scale,
                btn_h * scale,
                12.0 * scale,
            ) {
                let a = if dnd_hover { 0.62 } else { 0.48 };
                fill_path(pixmap, &pp, theme.signal_blue.with_alpha(a * alpha));
            }
        } else {
            draw_frosted_button(
                pixmap, dnd_x, y, dnd_w, btn_h, dnd_hover, theme, alpha, scale,
            );
        }
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Moon,
            (dnd_x + 15.0) * scale,
            (y + btn_h * 0.5) * scale,
            12.5 * scale,
            Rgba::rgb(255, 255, 255).with_alpha(if state.dnd { alpha } else { 0.82 * alpha }),
        );
        if state.dnd {
            self.draw_text(
                pixmap,
                "No molestar",
                dnd_x + 27.0,
                y + 5.0,
                11.5,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
        }
        hits.targets.push(HitTarget {
            x: dnd_x,
            y,
            width: dnd_w,
            height: btn_h,
            action: HitAction::ToggleDnd,
        });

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
                if state.dnd {
                    "No molestar activo: se guardan aquí sin avisarte"
                } else {
                    "Modo Monitor activo: las alertas entrantes aparecerán aquí"
                },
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

        let total = state.recent_notifications.len();
        let first = state
            .notif_scroll
            .min(total.saturating_sub(NOTIFICATION_PAGE_ROWS));
        for (i, n) in state
            .recent_notifications
            .iter()
            .skip(first)
            .take(NOTIFICATION_PAGE_ROWS)
            .enumerate()
        {
            let cy = start_y + (i as f32) * (card_h + card_gap);
            hits.cards.push((x, cy, w, card_h));
            let hov = pointer
                .is_some_and(|(px, py)| px >= x && px <= x + w && py >= cy && py <= cy + card_h);
            // Hovered card: an × dismisses it (registered first so it wins over the card),
            // a click anywhere else on the card opens the app that sent it.
            let close_size = 22.0;
            let close_x = x + w - close_size - 8.0;
            let close_y = cy + 8.0;
            // Hovered card: its buttons replace the body line (registered before the card).
            let buttons = if hov {
                notification_buttons(n, |p| std::path::Path::new(p).exists())
            } else {
                Vec::new()
            };
            let row = (!buttons.is_empty()).then(|| self.notif_button_widths(&buttons, scale));
            if hov {
                hits.targets.push(HitTarget {
                    x: close_x,
                    y: close_y,
                    width: close_size,
                    height: close_size,
                    action: HitAction::DismissNotification(n.id),
                });
            }
            let mut button_hits = UiHits {
                targets: Vec::new(),
                cards: Vec::new(),
            };
            let card_target = hits.targets.len();
            hits.targets.push(HitTarget {
                x,
                y: cy,
                width: w,
                height: card_h,
                action: HitAction::FocusNotification(n.id),
            });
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
            if let Some(widths) = &row {
                self.draw_notif_buttons(
                    pixmap,
                    state,
                    &mut button_hits,
                    &buttons,
                    widths,
                    x + 42.0,
                    cy + 27.0,
                    20.0,
                    alpha,
                    scale,
                );
                // Buttons win over the card's own click.
                hits.targets
                    .splice(card_target..card_target, button_hits.targets.drain(..));
            } else if !n.body.is_empty() {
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
            if hov {
                let close_hover = pointer.is_some_and(|(px, py)| {
                    px >= close_x
                        && px <= close_x + close_size
                        && py >= close_y
                        && py <= close_y + close_size
                });
                if close_hover
                    && let Some(cp) = PathBuilder::from_circle(
                        (close_x + close_size * 0.5) * scale,
                        (close_y + close_size * 0.5) * scale,
                        close_size * 0.5 * scale,
                    )
                {
                    fill_path(
                        pixmap,
                        &cp,
                        Rgba::rgb(255, 255, 255).with_alpha(0.14 * alpha),
                    );
                }
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Close,
                    (close_x + close_size * 0.5) * scale,
                    (close_y + close_size * 0.5) * scale,
                    12.0 * scale,
                    theme.text_primary.with_alpha(0.86 * alpha),
                );
            } else {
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

        // Slim scroll indicator when the history is longer than the visible cards.
        if total > NOTIFICATION_PAGE_ROWS {
            let track_h = NOTIFICATION_PAGE_ROWS as f32 * card_h
                + (NOTIFICATION_PAGE_ROWS as f32 - 1.0) * card_gap;
            let track_x = x + w + 5.0;
            let thumb_h = (track_h * NOTIFICATION_PAGE_ROWS as f32 / total as f32).max(14.0);
            let travel = track_h - thumb_h;
            let max_first = (total - NOTIFICATION_PAGE_ROWS) as f32;
            let thumb_y = start_y + travel * (first as f32 / max_first);
            if let Some(tp) = rounded_rect_path(
                track_x * scale,
                start_y * scale,
                2.0 * scale,
                track_h * scale,
                1.0 * scale,
            ) {
                fill_path(
                    pixmap,
                    &tp,
                    Rgba::rgb(255, 255, 255).with_alpha(0.08 * alpha),
                );
            }
            if let Some(tp) = rounded_rect_path(
                track_x * scale,
                thumb_y * scale,
                2.0 * scale,
                thumb_h * scale,
                1.0 * scale,
            ) {
                fill_path(
                    pixmap,
                    &tp,
                    Rgba::rgb(255, 255, 255).with_alpha(0.42 * alpha),
                );
            }
        }
    }
}
