//! Expanded island frame: header, tab bar and page dispatch.

use super::*;

impl Renderer {
    /// 1:1 replica of zickrian/isle Expanded Island (`600 × 216`, `radius = 32px`):
    /// - Top header bar (y+10..y+36): icon-only tabs where active tab expands into a frosted pill `[icon Label]`,
    ///   plus date + bold time on the right.
    /// - Page area (y+48..y+196, 20px left/right/bottom padding concentric with 32px outer radius).
    pub(in crate::renderer) fn draw_expanded(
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
                ExpandedTab::Control => "Control",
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
                ExpandedTab::Control => {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Sliders,
                        icon_cx * scale,
                        icon_cy * scale,
                        14.5 * scale,
                        icon_col,
                    );
                }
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
            ExpandedTab::Control => {
                self.draw_control_page(
                    pixmap, state, hits, page_x, page_y, page_w, page_h, alpha, scale,
                );
            }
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
}
