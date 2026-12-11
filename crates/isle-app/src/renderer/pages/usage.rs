//! Usage tab (Claude, ChatGPT/Codex and Antigravity limits; scroll or the rail switches card).

use super::*;

impl Renderer {
    /// 1:1 replica of `usage.webp` (Antigravity quota pools, 5h + weekly bars, reset countdown & right rail).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_usage_page(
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
        let active_idx = state
            .usage_pool_index
            .min(usage.pools.len().saturating_sub(1));
        let active_pool = usage.pools.get(active_idx);
        // Antigravity keeps its mark; Claude and ChatGPT get a dot in their colour.
        match active_pool.map(|p| p.id.as_str()) {
            Some(id @ ("claude" | "codex")) => {
                let dot = if id == "claude" {
                    Rgba::rgb(217, 119, 87)
                } else {
                    theme.text_primary
                };
                if let Some(dp) = rounded_rect_path(
                    (x + 4.0) * scale,
                    (hdr_cy - 5.0) * scale,
                    10.0 * scale,
                    10.0 * scale,
                    5.0 * scale,
                ) {
                    fill_path(pixmap, &dp, dot.with_alpha(alpha));
                }
            }
            _ => self.draw_cached_icon(
                pixmap,
                CachedIconId::AgyMark,
                (x + 9.0) * scale,
                hdr_cy * scale,
                16.5 * scale,
                agy_blue.with_alpha(alpha),
            ),
        }

        let title_str = active_pool.map(|p| p.name.as_str()).unwrap_or("Uso de IA");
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
        let plan = active_pool.map_or("IA", |p| p.plan.as_str());
        let badge_w = plan.chars().count() as f32 * 6.6 + 17.0;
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
            plan,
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

        let header_note = active_pool
            .and(usage.note.as_ref())
            .filter(|_| !usage.loading);
        let status_lbl = if usage.loading {
            "Actualizando…".to_string()
        } else if let Some(note) = header_note {
            truncate(note, 40)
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
                if header_note.is_some() {
                    theme.reminders_orange.with_alpha(0.88 * alpha)
                } else {
                    theme.text_secondary.with_alpha(0.76 * alpha)
                },
                scale,
            );
        }

        // Body: either usage bars for the selected pool, or clean status/empty card
        let Some(pool) = active_pool else {
            let msg = if usage.loading {
                "Consultando límites de Claude, Codex y Antigravity…"
            } else if let Some(note) = &usage.note {
                note.as_str()
            } else {
                "Pulsa actualizar para leer tu uso de IA"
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

        // Up to three limits (Claude can add a week per model): tighter rows for three.
        let rows = pool.windows.len().min(3);
        let (mut row_y, row_step) = if rows > 2 {
            (y + 42.0, 35.0)
        } else {
            (y + 48.0, 50.0)
        };
        for window in pool.windows.iter().take(rows) {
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
}
