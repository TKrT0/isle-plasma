//! Idle pill, compact activity pill and transient peek alerts.

use super::*;
use isle_core::{ALERT_LINE_H, PERMISSION_LINES, PermissionAnswer};

impl Renderer {
    /// zickrian/isle closed idle pill (32 px tall, centered bold clock + quiet date + subtle side dot).
    pub(in crate::renderer) fn draw_idle(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        pill: PillRect,
        alpha: f32,
        scale: f32,
    ) {
        let now = clock::now();
        let time_str = now.format("%H:%M").to_string();
        let date_str = format!("{} {}", spanish_weekday_short(now.weekday()), now.day());

        let theme = &state.theme;
        let cy = pill.y + pill.height * 0.5;

        // Unseen notification white dot on left (exact .isle-unseen-dot: 6px white)
        if state.unread_notifications > 0 {
            draw_circle(
                pixmap,
                (pill.x + 15.0) * scale,
                cy * scale,
                3.0 * scale,
                Rgba::rgb(255, 255, 255).with_alpha(0.95 * alpha),
            );
        }

        // Date + Time centered cleanly like zickrian/isle's .isle-compact-date + .isle-compact-clock
        let content_x = pill.x + 24.0;
        self.draw_text(
            pixmap,
            &date_str,
            content_x,
            cy - 7.5,
            12.2,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );
        self.draw_text(
            pixmap,
            &time_str,
            content_x + 54.0,
            cy - 8.2,
            13.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        // Soft breathing emerald charging orb on the right edge while plugged in.
        if state.is_charging() {
            draw_breathing_dot(
                pixmap,
                pill.x + pill.width - 14.5,
                cy,
                3.2,
                theme.signal_green,
                state.anim_time,
                2.6,
                alpha,
                scale,
                state.pulse_amp(),
            );
        }
    }

    /// Compact pill while Recording, Microphone, or Pomodoro is active.
    pub(in crate::renderer) fn draw_compact(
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
        let cy = pill.y + pill.height * 0.5;
        let charging_pad = if state.is_charging() { 16.0 } else { 0.0 };

        if state.is_charging() {
            draw_breathing_dot(
                pixmap,
                pill.x + pill.width - 14.5,
                cy,
                3.0,
                theme.signal_green,
                state.anim_time,
                2.6,
                alpha,
                scale,
                state.pulse_amp(),
            );
        }

        if let Some(rec) = &state.recording_active {
            let dot_col = if rec.paused {
                theme.reminders_orange
            } else {
                theme.calendar_today_bg
            };
            draw_breathing_dot(
                pixmap,
                pill.x + 16.0,
                cy,
                3.6,
                dot_col,
                state.anim_time,
                1.5,
                alpha,
                scale,
                if rec.paused { 0.0 } else { state.pulse_amp() },
            );
            let mins = rec.elapsed_secs / 60;
            let secs = rec.elapsed_secs % 60;
            let elapsed = format!("{mins:02}:{secs:02}");
            let lbl = truncate(&rec.label, 9);
            self.draw_text(
                pixmap,
                &lbl,
                pill.x + 28.0,
                cy - 7.0,
                11.6,
                true,
                theme.text_primary.with_alpha(alpha),
                scale,
            );

            // Live / muted microphone status icon beside the recording label (e.g. OBS + mic)
            let label_end_x = pill.x + 28.0 + (lbl.chars().count() as f32) * 7.6 + 10.0;
            if state.mic_active.is_some() || rec.backend == "OBS" {
                if state.mic_muted {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::MicMuted,
                        label_end_x * scale,
                        cy * scale,
                        12.0 * scale,
                        theme.negative.with_alpha(0.96 * alpha),
                    );
                } else {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Mic,
                        label_end_x * scale,
                        cy * scale,
                        12.0 * scale,
                        theme.reminders_orange.with_alpha(0.95 * alpha),
                    );
                }
            }

            // Right-aligned interactive Stop button (+ Pause button when OBS supports it)
            let btn_d = 20.0;
            let stop_x = pill.x + pill.width - btn_d - 8.0 - charging_pad;
            let btn_y = cy - btn_d * 0.5;
            let stop_hov = pointer.is_some_and(|(px, py)| {
                px >= stop_x && px <= stop_x + btn_d && py >= btn_y && py <= btn_y + btn_d
            });
            if let Some(sb) = rounded_rect_path(
                stop_x * scale,
                btn_y * scale,
                btn_d * scale,
                btn_d * scale,
                (btn_d * 0.5) * scale,
            ) {
                fill_path(
                    pixmap,
                    &sb,
                    theme
                        .calendar_today_bg
                        .with_alpha(if stop_hov { 0.44 } else { 0.28 } * alpha),
                );
            }
            if let Some(sq) = rounded_rect_path(
                (stop_x + 6.5) * scale,
                (btn_y + 6.5) * scale,
                7.0 * scale,
                7.0 * scale,
                1.8 * scale,
            ) {
                fill_path(
                    pixmap,
                    &sq,
                    Rgba::rgb(255, 255, 255).with_alpha(0.96 * alpha),
                );
            }
            hits.targets.push(HitTarget {
                x: stop_x - 2.0,
                y: btn_y - 2.0,
                width: btn_d + 4.0,
                height: btn_d + 4.0,
                action: HitAction::RecordingToggle,
            });

            let mut controls_left = stop_x - 6.0;
            if rec.can_pause {
                let pause_x = stop_x - btn_d - 5.0;
                let pause_hov = pointer.is_some_and(|(px, py)| {
                    px >= pause_x && px <= pause_x + btn_d && py >= btn_y && py <= btn_y + btn_d
                });
                draw_frosted_button(
                    pixmap, pause_x, btn_y, btn_d, btn_d, pause_hov, theme, alpha, scale,
                );
                self.draw_cached_icon(
                    pixmap,
                    if !rec.paused {
                        CachedIconId::Pause
                    } else {
                        CachedIconId::Play
                    },
                    (pause_x + btn_d * 0.5) * scale,
                    cy * scale,
                    9.5 * scale,
                    theme.text_primary.with_alpha(0.94 * alpha),
                );
                hits.targets.push(HitTarget {
                    x: pause_x - 1.0,
                    y: btn_y - 2.0,
                    width: btn_d + 2.0,
                    height: btn_d + 4.0,
                    action: HitAction::RecordingPause,
                });
                controls_left = pause_x - 6.0;
            }

            self.draw_text(
                pixmap,
                &elapsed,
                (controls_left - 40.0).max(pill.x + 88.0),
                cy - 7.0,
                12.0,
                true,
                dot_col.with_alpha(0.96 * alpha),
                scale,
            );
            return;
        }

        if let Some(job) = state.jobs.first() {
            self.draw_job(pixmap, state, hits, job, pill, charging_pad, alpha, scale);
            return;
        }

        if state.in_meeting() {
            self.draw_meeting(pixmap, state, hits, pill, charging_pad, alpha, scale);
            return;
        }

        // Active Pomodoro compact pill: mini circular ring + tabular countdown + clock
        let ring_color = if state.pomodoro.is_break {
            theme.signal_blue
        } else {
            theme.signal_green
        };
        icons::draw_progress_ring(
            pixmap,
            (pill.x + 17.0) * scale,
            cy * scale,
            7.0 * scale,
            2.0 * scale,
            state.pomodoro.progress(),
            Rgba::rgb(255, 255, 255).with_alpha(0.20 * alpha),
            ring_color.with_alpha(alpha),
        );

        let timer_str = state.pomodoro.formatted();
        self.draw_text(
            pixmap,
            &timer_str,
            pill.x + 32.0,
            cy - 7.5,
            13.0,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );

        let time_str = clock::now().format("%H:%M").to_string();
        self.draw_text(
            pixmap,
            &time_str,
            pill.x + pill.width - 52.0 - charging_pad,
            cy - 7.0,
            12.0,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );
    }

    /// An app uses the microphone or the camera: which one, and a button to mute.
    #[allow(clippy::too_many_arguments)]
    fn draw_meeting(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        pill: PillRect,
        right_pad: f32,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let cy = pill.y + pill.height * 0.5;
        let mic = state.visible_mic_active();
        let muted = mic.is_some() && state.mic_muted;
        let dot = match mic {
            Some(_) if muted => theme.negative,
            None if state.camera_live() => theme.signal_green,
            _ => theme.reminders_orange,
        };
        draw_breathing_dot(
            pixmap,
            pill.x + 16.0,
            cy,
            3.5,
            dot,
            state.anim_time,
            2.0,
            alpha,
            scale,
            if mic.is_some() && !muted {
                state.pulse_amp()
            } else {
                0.0
            },
        );
        let color = if muted {
            theme.text_secondary
        } else {
            theme.text_primary
        };
        let time = state.call.as_ref().map(|c| elapsed_label(c.minutes()));
        let time = time.unwrap_or_default();
        let name = truncate(
            state.call_name(),
            18usize.saturating_sub(time.chars().count()),
        );
        let text_x = pill.x + 28.0;
        let faint = theme.text_secondary.with_alpha(0.85 * alpha);
        let name_w = self.text_width(&name, 11.5, true, scale);
        let (size, y) = (11.5, cy - 6.8);
        self.draw_text(
            pixmap,
            &name,
            text_x,
            y,
            size,
            true,
            color.with_alpha(alpha),
            scale,
        );
        self.draw_text(
            pixmap,
            &time,
            text_x + name_w + 8.0,
            y,
            size,
            false,
            faint,
            scale,
        );

        let d = 20.0;
        let mut right = pill.x + pill.width - 8.0 - right_pad;
        if mic.is_some() {
            let x = right - d;
            let target = HitTarget {
                x: x - 2.0,
                y: cy - d * 0.5 - 2.0,
                width: d + 4.0,
                height: d + 4.0,
                action: HitAction::ToggleMicMute,
            };
            let hot = state
                .pointer_pos
                .is_some_and(|(px, py)| target.contains(px, py));
            if muted {
                let strength = if hot { 0.44 } else { 0.28 };
                draw_circle(
                    pixmap,
                    (x + d * 0.5) * scale,
                    cy * scale,
                    d * 0.5 * scale,
                    theme.negative.with_alpha(strength * alpha),
                );
            } else {
                draw_frosted_button(pixmap, x, cy - d * 0.5, d, d, hot, theme, alpha, scale);
            }
            let (icon, color) = if muted {
                (CachedIconId::MicMuted, theme.negative)
            } else {
                (CachedIconId::Mic, theme.text_primary)
            };
            self.draw_cached_icon(
                pixmap,
                icon,
                (x + d * 0.5) * scale,
                cy * scale,
                12.0 * scale,
                color.with_alpha(0.96 * alpha),
            );
            hits.targets.push(target);
            right = x - 6.0;
        }
        if state.camera_live() {
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Camera,
                (right - 7.0) * scale,
                cy * scale,
                13.0 * scale,
                theme.signal_green.with_alpha(0.95 * alpha),
            );
            right -= 18.0;
        }
        if state.screen_shared() {
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Screen,
                (right - 7.0) * scale,
                cy * scale,
                13.0 * scale,
                theme.reminders_orange.with_alpha(0.95 * alpha),
            );
        }
    }

    /// A file copy: ring, file, percent, and the buttons its app allows.
    #[allow(clippy::too_many_arguments)]
    fn draw_job(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        job: &isle_core::Job,
        pill: PillRect,
        right_pad: f32,
        alpha: f32,
        scale: f32,
    ) {
        use isle_core::JobOp;
        let theme = &state.theme;
        let cy = pill.y + pill.height * 0.5;
        icons::draw_progress_ring(
            pixmap,
            (pill.x + 17.0) * scale,
            cy * scale,
            7.0 * scale,
            2.0 * scale,
            job.percent as f32 / 100.0,
            Rgba::rgb(255, 255, 255).with_alpha(0.20 * alpha),
            if job.suspended {
                theme.reminders_orange
            } else {
                theme.signal_blue
            }
            .with_alpha(alpha),
        );

        let d = 20.0;
        let mut right = pill.x + pill.width - 8.0 - right_pad;
        let pause = if job.suspended {
            (CachedIconId::Play, JobOp::Resume)
        } else {
            (CachedIconId::Pause, JobOp::Suspend)
        };
        let buttons = [
            job.can_cancel
                .then_some((CachedIconId::Close, JobOp::Cancel)),
            job.can_suspend.then_some(pause),
        ];
        for (icon, op) in buttons.into_iter().flatten() {
            let (x, y) = (right - d, cy - d * 0.5);
            let hovered = state
                .pointer_pos
                .is_some_and(|(px, py)| px >= x && px <= x + d && py >= y && py <= y + d);
            draw_frosted_button(pixmap, x, y, d, d, hovered, theme, alpha, scale);
            self.draw_cached_icon(
                pixmap,
                icon,
                (x + d * 0.5) * scale,
                cy * scale,
                9.5 * scale,
                theme.text_primary.with_alpha(0.94 * alpha),
            );
            hits.targets.push(HitTarget {
                x: x - 1.0,
                y: y - 2.0,
                width: d + 2.0,
                height: d + 4.0,
                action: HitAction::Job(job.id, op),
            });
            right = x - 5.0;
        }

        // Monospace UI font: ~0.6 em per glyph.
        let percent = format!("{}%", job.percent);
        let percent_x = right - 3.0 - percent.len() as f32 * 12.0 * 0.6;
        self.draw_text(
            pixmap,
            &percent,
            percent_x,
            cy - 7.0,
            12.0,
            true,
            theme.text_secondary.with_alpha(0.9 * alpha),
            scale,
        );
        let label = match state.jobs.len() {
            1 if job.detail.is_empty() => job.title.clone(),
            1 => job.detail.clone(),
            n => format!("{n} tareas"),
        };
        let x = pill.x + 31.0;
        let room = ((percent_x - 6.0 - x) / (11.5 * 0.6)).max(1.0) as usize;
        self.draw_text(
            pixmap,
            &truncate(&label, room),
            x,
            cy - 6.8,
            11.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
    }

    /// An agent asking for a permission: who, what (literally), and the answers.
    fn draw_permission(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        pill: PillRect,
        alpha: f32,
        scale: f32,
    ) {
        let Some(ask) = state.permissions.front() else {
            return;
        };
        let theme = &state.theme;
        let (icon_x, cy) = (pill.x + 25.0, pill.y + 26.0);
        if !self.draw_icon_at(pixmap, &ask.icon, icon_x, cy, 30.0, alpha, scale) {
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Bell,
                icon_x * scale,
                cy * scale,
                16.0 * scale,
                theme.text_primary.with_alpha(alpha),
            );
        }
        let title = match state.permissions.len() {
            1 => truncate(&ask.title, 44),
            n => format!("{} (1 de {n})", truncate(&ask.title, 34)),
        };
        let x = pill.x + 51.0;
        self.draw_text(
            pixmap,
            &title,
            x,
            cy - 15.0,
            13.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        self.draw_text(
            pixmap,
            &format!("{}:", ask.verb),
            x,
            cy + 1.5,
            11.5,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );

        let lines = state.permission_lines();
        let shown = lines.len().min(PERMISSION_LINES);
        let row_y = pill.y + 52.0 + shown as f32 * ALERT_LINE_H + 6.0;
        // Text and answers come in together, once the pill has room for all of it.
        let open = ((pill.y + pill.height - row_y - 10.0) / 22.0).clamp(0.0, 1.0);
        let alpha = alpha * open;
        if alpha <= 0.01 {
            return;
        }
        if let Some(p) = rounded_rect_path(
            (pill.x + 12.0) * scale,
            (pill.y + 49.0) * scale,
            (pill.width - 24.0) * scale,
            (shown as f32 * ALERT_LINE_H + 5.0) * scale,
            7.0 * scale,
        ) {
            fill_path(pixmap, &p, Rgba::rgb(0, 0, 0).with_alpha(0.22 * alpha));
        }
        let first = state.permission_scroll;
        for (i, line) in lines.iter().skip(first).take(shown).enumerate() {
            self.draw_text(
                pixmap,
                line,
                pill.x + 20.0,
                pill.y + 52.0 + i as f32 * ALERT_LINE_H,
                11.5,
                false,
                theme.text_primary.with_alpha(alpha),
                scale,
            );
        }

        let button = |label: &str, answer| isle_core::NotifButton {
            label: label.to_string(),
            action: HitAction::Permission(ask.id, answer),
        };
        let mut buttons = vec![
            button("Denegar", PermissionAnswer::Deny),
            button("Ir a la terminal", PermissionAnswer::Terminal),
        ];
        if state.permission_allowable() {
            buttons.insert(0, button("Permitir", PermissionAnswer::Allow));
        } else {
            let left = lines.len().saturating_sub(first + shown);
            let hint = if left > 0 {
                format!("Baja: {left} líneas más")
            } else {
                "Demasiado largo".to_string()
            };
            self.draw_text(
                pixmap,
                &hint,
                pill.x + 20.0,
                row_y + 5.5,
                11.5,
                true,
                theme.reminders_orange.with_alpha(alpha),
                scale,
            );
        }
        let widths = self.notif_button_widths(&buttons, scale);
        let bx = pill.x + pill.width - 14.0 - Self::notif_row_width(&widths);
        // Answers only count when they can be read.
        let mut faint = UiHits {
            targets: Vec::new(),
            cards: Vec::new(),
        };
        let hits = if open > 0.9 { hits } else { &mut faint };
        let dismiss = (pill.x + pill.width - 24.0, pill.y + 6.0);
        hits.targets.push(HitTarget {
            x: dismiss.0,
            y: dismiss.1,
            width: 18.0,
            height: 18.0,
            action: HitAction::Permission(ask.id, PermissionAnswer::Dismiss),
        });
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Close,
            (dismiss.0 + 9.0) * scale,
            (dismiss.1 + 9.0) * scale,
            11.0 * scale,
            theme.text_primary.with_alpha(0.8 * alpha),
        );
        self.draw_notif_buttons(
            pixmap, state, hits, &buttons, &widths, bx, row_y, 26.0, alpha, scale,
        );
    }

    /// What a notification alert shows below its text: its buttons and × while hovered, or
    /// the reply field.
    fn draw_alert_row(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        pill: PillRect,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let extra = state.alert_body_lines().len().saturating_sub(1) as f32;
        let y = pill.y + 52.0 + extra * ALERT_LINE_H;
        // Fade the row in as the pill opens past its text.
        let row_alpha = alpha * ((pill.y + pill.height - y - 8.0) / 24.0).clamp(0.0, 1.0);
        if let Some((_, text)) = &state.reply {
            if row_alpha <= 0.01 {
                return;
            }
            let send = [isle_core::NotifButton {
                label: "Enviar".to_string(),
                action: HitAction::SendReply,
            }];
            let widths = self.notif_button_widths(&send, scale);
            let send_x = pill.x + pill.width - 12.0 - widths[0];
            let (x, w) = (pill.x + 12.0, send_x - pill.x - 20.0);
            if let Some(p) =
                rounded_rect_path(x * scale, y * scale, w * scale, 26.0 * scale, 13.0 * scale)
            {
                let bg = Rgba::rgb(255, 255, 255).with_alpha(0.10 * row_alpha);
                fill_path(pixmap, &p, bg);
            }
            // The end of a long reply is what is being written.
            let mut shown = text.as_str();
            while self.text_width(shown, 11.5, false, scale) > w - 26.0 {
                let mut chars = shown.chars();
                chars.next();
                shown = chars.as_str();
            }
            let placeholder = state
                .alert_record()
                .and_then(|r| r.reply_placeholder.as_deref())
                .unwrap_or_default();
            let (label, ink) = if text.is_empty() {
                (truncate(placeholder, 30), theme.text_secondary)
            } else {
                (shown.to_string(), theme.text_primary)
            };
            let ink_alpha = if text.is_empty() { 0.6 } else { 1.0 };
            self.draw_text(
                pixmap,
                &label,
                x + 12.0,
                y + 5.5,
                11.5,
                false,
                ink.with_alpha(ink_alpha * row_alpha),
                scale,
            );
            let caret = x + 12.0 + self.text_width(shown, 11.5, false, scale) + 1.0;
            if let Some(p) = rounded_rect_path(
                caret * scale,
                (y + 6.0) * scale,
                1.5 * scale,
                14.0 * scale,
                0.7 * scale,
            ) {
                fill_path(pixmap, &p, theme.signal_blue.with_alpha(row_alpha));
            }
            self.draw_notif_buttons(
                pixmap, state, hits, &send, &widths, send_x, y, 26.0, row_alpha, scale,
            );
            return;
        }
        if state.hovered
            && let Some(id) = state.alert_record().map(|r| r.id)
        {
            let (x, y) = (pill.x + pill.width - 24.0, pill.y + 6.0);
            hits.targets.push(HitTarget {
                x,
                y,
                width: 18.0,
                height: 18.0,
                action: HitAction::DismissNotification(id),
            });
            self.draw_cached_icon(
                pixmap,
                CachedIconId::Close,
                (x + 9.0) * scale,
                (y + 9.0) * scale,
                11.0 * scale,
                theme.text_primary.with_alpha(0.8 * alpha),
            );
            // Put off; a reminder has its own buttons for it.
            if state.alert_record().is_some_and(|r| r.task.is_none()) {
                // Below the ×: a picture may take the room beside it.
                let y = y + 19.0;
                hits.targets.push(HitTarget {
                    x,
                    y,
                    width: 18.0,
                    height: 18.0,
                    action: HitAction::SnoozeMenu(id),
                });
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Alarm,
                    (x + 9.0) * scale,
                    (y + 9.0) * scale,
                    12.0 * scale,
                    theme.text_primary.with_alpha(0.8 * alpha),
                );
            }
        }
        let buttons = state.transient_buttons();
        if !buttons.is_empty() && row_alpha > 0.01 {
            let widths = self.notif_button_widths(&buttons, scale);
            let x = pill.x + (pill.width - Self::notif_row_width(&widths)) * 0.5;
            self.draw_notif_buttons(
                pixmap, state, hits, &buttons, &widths, x, y, 26.0, row_alpha, scale,
            );
        }
    }

    /// Exact zickrian/isle Peek Alerts (`pill-charging.webp`, `pill-notification.webp`, Volume/Brightness).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_peek_alert(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        pill: PillRect,
        alpha: f32,
        scale: f32,
    ) {
        let Some((event, _)) = &state.transient else {
            return;
        };
        let theme = &state.theme;
        // Notification alerts grow downwards for their buttons: content stays in the top 52.
        let content_h = match event {
            TransientEvent::Notification { .. } | TransientEvent::Permission => {
                pill.height.min(52.0)
            }
            _ => pill.height,
        };
        let cy = pill.y + content_h * 0.5;
        let badge_cx = pill.x + 9.0 + 16.0; // PADDING (9) + badge radius (16)

        if matches!(event, TransientEvent::Notification { .. }) {
            self.draw_alert_row(pixmap, state, hits, pill, alpha, scale);
        }

        match event {
            TransientEvent::Battery {
                percent,
                state: charge_state,
            } => {
                // 1:1 replica of pill-charging.webp: 32px ring around 22px lit green badge + lightning bolt,
                // bold title + muted subtitle, and large 18px right-aligned percentage!
                let charging = *charge_state == BatteryChargeState::Charging;
                let ring_col = match charge_state {
                    BatteryChargeState::Charging | BatteryChargeState::Full => theme.signal_green,
                    BatteryChargeState::Discharging if *percent <= 20 => theme.negative,
                    _ => theme.text_primary,
                };

                // 32px ring (radius 14.5, stroke 2.8)
                icons::draw_progress_ring(
                    pixmap,
                    badge_cx * scale,
                    cy * scale,
                    14.5 * scale,
                    2.8 * scale,
                    (*percent as f32 / 100.0).clamp(0.05, 1.0),
                    Rgba::rgb(255, 255, 255).with_alpha(0.18 * alpha),
                    ring_col.with_alpha(alpha),
                );
                // 22px inner lit badge (gently pulses when actively charging)
                let badge_amp = if charging { state.pulse_amp() } else { 0.0 };
                let badge_pulse = 0.24
                    + (0.20 + 0.14 * (0.5 - 0.5 * (state.anim_time * TAU / 2.2).cos()) - 0.24)
                        * badge_amp;
                draw_circle(
                    pixmap,
                    badge_cx * scale,
                    cy * scale,
                    10.5 * scale,
                    ring_col.with_alpha(badge_pulse * alpha),
                );
                if charging {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Bolt,
                        badge_cx * scale,
                        cy * scale,
                        11.5 * scale,
                        Rgba::rgb(255, 255, 255).with_alpha(alpha),
                    );
                } else {
                    icons::draw_battery(
                        pixmap,
                        badge_cx * scale,
                        cy * scale,
                        11.5 * scale,
                        *percent,
                        false,
                        Rgba::rgb(255, 255, 255).with_alpha(alpha),
                    );
                }

                let (title, sub) = match charge_state {
                    BatteryChargeState::Charging if *percent >= 80 => {
                        ("Cargando", "Ya puedes desconectarlo")
                    }
                    BatteryChargeState::Charging => ("Cargando", "Cargador conectado"),
                    BatteryChargeState::Full if *percent < 95 => {
                        ("Carga lista", "En el límite de carga")
                    }
                    BatteryChargeState::Full => ("Carga completa", "Batería al máximo"),
                    BatteryChargeState::Discharging if *percent <= 20 => {
                        ("Batería baja", "Conecta el cargador")
                    }
                    _ => ("Batería", "Con batería"),
                };
                self.draw_text(
                    pixmap,
                    title,
                    pill.x + 51.0,
                    cy - 15.0,
                    13.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                self.draw_text(
                    pixmap,
                    sub,
                    pill.x + 51.0,
                    cy + 1.5,
                    11.2,
                    false,
                    theme.text_secondary.with_alpha(0.84 * alpha),
                    scale,
                );

                // Large 18px right-aligned percentage (exact .isle-peek-value)
                let pct = format!("{percent}%");
                let pct_x = pill.x + pill.width - if *percent >= 100 { 64.0 } else { 54.0 };
                self.draw_text(
                    pixmap,
                    &pct,
                    pct_x,
                    cy - 10.5,
                    17.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
            }
            TransientEvent::Volume { percent, muted } => {
                let tone = if *muted || *percent == 0 {
                    theme.negative
                } else {
                    Rgba::rgb(255, 255, 255)
                };
                draw_top_lit_badge(
                    pixmap,
                    badge_cx,
                    cy,
                    16.0,
                    tone,
                    *muted || *percent == 0,
                    alpha,
                    scale,
                );
                self.draw_speaker(
                    pixmap,
                    badge_cx * scale,
                    cy * scale,
                    14.5 * scale,
                    *percent,
                    *muted,
                    if *muted {
                        theme.negative
                    } else {
                        theme.text_primary
                    }
                    .with_alpha(alpha),
                );

                let title = if *muted { "Silencio" } else { "Volumen" };
                self.draw_text(
                    pixmap,
                    title,
                    pill.x + 51.0,
                    cy - 14.5,
                    12.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );

                // Exact zickrian/isle .isle-level (5px tall, white fill #ffffff on 0.22 track)
                let bar_x = pill.x + 51.0;
                let bar_w = (pill.width - 106.0).max(76.0);
                let ratio = if *muted {
                    0.0
                } else {
                    (*percent as f32 / 100.0).clamp(0.0, 1.0)
                };
                draw_isle_level_bar(
                    pixmap,
                    bar_x,
                    cy + 5.0,
                    bar_w,
                    5.0,
                    ratio,
                    if *muted {
                        theme.negative
                    } else {
                        Rgba::rgb(255, 255, 255)
                    },
                    alpha,
                    scale,
                );

                let right_lbl = if *muted {
                    "0%".to_string()
                } else {
                    format!("{percent}%")
                };
                self.draw_text(
                    pixmap,
                    &right_lbl,
                    pill.x + pill.width - 46.0,
                    cy - 6.5,
                    12.0,
                    true,
                    theme.text_primary.with_alpha(0.95 * alpha),
                    scale,
                );
            }
            TransientEvent::Brightness { percent } => {
                draw_top_lit_badge(
                    pixmap,
                    badge_cx,
                    cy,
                    16.0,
                    theme.reminders_orange,
                    true,
                    alpha,
                    scale,
                );
                self.draw_cached_icon(
                    pixmap,
                    CachedIconId::Sun,
                    badge_cx * scale,
                    cy * scale,
                    14.5 * scale,
                    theme.reminders_orange.with_alpha(alpha),
                );

                self.draw_text(
                    pixmap,
                    "Brillo",
                    pill.x + 51.0,
                    cy - 14.5,
                    12.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );

                let bar_x = pill.x + 51.0;
                let bar_w = (pill.width - 106.0).max(76.0);
                draw_isle_level_bar(
                    pixmap,
                    bar_x,
                    cy + 5.0,
                    bar_w,
                    5.0,
                    (*percent as f32 / 100.0).clamp(0.0, 1.0),
                    Rgba::rgb(255, 255, 255),
                    alpha,
                    scale,
                );

                let pct = format!("{percent}%");
                self.draw_text(
                    pixmap,
                    &pct,
                    pill.x + pill.width - 46.0,
                    cy - 6.5,
                    12.0,
                    true,
                    theme.text_primary.with_alpha(0.95 * alpha),
                    scale,
                );
            }
            TransientEvent::MicMute { muted } => {
                let tone = if *muted {
                    theme.negative
                } else {
                    theme.signal_green
                };
                draw_top_lit_badge(pixmap, badge_cx, cy, 16.0, tone, true, alpha, scale);
                if *muted {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::MicMuted,
                        badge_cx * scale,
                        cy * scale,
                        14.5 * scale,
                        tone.with_alpha(alpha),
                    );
                } else {
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Mic,
                        badge_cx * scale,
                        cy * scale,
                        14.5 * scale,
                        tone.with_alpha(alpha),
                    );
                }

                let (title, sub) = if *muted {
                    ("Micrófono silenciado", "Entrada desactivada")
                } else {
                    ("Micrófono activo", "Entrada habilitada")
                };
                self.draw_text(
                    pixmap,
                    title,
                    pill.x + 51.0,
                    cy - 15.0,
                    13.2,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                self.draw_text(
                    pixmap,
                    sub,
                    pill.x + 51.0,
                    cy + 1.5,
                    11.2,
                    false,
                    theme.text_secondary.with_alpha(0.84 * alpha),
                    scale,
                );
            }
            TransientEvent::Permission => {
                self.draw_permission(pixmap, state, hits, pill, alpha, scale);
            }
            TransientEvent::Notification { app, summary, .. } => {
                // 1:1 replica of pill-notification.webp: 32px rounded icon badge + bold sender/summary + muted body
                let record = state.alert_record();
                if !self.draw_app_icon(pixmap, record, badge_cx, cy, 30.0, alpha, scale) {
                    draw_top_lit_badge(
                        pixmap,
                        badge_cx,
                        cy,
                        16.0,
                        theme.signal_blue,
                        true,
                        alpha,
                        scale,
                    );
                    self.draw_cached_icon(
                        pixmap,
                        CachedIconId::Bell,
                        badge_cx * scale,
                        cy * scale,
                        14.5 * scale,
                        Rgba::rgb(255, 255, 255).with_alpha(alpha),
                    );
                }
                let picture = record.is_some_and(|r| {
                    let (px, py) = (pill.x + pill.width - 46.0, cy);
                    self.draw_icon_at(pixmap, &r.image, px, py, 36.0, alpha, scale)
                });

                let title = if summary.trim().is_empty() {
                    app
                } else {
                    summary
                };
                self.draw_text(
                    pixmap,
                    &truncate(title, if picture { 25 } else { 30 }),
                    pill.x + 51.0,
                    cy - 15.0,
                    13.5,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                for (i, line) in state.alert_body_lines().iter().enumerate() {
                    let y = cy + 1.5 + i as f32 * ALERT_LINE_H;
                    // Lines appear as the pill opens over them.
                    let room = ((pill.y + pill.height - y - 10.0) / 10.0).clamp(0.0, 1.0);
                    let room = if i == 0 { 1.0 } else { room };
                    self.draw_text(
                        pixmap,
                        line,
                        pill.x + 51.0,
                        y,
                        11.5,
                        false,
                        theme.text_secondary.with_alpha(0.84 * alpha * room),
                        scale,
                    );
                }
            }
            TransientEvent::Info {
                title,
                failed,
                subtitle,
            } => {
                let (tint, icon) = if *failed {
                    (theme.reminders_orange, CachedIconId::Close)
                } else {
                    (theme.signal_green, CachedIconId::Check)
                };
                draw_top_lit_badge(pixmap, badge_cx, cy, 16.0, tint, true, alpha, scale);
                self.draw_cached_icon(
                    pixmap,
                    icon,
                    badge_cx * scale,
                    cy * scale,
                    13.5 * scale,
                    tint.with_alpha(alpha),
                );
                self.draw_text(
                    pixmap,
                    &truncate(title, 26),
                    pill.x + 51.0,
                    cy - 14.5,
                    13.0,
                    true,
                    theme.text_primary.with_alpha(alpha),
                    scale,
                );
                self.draw_text(
                    pixmap,
                    &truncate(subtitle, 32),
                    pill.x + 51.0,
                    cy + 1.5,
                    11.2,
                    false,
                    theme.text_secondary.with_alpha(0.84 * alpha),
                    scale,
                );
            }
        }
    }
}
