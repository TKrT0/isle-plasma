//! Shelf tab: clipboard history, pinned items, search and QR codes.

use super::*;
use isle_core::state::CLIP_CARDS;
use isle_core::{ClipOp, ClipboardEntry, FileCard, FileCardOp, Flavor, QrCode, wrap_words};

const BAR_H: f32 = 28.0;
const CARD_W: f32 = 134.0;
const CARD_H: f32 = 104.0;
const CARD_GAP: f32 = 8.0;

impl Renderer {
    /// Top bar: `[ Recientes | Fijados ]`, a kind filter, the search, reading the screen and
    /// the clear button. Below, a row of up to `CLIP_CARDS` cards.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_shelf_page(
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
        if let Some(qr) = &state.clip_qr {
            return self.draw_qr(pixmap, state, qr, hits, (x, y, w, h), alpha, scale);
        }
        if state.drop_hover {
            return self.draw_drop_zone(pixmap, state, (x, y, w, h), alpha, scale);
        }
        let shelf = state.clipboard_filter == ClipboardFilter::Shelf;
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let bar_h = BAR_H;

        // 1. Segmented pill
        let seg_w = 214.0;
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
        let pinned = state.clipboard_filter == ClipboardFilter::Pinned;
        let inner_h = bar_h - 6.0;
        let inner_y = y + 3.0;
        for (idx, (lbl, sw, target_filter, active)) in [
            ("Recientes", 78.0, ClipboardFilter::All, !pinned && !shelf),
            ("Fijados", 62.0, ClipboardFilter::Pinned, pinned),
            ("Archivos", 66.0, ClipboardFilter::Shelf, shelf),
        ]
        .into_iter()
        .enumerate()
        {
            let sx = x + [3.0, 82.0, 145.0][idx];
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

        // 2. Icon filter strip (All / Text / Image / Files), or the whole tray in the files view
        let filt_x = x + seg_w + 8.0;
        let filt_w = 112.0;
        let kept = state.files.iter().filter(|f| f.tray).count();
        if shelf {
            if kept > 1 {
                let hot = over(pointer, filt_x, y, filt_w, bar_h);
                draw_frosted_button(pixmap, filt_x, y, filt_w, bar_h, hot, theme, alpha, scale);
                let label = format!("Llevar los {kept}");
                let tw = self.text_width(&label, 11.2, true, scale);
                self.draw_text(
                    pixmap,
                    &label,
                    filt_x + (filt_w - tw) * 0.5,
                    y + 7.5,
                    11.2,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                hits.targets.push(HitTarget {
                    x: filt_x,
                    y,
                    width: filt_w,
                    height: bar_h,
                    action: HitAction::TrayAll,
                });
            }
        } else {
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
                (ClipboardFilter::All, CachedIconId::Clipboard),
                (ClipboardFilter::Text, CachedIconId::TextLines),
                (ClipboardFilter::Image, CachedIconId::Image),
                (ClipboardFilter::Files, CachedIconId::File),
            ];
            for (i, (flt, icon_id)) in filters.iter().enumerate() {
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
                let ic =
                    Rgba::rgb(255, 255, 255).with_alpha((if active { 1.0 } else { 0.65 }) * alpha);
                let fcx = fx + fw * 0.5;
                let fcy = inner_y + inner_h * 0.5;
                self.draw_cached_icon(pixmap, *icon_id, fcx * scale, fcy * scale, 12.0 * scale, ic);
                hits.targets.push(HitTarget {
                    x: fx,
                    y: inner_y,
                    width: fw,
                    height: inner_h,
                    action: HitAction::SetClipboardFilter(*flt),
                });
            }
        }

        // 3. Circular Trash/Clear button on right (2-click safety confirm!)
        let confirming = !shelf && state.clear_confirm_until.is_some();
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
            action: if shelf {
                HitAction::ClearTray
            } else {
                HitAction::ClearClipboard
            },
        });

        // 4. Reading text or a QR code off the screen
        let scan_x = trash_x - 6.0 - bar_h;
        let scan_hover = over(pointer, scan_x, y, bar_h, bar_h);
        draw_frosted_button(
            pixmap, scan_x, y, bar_h, bar_h, scan_hover, theme, alpha, scale,
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Scan,
            (scan_x + bar_h * 0.5) * scale,
            (y + bar_h * 0.5) * scale,
            14.0 * scale,
            theme.text_primary.with_alpha(0.90 * alpha),
        );
        hits.targets.push(HitTarget {
            x: scan_x,
            y,
            width: bar_h,
            height: bar_h,
            action: HitAction::ScanScreen,
        });

        // 5. Search: typing anywhere on the page writes here
        let find_x = filt_x + filt_w + 8.0;
        let find_w = scan_x - 8.0 - find_x;
        if let Some(p) = rounded_rect_path(
            find_x * scale,
            y * scale,
            find_w * scale,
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
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Search,
            (find_x + 15.0) * scale,
            (y + bar_h * 0.5) * scale,
            12.0 * scale,
            theme.text_secondary.with_alpha(0.85 * alpha),
        );
        let typed = !state.clip_query.is_empty();
        let shown = if typed {
            // The end of a long one is what is being written.
            let mut shown = state.clip_query.as_str();
            while self.text_width(shown, 11.5, false, scale) > find_w - 42.0 {
                let mut chars = shown.chars();
                chars.next();
                shown = chars.as_str();
            }
            format!("{shown}|")
        } else {
            "Buscar…".to_string()
        };
        self.draw_text(
            pixmap,
            &shown,
            find_x + 27.0,
            y + 7.0,
            11.5,
            false,
            if typed {
                theme.text_primary.with_alpha(alpha)
            } else {
                theme.text_secondary.with_alpha(0.70 * alpha)
            },
            scale,
        );

        // 6. Cards
        let cards_y = y + bar_h + 12.0;
        let clips = state.visible_clips();
        let files = if shelf {
            state.visible_files()
        } else {
            Vec::new()
        };
        let count = clips.len() + files.len();
        if count == 0 {
            let (title, hint) = if typed {
                ("Nada coincide", "Esc borra la búsqueda")
            } else if shelf {
                (
                    "Arrastra aquí archivos para llevarlos luego",
                    "También salen tus últimas descargas y capturas",
                )
            } else if pinned {
                (
                    "Nada fijado todavía",
                    "Lo que fijes se queda aquí aunque reinicies",
                )
            } else {
                (
                    "Sin elementos en el portapapeles",
                    "Copia texto, capturas o archivos y aparecerán aquí",
                )
            };
            self.draw_text(
                pixmap,
                title,
                x + 4.0,
                cards_y + 34.0,
                13.0,
                true,
                Rgba::rgb(255, 255, 255).with_alpha(0.75 * alpha),
                scale,
            );
            self.draw_text(
                pixmap,
                hint,
                x + 4.0,
                cards_y + 54.0,
                11.2,
                false,
                theme.text_secondary.with_alpha(0.76 * alpha),
                scale,
            );
            return;
        }
        let max_scroll = count.saturating_sub(CLIP_CARDS);
        let first = state.clip_scroll.min(max_scroll);
        for slot in 0..CLIP_CARDS.min(count) {
            let at = (x + (slot as f32) * (CARD_W + CARD_GAP), cards_y);
            let chosen = state.clip_cursor == Some(first + slot);
            if let Some((i, file)) = files.get(first + slot) {
                self.draw_file_card(pixmap, state, file, *i, chosen, hits, at, alpha, scale);
            } else if let Some(entry) = clips.get(first + slot) {
                self.draw_clip_card(pixmap, state, entry, chosen, hits, at, alpha, scale);
            }
        }
        if max_scroll > 0 {
            let track = CLIP_CARDS as f32 * (CARD_W + CARD_GAP) - CARD_GAP;
            let thumb = (track * CLIP_CARDS as f32 / count as f32).max(24.0);
            let at = (track - thumb) * first as f32 / max_scroll as f32;
            if let Some(p) = rounded_rect_path(
                (x + at) * scale,
                (cards_y + CARD_H + 5.0) * scale,
                thumb * scale,
                2.0 * scale,
                1.0 * scale,
            ) {
                fill_path(
                    pixmap,
                    &p,
                    Rgba::rgb(255, 255, 255).with_alpha(0.45 * alpha),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip_card(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        entry: &ClipboardEntry,
        chosen: bool,
        hits: &mut UiHits,
        (cx, cy): (f32, f32),
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        let hovered = over(pointer, cx, cy, CARD_W, CARD_H);
        draw_card(pixmap, theme, (cx, cy), hovered, chosen, alpha, scale);

        // Header: what it is, or the colour itself
        let (tag, color, icon) = match (entry.kind, entry.flavor) {
            (ClipboardKind::Image, _) => ("Imagen", theme.signal_green, CachedIconId::Image),
            (ClipboardKind::Files, _) => ("Archivo", theme.reminders_orange, CachedIconId::File),
            (_, Flavor::Link) => ("Enlace", theme.signal_blue, CachedIconId::Link),
            (_, Flavor::Color(color)) => ("Color", color, CachedIconId::Dropper),
            _ => ("Texto", theme.signal_blue, CachedIconId::TextLines),
        };
        let swatch = matches!(entry.flavor, Flavor::Color(_));
        let (bx, by) = (cx + 10.0, cy + 10.0);
        if let Some(p) = rounded_rect_path(
            bx * scale,
            by * scale,
            16.0 * scale,
            16.0 * scale,
            5.0 * scale,
        ) {
            let strength = if swatch { 1.0 } else { 0.28 };
            fill_path(pixmap, &p, color.with_alpha(strength * alpha));
        }
        if swatch {
            // So that black and white show on any background.
            draw_rounded_border(
                pixmap,
                bx * scale,
                by * scale,
                16.0 * scale,
                16.0 * scale,
                5.0 * scale,
                1.0 * scale,
                Rgba::rgb(255, 255, 255).with_alpha(0.35 * alpha),
            );
        } else {
            self.draw_cached_icon(
                pixmap,
                icon,
                (bx + 8.0) * scale,
                (by + 8.0) * scale,
                10.0 * scale,
                color.with_alpha(alpha),
            );
        }
        self.draw_text(
            pixmap,
            tag,
            bx + 22.0,
            by + 2.0,
            10.5,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );
        if entry.pinned && !hovered {
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Pinned,
                (cx + CARD_W - 17.0) * scale,
                (by + 8.0) * scale,
                11.0 * scale,
                theme.text_secondary.with_alpha(alpha),
            );
        }

        // The buttons take the last line while the pointer is here.
        let lines = if hovered { 2 } else { 3 };
        let text = match entry.flavor {
            Flavor::Link => entry.preview.split_once("://").map_or("", |(_, rest)| rest),
            _ => &entry.preview,
        };
        for (i, line) in wrap_words(text, 16, lines).iter().enumerate() {
            self.draw_text(
                pixmap,
                line,
                cx + 10.0,
                cy + 34.0 + (i as f32) * 16.5,
                11.5,
                i == 0 && entry.kind != ClipboardKind::Text,
                theme.text_primary.with_alpha(0.95 * alpha),
                scale,
            );
        }

        // Before the card: the first target under the pointer wins.
        if hovered {
            let pin = entry.full.then_some(ClipOp::Pin);
            let ops = pin
                .into_iter()
                .chain(entry.ops().iter().copied())
                .chain((entry.full && state.phone.is_some()).then_some(ClipOp::Phone))
                .chain([ClipOp::Delete]);
            let buttons = ops.map(|op| {
                let icon = match op {
                    ClipOp::Pin if entry.pinned => CachedIconId::Pinned,
                    ClipOp::Pin => CachedIconId::Pin,
                    ClipOp::Delete => CachedIconId::Trash,
                    ClipOp::Open if entry.kind == ClipboardKind::Files => CachedIconId::Folder,
                    ClipOp::Open => CachedIconId::OpenOut,
                    ClipOp::Qr => CachedIconId::Qr,
                    ClipOp::Scan => CachedIconId::TextAa,
                    ClipOp::Phone => CachedIconId::Phone,
                };
                (icon, HitAction::Clip(entry.index, op))
            });
            self.draw_card_buttons(pixmap, state, buttons, hits, (cx, cy), alpha, scale);
        }
        hits.targets.push(HitTarget {
            x: cx,
            y: cy,
            width: CARD_W,
            height: CARD_H,
            action: HitAction::SelectClipboardItem(entry.index),
        });
    }

    /// Round buttons along the bottom of a card.
    #[allow(clippy::too_many_arguments)]
    fn draw_card_buttons(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        buttons: impl Iterator<Item = (CachedIconId, HitAction)>,
        hits: &mut UiHits,
        (cx, cy): (f32, f32),
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let buttons: Vec<_> = buttons.collect();
        // Five only fit closer together.
        let (step, size) = if buttons.len() > 4 {
            (24.0, 22.0)
        } else {
            (27.0, 24.0)
        };
        for (i, (icon, action)) in buttons.into_iter().enumerate() {
            let (x, y) = (cx + 8.0 + i as f32 * step, cy + CARD_H - 31.0);
            let hot = over(state.pointer_pos, x, y, size, size);
            draw_frosted_button(pixmap, x, y, size, size, hot, theme, alpha, scale);
            self.draw_cached_icon(
                pixmap,
                icon,
                (x + size * 0.5) * scale,
                (y + size * 0.5) * scale,
                12.0 * scale,
                theme.text_primary.with_alpha(0.92 * alpha),
            );
            hits.targets.push(HitTarget {
                x,
                y,
                width: size,
                height: size,
                action,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_file_card(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        file: &FileCard,
        index: usize,
        chosen: bool,
        hits: &mut UiHits,
        (cx, cy): (f32, f32),
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let hovered = over(state.pointer_pos, cx, cy, CARD_W, CARD_H);
        draw_card(pixmap, theme, (cx, cy), hovered, chosen, alpha, scale);
        let (icon_x, icon_y) = (cx + 28.0, cy + 27.0);
        if !self.draw_icon_at(pixmap, &file.image, icon_x, icon_y, 38.0, alpha, scale) {
            self.draw_cached_icon(
                pixmap,
                CachedIconId::File,
                icon_x * scale,
                icon_y * scale,
                24.0 * scale,
                theme.text_secondary.with_alpha(alpha),
            );
        }
        let color = if file.tray {
            theme.reminders_orange
        } else {
            theme.text_secondary
        };
        for (i, line) in file.detail.split(" · ").enumerate() {
            self.draw_text(
                pixmap,
                line,
                cx + 54.0,
                cy + 12.0 + i as f32 * 14.5,
                10.5,
                false,
                color.with_alpha(0.90 * alpha),
                scale,
            );
        }
        let lines = if hovered { 1 } else { 3 };
        for (i, line) in wrap_words(&file.name, 16, lines).iter().enumerate() {
            self.draw_text(
                pixmap,
                line,
                cx + 10.0,
                cy + 53.0 + i as f32 * 15.0,
                11.2,
                false,
                theme.text_primary.with_alpha(0.95 * alpha),
                scale,
            );
        }
        if hovered {
            let keep = if file.tray {
                (CachedIconId::Close, FileCardOp::Release)
            } else {
                (CachedIconId::Tray, FileCardOp::Keep)
            };
            let buttons = [
                keep,
                (CachedIconId::Clipboard, FileCardOp::Copy),
                (CachedIconId::Folder, FileCardOp::Folder),
            ];
            let phone = state.phone.is_some();
            let buttons = buttons
                .into_iter()
                .chain(phone.then_some((CachedIconId::Phone, FileCardOp::Phone)))
                .map(|(icon, op)| (icon, HitAction::File(index, op)));
            self.draw_card_buttons(pixmap, state, buttons, hits, (cx, cy), alpha, scale);
        }
        hits.targets.push(HitTarget {
            x: cx,
            y: cy,
            width: CARD_W,
            height: CARD_H,
            action: HitAction::File(index, FileCardOp::Open),
        });
    }

    /// The whole page, while files are dragged over the island.
    fn draw_drop_zone(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        (x, y, w, h): (f32, f32, f32, f32),
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let white = Rgba::rgb(255, 255, 255);
        let (sx, sy, sw, sh, r) = (x * scale, y * scale, w * scale, h * scale, 14.0 * scale);
        if let Some(p) = rounded_rect_path(sx, sy, sw, sh, r) {
            fill_path(pixmap, &p, white.with_alpha(0.08 * alpha));
        }
        let edge = white.with_alpha(0.32 * alpha);
        draw_rounded_border(pixmap, sx, sy, sw, sh, r, 1.5 * scale, edge);
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Tray,
            (x + w * 0.5) * scale,
            (y + h * 0.5 - 16.0) * scale,
            30.0 * scale,
            white.with_alpha(0.92 * alpha),
        );
        let text = "Suelta para guardarlo en la bandeja";
        let tw = self.text_width(text, 13.0, true, scale);
        self.draw_text(
            pixmap,
            text,
            x + (w - tw) * 0.5,
            y + h * 0.5 + 10.0,
            13.0,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
    }

    /// The code as large as fits, black on white, next to what it says.
    #[allow(clippy::too_many_arguments)]
    fn draw_qr(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        qr: &QrCode,
        hits: &mut UiHits,
        (x, y, w, h): (f32, f32, f32, f32),
        alpha: f32,
        scale: f32,
    ) {
        // Whole pixels, with the light margin readers need.
        let cells = qr.size + 8;
        let cell = ((h * scale) as usize / cells).max(1) as f32;
        let side = cell * cells as f32;
        let (px, py) = ((x * scale).round(), (y * scale).round());
        if let Some(p) = rounded_rect_path(px, py, side, side, 8.0 * scale) {
            fill_path(pixmap, &p, Rgba::rgb(255, 255, 255).with_alpha(alpha));
        }
        let mut dark = tiny_skia::PathBuilder::new();
        for (i, _) in qr.dark.iter().enumerate().filter(|(_, dark)| **dark) {
            let (col, row) = ((i % qr.size + 4) as f32, (i / qr.size + 4) as f32);
            if let Some(r) =
                tiny_skia::Rect::from_xywh(px + col * cell, py + row * cell, cell, cell)
            {
                dark.push_rect(r);
            }
        }
        if let Some(path) = dark.finish() {
            fill_path(pixmap, &path, Rgba::rgb(0, 0, 0).with_alpha(alpha));
        }

        let tx = x + side / scale + 20.0;
        let chars = ((x + w - tx) / 7.0) as usize;
        self.draw_text(
            pixmap,
            "Escanéalo con el teléfono",
            tx,
            y + 8.0,
            13.5,
            true,
            state.theme.text_primary.with_alpha(alpha),
            scale,
        );
        for (i, line) in wrap_words(&qr.text, chars, 4).iter().enumerate() {
            self.draw_text(
                pixmap,
                line,
                tx,
                y + 34.0 + i as f32 * 17.0,
                11.8,
                false,
                state.theme.text_secondary.with_alpha(0.90 * alpha),
                scale,
            );
        }
        self.draw_text(
            pixmap,
            "Toca o pulsa Esc para volver",
            tx,
            y + h - 20.0,
            10.8,
            false,
            state.theme.text_secondary.with_alpha(0.65 * alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x,
            y,
            width: w,
            height: h,
            action: HitAction::CloseQr,
        });
    }
}

fn over(pointer: Option<(f32, f32)>, x: f32, y: f32, w: f32, h: f32) -> bool {
    pointer.is_some_and(|(px, py)| px >= x && px <= x + w && py >= y && py <= y + h)
}

fn draw_card(
    pixmap: &mut Pixmap,
    theme: &ResolvedTheme,
    (cx, cy): (f32, f32),
    hovered: bool,
    chosen: bool,
    alpha: f32,
    scale: f32,
) {
    let bg = if hovered || chosen {
        theme.glass_card_hover
    } else {
        theme.glass_card
    };
    if let Some(p) = rounded_rect_path(
        cx * scale,
        cy * scale,
        CARD_W * scale,
        CARD_H * scale,
        12.0 * scale,
    ) {
        fill_path(pixmap, &p, bg.with_alpha((bg.a as f32 / 255.0) * alpha));
    }
    if chosen {
        draw_rounded_border(
            pixmap,
            cx * scale,
            cy * scale,
            CARD_W * scale,
            CARD_H * scale,
            12.0 * scale,
            1.5 * scale,
            Rgba::rgb(255, 255, 255).with_alpha(0.60 * alpha),
        );
    }
}
