//! Notifications tab (recent notification cards).

use super::*;

impl Renderer {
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
}
