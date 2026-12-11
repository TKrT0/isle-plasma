//! Reminders tab (task list with inline input).

use super::*;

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

        // Task rows (up to 4 rows + inline "New reminder" row at bottom, 26px each)
        let row_h = 26.0;
        let mut ry = y + 32.0;

        for task in state.tasks.iter().take(4) {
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

            self.draw_text(
                pixmap,
                &truncate(&task.title, 54),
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
        if ry + row_h <= y + 154.0 {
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

            let field_txt = if state.task_input_focused {
                if state.task_input.is_empty() {
                    "|".to_string()
                } else {
                    format!("{}|", truncate(&state.task_input, 50))
                }
            } else if !state.task_input.is_empty() {
                truncate(&state.task_input, 50)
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
                if state.task_input.is_empty() && !state.task_input_focused {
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
}
