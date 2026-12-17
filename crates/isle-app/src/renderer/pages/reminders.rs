//! Reminders tab (task list with inline input).

use super::*;
use isle_core::state::TASK_ROWS;

impl Renderer {
    /// 1:1 replica of `reminders.webp`:
    /// Orange title + orange pending count + circular `+` button,
    /// clean frameless rows with 16px circle ring + 1px bottom hairline under text,
    /// and bottom inline "New reminder" field!
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_reminders_page(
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
        let pending_count = state.tasks.iter().filter(|t| !t.completed).count();

        // Header row: "Reminders" (orange) on left, count (orange) + round "+" button on right
        self.draw_text(
            pixmap,
            "Recordatorios",
            x,
            y + 2.0,
            13.8,
            true,
            theme.reminders_orange.with_alpha(alpha),
            scale,
        );

        let plus_d = 24.0;
        let plus_x = x + w - plus_d;
        let plus_y = y;
        let plus_hover = pointer.is_some_and(|(px, py)| {
            px >= plus_x && px <= plus_x + plus_d && py >= plus_y && py <= plus_y + plus_d
        });
        draw_frosted_button(
            pixmap, plus_x, plus_y, plus_d, plus_d, plus_hover, theme, alpha, scale,
        );
        self.draw_text(
            pixmap,
            "+",
            plus_x + 7.5,
            plus_y + 4.0,
            13.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: plus_x,
            y: plus_y,
            width: plus_d,
            height: plus_d,
            action: HitAction::FocusTaskInput,
        });

        let cnt_str = format!("{pending_count}");
        self.draw_text(
            pixmap,
            &cnt_str,
            plus_x - 20.0,
            y + 2.5,
            13.8,
            true,
            theme.reminders_orange.with_alpha(alpha),
            scale,
        );

        // Task rows and the inline "New reminder" row at the bottom, always in view.
        let row_h = 24.4;
        let mut ry = y + 32.0;

        for task in state.tasks.iter().skip(state.task_scroll).take(TASK_ROWS) {
            let row_hover = pointer
                .is_some_and(|(px, py)| px >= x && px <= x + w && py >= ry && py <= ry + row_h);
            let ring_cx = x + 9.0;
            let ring_cy = ry + row_h * 0.5 - 1.0;
            let ring_r = 7.5;

            // 16px hollow ring; checked = orange ring with 8px solid orange dot inside
            draw_rounded_border(
                pixmap,
                (ring_cx - ring_r) * scale,
                (ring_cy - ring_r) * scale,
                (ring_r * 2.0) * scale,
                (ring_r * 2.0) * scale,
                ring_r * scale,
                1.5 * scale,
                if task.completed {
                    theme.reminders_orange.with_alpha(alpha)
                } else if row_hover {
                    Rgba::rgb(255, 255, 255).with_alpha(0.72 * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.46 * alpha)
                },
            );
            if task.completed {
                draw_circle(
                    pixmap,
                    ring_cx * scale,
                    ring_cy * scale,
                    4.0 * scale,
                    theme.reminders_orange.with_alpha(alpha),
                );
            }

            let when = task.when().unwrap_or_default();
            let when_w = if when.is_empty() {
                0.0
            } else {
                self.text_width(&when, 10.8, false, scale)
            };
            let when_ink = if task.completed {
                theme.text_secondary.with_alpha(0.5 * alpha)
            } else if task.overdue() {
                theme.negative.with_alpha(alpha)
            } else {
                theme.reminders_orange.with_alpha(0.9 * alpha)
            };
            self.draw_text(
                pixmap,
                &when,
                x + w - 26.0 - when_w,
                ry + 5.0,
                10.8,
                false,
                when_ink,
                scale,
            );
            let title = self.fit(&task.title, w - 64.0 - when_w, 12.5, scale);
            self.draw_text(
                pixmap,
                &title,
                x + 26.0,
                ry + 4.5,
                12.5,
                false,
                if task.completed {
                    Rgba::rgb(255, 255, 255).with_alpha(0.50 * alpha)
                } else {
                    theme.text_primary.with_alpha(alpha)
                },
                scale,
            );

            // Subtle hairline running under the text (exact .isle-reminder-line)
            fill_rect(
                pixmap,
                (x + 26.0) * scale,
                (ry + row_h - 1.0) * scale,
                (w - 26.0) * scale,
                1.0 * scale,
                theme
                    .divider
                    .with_alpha((theme.divider.a as f32 / 255.0) * alpha),
            );

            // Quiet × on right on hover
            let del_w = 22.0;
            let del_x = x + w - del_w;
            let del_hover = pointer.is_some_and(|(px, py)| {
                px >= del_x && px <= del_x + del_w && py >= ry && py <= ry + row_h
            });
            if row_hover || del_hover {
                if del_hover {
                    draw_circle(
                        pixmap,
                        (del_x + del_w * 0.5) * scale,
                        ring_cy * scale,
                        9.0 * scale,
                        Rgba::rgb(255, 255, 255).with_alpha(0.12 * alpha),
                    );
                }
                self.draw_text(
                    pixmap,
                    "×",
                    del_x + 7.0,
                    ry + 3.5,
                    12.5,
                    false,
                    Rgba::rgb(255, 255, 255)
                        .with_alpha((if del_hover { 1.0 } else { 0.65 }) * alpha),
                    scale,
                );
            }
            hits.targets.push(HitTarget {
                x: del_x,
                y: ry,
                width: del_w,
                height: row_h,
                action: HitAction::DeleteTask(task.id),
            });
            hits.targets.push(HitTarget {
                x,
                y: ry,
                width: w - del_w - 2.0,
                height: row_h,
                action: HitAction::ToggleTask(task.id),
            });

            ry += row_h;
        }

        // Bottom inline "New reminder" row (faint ring + plain transparent field, exact reminders.webp!)
        {
            let ring_cx = x + 9.0;
            let ring_cy = ry + row_h * 0.5 - 1.0;
            let ring_r = 7.5;
            draw_rounded_border(
                pixmap,
                (ring_cx - ring_r) * scale,
                (ring_cy - ring_r) * scale,
                (ring_r * 2.0) * scale,
                (ring_r * 2.0) * scale,
                ring_r * scale,
                1.5 * scale,
                if state.task_input_focused {
                    theme.reminders_orange.with_alpha(0.80 * alpha)
                } else {
                    Rgba::rgb(255, 255, 255).with_alpha(0.22 * alpha)
                },
            );

            // How the date was understood, while it is being written.
            let when = state.task_input_when().unwrap_or_default();
            let when_w = if when.is_empty() {
                0.0
            } else {
                self.text_width(&when, 10.8, true, scale)
            };
            self.draw_text(
                pixmap,
                &when,
                x + w - 4.0 - when_w,
                ry + 5.0,
                10.8,
                true,
                theme.reminders_orange.with_alpha(alpha),
                scale,
            );
            let field_txt = if state.task_input_focused {
                // The end of a long one is what is being written.
                let mut shown = state.task_input.as_str();
                while self.text_width(shown, 12.5, false, scale) > w - 48.0 - when_w {
                    let mut chars = shown.chars();
                    chars.next();
                    shown = chars.as_str();
                }
                if shown.is_empty() {
                    "|  llamar al banco 17:30".to_string()
                } else {
                    format!("{shown}|")
                }
            } else if !state.task_input.is_empty() {
                truncate(&state.task_input, 40)
            } else {
                "Nuevo recordatorio".to_string()
            };
            self.draw_text(
                pixmap,
                &field_txt,
                x + 26.0,
                ry + 4.5,
                12.5,
                false,
                if state.task_input.is_empty() {
                    Rgba::rgb(255, 255, 255).with_alpha(0.55 * alpha)
                } else {
                    theme.text_primary.with_alpha(alpha)
                },
                scale,
            );
            hits.targets.push(HitTarget {
                x,
                y: ry,
                width: w,
                height: row_h,
                action: HitAction::FocusTaskInput,
            });
        }
    }

    /// `text` cut to `width` logical px, with an ellipsis if it does not fit.
    fn fit(&mut self, text: &str, width: f32, size: f32, scale: f32) -> String {
        // No font draws text narrower than this on average.
        let most = (width / (size * 0.4)).max(4.0) as usize;
        let mut n = text.chars().count().min(most);
        loop {
            let shown = truncate(text, n);
            if n <= 4 || self.text_width(&shown, size, false, scale) <= width {
                return shown;
            }
            n -= 1;
        }
    }
}
