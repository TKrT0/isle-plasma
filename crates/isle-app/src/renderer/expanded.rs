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
        // Tab geometry mid-switch: the new tab widens to `[icon Label]` while the old one shrinks
        // back to an icon, and the highlight slides between them.
        let p = state.tab_progress();
        let full_w = |tab: ExpandedTab| 34.0 + (tab.label().chars().count() as f32) * 7.6 + 8.0;
        let tabs = state.tabs();
        let mut geo = vec![(0.0f32, 0.0f32, 0.0f32); tabs.len()];
        let mut tx = pill.x + pad_x;
        for (i, tab) in tabs.iter().copied().enumerate() {
            let open = if tab == state.active_tab {
                p
            } else if tab == state.prev_tab {
                1.0 - p
            } else {
                0.0
            };
            let tw = 32.0 + (full_w(tab) - 32.0) * open;
            geo[i] = (tx, tw, open);
            tx += tw + 3.0;
        }
        let idx = |tab: ExpandedTab| tabs.iter().position(|t| *t == tab).unwrap_or(0);
        let (ax, aw, _) = geo[idx(state.active_tab)];
        let (bx, bw, _) = geo[idx(state.prev_tab)];
        let (hx, hw) = (bx + (ax - bx) * p, bw + (aw - bw) * p);
        if let Some(hp) = rounded_rect_path(
            hx * scale,
            tab_y * scale,
            hw * scale,
            tab_h * scale,
            (tab_h * 0.5) * scale,
        ) {
            fill_path(
                pixmap,
                &hp,
                theme
                    .glass_tab_active
                    .with_alpha((theme.glass_tab_active.a as f32 / 255.0) * alpha),
            );
        }
        if theme.translucent {
            draw_top_highlight_rim(
                pixmap,
                hx * scale,
                tab_y * scale,
                hw * scale,
                tab_h * scale,
                (tab_h * 0.5) * scale,
                alpha,
                scale,
            );
        }

        for (i, tab) in tabs.iter().copied().enumerate() {
            let (tx, tw, open) = geo[i];
            let active = state.active_tab == tab;
            let short_lbl = tab.label();
            let hovered = pointer.is_some_and(|(px, py)| {
                px >= tx && px <= tx + tw && py >= tab_y && py <= tab_y + tab_h
            });

            if hovered
                && !active
                && let Some(hp) = rounded_rect_path(
                    tx * scale,
                    tab_y * scale,
                    tw * scale,
                    tab_h * scale,
                    (tab_h * 0.5) * scale,
                )
            {
                fill_path(
                    pixmap,
                    &hp,
                    Rgba::rgb(255, 255, 255).with_alpha(0.08 * alpha),
                );
            }

            let icon_alpha = if hovered {
                0.82_f32.max(0.56 + 0.44 * open)
            } else {
                0.56 + 0.44 * open
            };
            let icon_col = Rgba::rgb(255, 255, 255).with_alpha(icon_alpha * alpha);
            let icon_cx = tx + 16.0;
            let icon_cy = tab_y + tab_h * 0.5;

            match tab {
                ExpandedTab::Call => {
                    let icon = if state.visible_mic_active().is_some() {
                        CachedIconId::Mic
                    } else if state.camera_live() {
                        CachedIconId::Camera
                    } else {
                        CachedIconId::Screen
                    };
                    self.draw_cached_icon(
                        pixmap,
                        icon,
                        icon_cx * scale,
                        icon_cy * scale,
                        14.5 * scale,
                        icon_col,
                    );
                }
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
                        CachedIconId::Clipboard,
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

            let label_alpha = smoothstep((open - 0.7) / 0.3);
            if label_alpha > 0.0 {
                // Only once nearly open, so a half-open tab's label doesn't spill over its neighbour.
                self.draw_text(
                    pixmap,
                    short_lbl,
                    tx + 28.0,
                    tab_y + 5.5,
                    12.2,
                    true,
                    theme.text_primary.with_alpha(label_alpha * alpha),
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
        }

        // ── Right side of header: [record button] [clock chip: (pomodoro ring) date · time] ──
        let now = clock::now();
        let time_str = now.format("%H:%M").to_string();
        let date_str = format!(
            "{} {} {}",
            spanish_weekday_short(now.weekday()),
            now.day(),
            spanish_month_short(now.month())
        );
        let date_w = self.text_width(&date_str, 12.0, false, scale);
        let time_w = self.text_width(&time_str, 12.2, true, scale);
        let char_w = |text: &str, size: f32| text.chars().count() as f32 * size * 0.6;
        let row_cy = tab_y + tab_h * 0.5;
        let white = Rgba::rgb(255, 255, 255);

        // Record button size, full (with the elapsed time while recording) or minimal.
        let rec = state.recording_active.as_ref();
        let elapsed = rec.map(|r| format!("{:02}:{:02}", r.elapsed_secs / 60, r.elapsed_secs % 60));
        let rec_full_w = elapsed
            .as_ref()
            .map_or(tab_h, |e| 30.0 + char_w(e, 11.6) + 10.0);
        let rec_min_w = if elapsed.is_some() { 30.0 } else { tab_h };

        // Clock chip: a soft glass capsule, the pomodoro ring inside only while it runs.
        // When the tabs leave too little room (recording, long tab label), the date goes
        // first, then the elapsed time.
        let ring_w = if state.pomodoro.running { 18.0 } else { 0.0 };
        let tabs_end = geo.last().map_or(pill.x, |&(x, w, _)| x + w) + 8.0;
        let right = pill.x + pill.width - 16.0;
        let rec_gap = |w: f32| {
            if state.config.recorder.enabled {
                6.0 + w
            } else {
                0.0
            }
        };
        let chip_for =
            |date: bool| 12.0 + ring_w + if date { date_w + 14.0 } else { 0.0 } + time_w + 12.0;
        let (show_date, rec_w) = [(true, rec_full_w), (false, rec_full_w), (false, rec_min_w)]
            .into_iter()
            .find(|&(d, w)| right - chip_for(d) - rec_gap(w) >= tabs_end)
            .unwrap_or((false, rec_min_w));
        let show_elapsed = rec_w > rec_min_w;
        let chip_w = chip_for(show_date);
        let chip_x = right - chip_w;
        if let Some(chip) = rounded_rect_path(
            chip_x * scale,
            tab_y * scale,
            chip_w * scale,
            tab_h * scale,
            (tab_h * 0.5) * scale,
        ) {
            fill_path(pixmap, &chip, white.with_alpha(0.07 * alpha));
        }
        let mut cx = chip_x + 12.0;
        if state.pomodoro.running {
            icons::draw_progress_ring(
                pixmap,
                (cx + 6.0) * scale,
                row_cy * scale,
                6.0 * scale,
                1.8 * scale,
                state.pomodoro.progress(),
                white.with_alpha(0.22 * alpha),
                if state.pomodoro.is_break {
                    theme.signal_blue
                } else {
                    theme.signal_green
                }
                .with_alpha(alpha),
            );
            cx += ring_w;
        }
        if show_date {
            self.draw_text(
                pixmap,
                &date_str,
                cx,
                tab_y + 5.5,
                12.0,
                false,
                white.with_alpha(0.72 * alpha),
                scale,
            );
            cx += date_w + 7.0;
            draw_circle(
                pixmap,
                cx * scale,
                row_cy * scale,
                1.4 * scale,
                white.with_alpha(0.35 * alpha),
            );
            cx += 7.0;
        }
        self.draw_text(
            pixmap,
            &time_str,
            cx,
            tab_y + 5.5,
            12.2,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        // Record button: the classic ring-and-dot glyph; while recording it turns into a red
        // capsule with a stop square and the elapsed time.
        if state.config.recorder.enabled {
            let rec_x = chip_x - 6.0 - rec_w;
            let rec_hov = pointer.is_some_and(|(px, py)| {
                px >= rec_x && px <= rec_x + rec_w && py >= tab_y && py <= tab_y + tab_h
            });
            let red = theme.calendar_today_bg;
            let bg = if rec.is_some() {
                red.with_alpha(if rec_hov { 0.42 } else { 0.28 } * alpha)
            } else {
                white.with_alpha(if rec_hov { 0.14 } else { 0.07 } * alpha)
            };
            if let Some(bg_p) = rounded_rect_path(
                rec_x * scale,
                tab_y * scale,
                rec_w * scale,
                tab_h * scale,
                (tab_h * 0.5) * scale,
            ) {
                fill_path(pixmap, &bg_p, bg);
            }
            match &elapsed {
                Some(text) => {
                    let sq_cx = if show_elapsed {
                        rec_x + 15.0
                    } else {
                        rec_x + rec_w * 0.5
                    };
                    if let Some(sq) = rounded_rect_path(
                        (sq_cx - 4.0) * scale,
                        (row_cy - 4.0) * scale,
                        8.0 * scale,
                        8.0 * scale,
                        2.0 * scale,
                    ) {
                        fill_path(pixmap, &sq, white.with_alpha(0.96 * alpha));
                    }
                    if show_elapsed {
                        self.draw_text(
                            pixmap,
                            text,
                            rec_x + 27.0,
                            tab_y + 6.0,
                            11.6,
                            true,
                            white.with_alpha(0.95 * alpha),
                            scale,
                        );
                    }
                }
                None => {
                    let rcx = rec_x + rec_w * 0.5;
                    icons::draw_progress_ring(
                        pixmap,
                        rcx * scale,
                        row_cy * scale,
                        6.5 * scale,
                        1.4 * scale,
                        0.0,
                        white.with_alpha(if rec_hov { 0.85 } else { 0.55 } * alpha),
                        white.with_alpha(0.0),
                    );
                    draw_circle(
                        pixmap,
                        rcx * scale,
                        row_cy * scale,
                        3.6 * scale,
                        red.with_alpha(
                            if state.obs_connected || rec_hov {
                                1.0
                            } else {
                                0.85
                            } * alpha,
                        ),
                    );
                }
            }
            hits.targets.push(HitTarget {
                x: rec_x - 2.0,
                y: tab_y - 2.0,
                width: rec_w + 4.0,
                height: tab_h + 4.0,
                action: HitAction::RecordingToggle,
            });
        }

        // ── Page Area (y = pill.y + 46, height = 150, padding 20px sides & bottom) ──
        // The new page slides 10 px in from the side of the tab it came from, fading in.
        let dir = if idx(state.active_tab) >= idx(state.prev_tab) {
            1.0
        } else {
            -1.0
        };
        let page_x = pill.x + pad_x + (1.0 - p) * 10.0 * dir;
        let alpha = alpha * p;
        let page_y = pill.y + 46.0;
        let page_w = pill.width - pad_x * 2.0; // 560 px
        let page_h = pill.height - 46.0 - 20.0; // 150 px

        match state.active_tab {
            ExpandedTab::Call => {
                self.draw_call_page(
                    pixmap, state, hits, page_x, page_y, page_w, page_h, alpha, scale,
                );
            }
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

        // Where the arrow keys are.
        let focus = |(x, y)| hits.targets.iter().find(|t| t.contains(x, y));
        if let Some(t) = state.key_nav.and_then(focus) {
            let r = (t.height.min(t.width) * 0.5).min(12.0);
            if let Some(path) = rounded_rect_path(
                (t.x - 1.0) * scale,
                (t.y - 1.0) * scale,
                (t.width + 2.0) * scale,
                (t.height + 2.0) * scale,
                r * scale,
            ) {
                let white = Rgba::rgb(255, 255, 255);
                icons::stroke_safe(pixmap, &path, white.with_alpha(0.75 * alpha), 1.5 * scale);
            }
        }
    }
}
