//! Shelf tab (clipboard history and files).

use super::*;

impl Renderer {
    /// 1:1 replica of `clipboard.webp`:
    /// Top bar: segmented `[ Clipboard | Files ]` + icon filter strip + circular Clear button on right.
    /// Below: horizontal row of up to 4 glass cards (`134 × 103 px`, `radius = 12px`, `8px` gap).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_shelf_page(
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
        let seg_w = 152.0;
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
            ("Recientes", 78.0, ClipboardFilter::All, !files_mode),
            ("Archivos", 66.0, ClipboardFilter::Files, files_mode),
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
}
