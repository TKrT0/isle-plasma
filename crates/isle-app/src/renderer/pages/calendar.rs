//! Calendar tab (month grid and day events).

use super::*;

impl Renderer {
    /// 1:1 replica of `calendar.webp`:
    /// Left (196px): RED UPPERCASE month + grey year + `<` `>` + 7-col grid with solid red `#ff453a` today circle.
    /// Right (344px): "Hoy, 10 Diciembre" + event rows (`rgba(255,255,255,0.08)`, `7px` radius) + quiet bottom strip.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_calendar_page(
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
        let today = clock::now().date_naive();
        let view_year = state.calendar_year;
        let view_month = state.calendar_month;
        let viewing_current = view_year == today.year() && view_month == today.month();
        let selected_day =
            state
                .calendar_selected_day
                .unwrap_or(if viewing_current { today.day() } else { 1 });

        // ── Left Month Column (196px wide, exact .isle-cal-month) ──
        let month_w = 196.0;
        let month_name = spanish_month_full(view_month).to_uppercase();
        self.draw_text(
            pixmap,
            &month_name,
            x,
            y + 2.0,
            11.5,
            true,
            theme.calendar_red.with_alpha(alpha),
            scale,
        );
        let year_x = x + (month_name.chars().count() as f32) * 7.6 + 6.0;
        self.draw_text(
            pixmap,
            &format!("{view_year}"),
            year_x,
            y + 2.0,
            11.5,
            true,
            theme.text_secondary.with_alpha(0.75 * alpha),
            scale,
        );

        // `<` and `>` arrows on right of month column
        let arrow_w = 18.0;
        let next_x = x + month_w - arrow_w;
        let prev_x = next_x - arrow_w - 2.0;
        for (ax, sym, act) in [
            (prev_x, "‹", HitAction::CalendarPrevMonth),
            (next_x, "›", HitAction::CalendarNextMonth),
        ] {
            let hov = pointer.is_some_and(|(px, py)| {
                px >= ax && px <= ax + arrow_w && py >= y && py <= y + 18.0
            });
            if hov {
                draw_circle(
                    pixmap,
                    (ax + arrow_w * 0.5) * scale,
                    (y + 9.0) * scale,
                    9.0 * scale,
                    Rgba::rgb(255, 255, 255).with_alpha(0.12 * alpha),
                );
            }
            self.draw_text(
                pixmap,
                sym,
                ax + 6.0,
                y,
                13.0,
                true,
                theme.text_primary.with_alpha(0.84 * alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x: ax,
                y,
                width: arrow_w,
                height: 18.0,
                action: act,
            });
        }

        // Weekday headers
        let cell_w = 28.0;
        let weekdays = ["L", "M", "X", "J", "V", "S", "D"];
        for (i, wd) in weekdays.iter().enumerate() {
            self.draw_text(
                pixmap,
                wd,
                x + 9.0 + (i as f32) * cell_w,
                y + 22.0,
                9.5,
                true,
                theme.text_secondary.with_alpha(0.72 * alpha),
                scale,
            );
        }

        // Days grid (exact 19px circular pills, solid red #ff453a on today)
        let first = NaiveDate::from_ymd_opt(view_year, view_month, 1).unwrap_or(today);
        let start_col = first.weekday().num_days_from_monday() as i32;
        let days_count = days_in_month(view_year, view_month);
        let total_rows = ((start_col + days_count as i32 + 6) / 7).max(5);
        let row_step = if total_rows >= 6 { 18.5 } else { 21.0 };
        let day_d = if total_rows >= 6 { 17.0 } else { 19.0 };

        for day in 1..=days_count {
            let idx = start_col + (day as i32) - 1;
            let col = (idx % 7) as f32;
            let row = (idx / 7) as f32;
            let cx = x + col * cell_w + (cell_w - day_d) * 0.5;
            let cy = y + 38.0 + row * row_step;
            let is_today = viewing_current && day == today.day();
            let is_selected = day == selected_day && !is_today;
            let has_event = state
                .calendar_event_days
                .contains(&(view_year, view_month, day));
            let hovered = pointer.is_some_and(|(px, py)| {
                px >= cx && px <= cx + day_d && py >= cy && py <= cy + day_d
            });

            if is_today || is_selected || hovered {
                let disc_col = if is_today {
                    theme.calendar_today_bg.with_alpha(alpha)
                } else if is_selected {
                    Rgba::rgb(255, 255, 255).with_alpha(0.24 * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.14 * alpha)
                };
                draw_circle(
                    pixmap,
                    (cx + day_d * 0.5) * scale,
                    (cy + day_d * 0.5) * scale,
                    (day_d * 0.5) * scale,
                    disc_col,
                );
            }

            let is_weekend = (idx % 7) >= 5;
            let lbl = format!("{day}");
            let tx_off = if day < 10 { 6.0 } else { 3.0 };
            self.draw_text(
                pixmap,
                &lbl,
                cx + tx_off,
                cy + 2.5,
                10.2,
                true,
                if is_today {
                    Rgba::rgb(255, 255, 255).with_alpha(alpha)
                } else if is_weekend {
                    theme.text_secondary.with_alpha(0.75 * alpha)
                } else {
                    theme.text_primary.with_alpha(alpha)
                },
                scale,
            );

            if has_event {
                draw_circle(
                    pixmap,
                    (cx + day_d * 0.5) * scale,
                    (cy + day_d - 1.5) * scale,
                    1.5 * scale,
                    if is_today {
                        Rgba::rgb(255, 255, 255).with_alpha(alpha)
                    } else {
                        Rgba::rgb(255, 255, 255).with_alpha(0.70 * alpha)
                    },
                );
            }

            hits.targets.push(HitTarget {
                x: cx,
                y: cy,
                width: day_d,
                height: day_d,
                action: HitAction::SelectCalendarDay(day),
            });
        }

        // ── Right Agenda Column (exact calendar.webp right column) ──
        let rx = x + month_w + 22.0;
        let rw = w - month_w - 22.0;

        let day_heading = if viewing_current && selected_day == today.day() {
            format!(
                "Hoy, {} de {}",
                today.day(),
                spanish_month_full(today.month()).to_lowercase()
            )
        } else {
            format!(
                "{selected_day} de {}",
                spanish_month_full(view_month).to_lowercase()
            )
        };
        self.draw_text(
            pixmap,
            &day_heading,
            rx,
            y,
            13.8,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        if !viewing_current || selected_day != today.day() {
            let today_w = 42.0;
            let today_h = 20.0;
            let today_x = rx + rw - today_w;
            let hov = pointer.is_some_and(|(px, py)| {
                px >= today_x && px <= today_x + today_w && py >= y && py <= y + today_h
            });
            draw_frosted_button(
                pixmap, today_x, y, today_w, today_h, hov, theme, alpha, scale,
            );
            self.draw_text(
                pixmap,
                "Hoy",
                today_x + 10.0,
                y + 3.5,
                10.5,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
            hits.targets.push(HitTarget {
                x: today_x,
                y,
                width: today_w,
                height: today_h,
                action: HitAction::CalendarToday,
            });
        }

        // Selected day event info / clean status rows
        let has_selected_event =
            state
                .calendar_event_days
                .contains(&(view_year, view_month, selected_day));

        let row_y = y + 28.0;
        if has_selected_event {
            if let Some(p) = rounded_rect_path(
                rx * scale,
                row_y * scale,
                rw * scale,
                28.0 * scale,
                8.0 * scale,
            ) {
                fill_path(
                    pixmap,
                    &p,
                    theme
                        .glass_card
                        .with_alpha((theme.glass_card.a as f32 / 255.0) * alpha),
                );
            }
            draw_circle(
                pixmap,
                (rx + 14.0) * scale,
                (row_y + 14.0) * scale,
                3.5 * scale,
                theme.reminders_orange.with_alpha(alpha),
            );
            self.draw_text(
                pixmap,
                "Evento programado (.ics)",
                rx + 26.0,
                row_y + 7.5,
                12.0,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
        } else {
            self.draw_text(
                pixmap,
                "Sin eventos para este día",
                rx,
                row_y + 10.0,
                12.2,
                true,
                theme.text_secondary.with_alpha(0.75 * alpha),
                scale,
            );
            self.draw_text(
                pixmap,
                "Coloca archivos .ics en ~/.local/share/isle/",
                rx,
                row_y + 30.0,
                10.8,
                false,
                theme.text_secondary.with_alpha(0.58 * alpha),
                scale,
            );
        }

        // Subtle bottom world-clock / system strip (exact .isle-cal-world-strip!)
        let strip_y = y + h - 22.0;
        fill_rect(
            pixmap,
            rx * scale,
            strip_y * scale,
            rw * scale,
            1.0 * scale,
            theme
                .divider
                .with_alpha((theme.divider.a as f32 / 255.0) * alpha),
        );
        let mut parts: Vec<String> = vec![format!("Local {}", clock::now().format("%H:%M"))];
        if let Some(b) = state.brightness_percent {
            parts.push(format!("Brillo {b}%"));
        }
        if let Some(bat) = state.battery {
            parts.push(format!("Batería {}%", bat.percent));
        }
        self.draw_text(
            pixmap,
            &parts.join("   ·   "),
            rx + 2.0,
            strip_y + 6.0,
            10.5,
            false,
            theme.text_secondary.with_alpha(0.78 * alpha),
            scale,
        );
    }
}
