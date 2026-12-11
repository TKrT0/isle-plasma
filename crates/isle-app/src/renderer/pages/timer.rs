//! Timer tab (Pomodoro ring and work/break steppers).

use super::*;

impl Renderer {
    /// 1:1 replica of `timer.webp`:
    /// Left: large 104×104 ring with 24:58 & Focus centered inside + glowing tip dot
    /// Center: stacked `Work 25 - +` and `Break 5 - +` glass stepper pills
    /// Right: round Reset button + pill Start/Pause button
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_timer_page(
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
        let cy = y + h * 0.5;

        // 1. Large circular timer ring on left
        let ring_r = 49.0;
        let ring_cx = x + 60.0;
        let prog = state.pomodoro.progress();
        let ring_col = if state.pomodoro.running {
            if state.pomodoro.is_break {
                theme.signal_blue
            } else {
                Rgba::rgb(255, 255, 255)
            }
        } else {
            Rgba::rgb(255, 255, 255).with_alpha(0.55)
        };

        icons::draw_progress_ring(
            pixmap,
            ring_cx * scale,
            cy * scale,
            ring_r * scale,
            2.8 * scale,
            prog,
            Rgba::rgb(255, 255, 255).with_alpha(0.24 * alpha),
            ring_col.with_alpha(alpha),
        );

        // Glowing tip dot on ring perimeter (signature detail in timer.webp!)
        let tip_angle = -FRAC_PI_2 + TAU * prog;
        let tip_x = ring_cx + tip_angle.cos() * ring_r;
        let tip_y = cy + tip_angle.sin() * ring_r;
        draw_circle(
            pixmap,
            tip_x * scale,
            tip_y * scale,
            3.2 * scale,
            Rgba::rgb(255, 255, 255).with_alpha(alpha),
        );

        // Centered time & phase inside ring
        let timer_str = state.pomodoro.formatted();
        self.draw_text(
            pixmap,
            &timer_str,
            ring_cx - 33.0,
            cy - 16.0,
            21.5,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        let phase = if state.pomodoro.is_break {
            "Pausa"
        } else {
            "Foco"
        };
        self.draw_text(
            pixmap,
            phase,
            ring_cx - phase.chars().count() as f32 * 11.2 * 0.3,
            cy + 9.0,
            11.2,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );

        // 2. Center stacked stepper pills: "Work  25  -  +" and "Break  5  -  +"
        let step_w = 148.0;
        let step_h = 32.0;
        let step_x = x + (w - step_w) * 0.5 - 12.0;
        let work_y = cy - step_h - 4.0;
        let break_y = cy + 4.0;
        let locked = state.pomodoro.running;

        self.draw_stepper_pill(
            pixmap,
            state,
            hits,
            step_x,
            work_y,
            step_w,
            step_h,
            "Foco",
            state.pomodoro.work_mins,
            locked,
            HitAction::PomodoroWorkDelta(-5),
            HitAction::PomodoroWorkDelta(5),
            alpha,
            scale,
        );
        self.draw_stepper_pill(
            pixmap,
            state,
            hits,
            step_x,
            break_y,
            step_w,
            step_h,
            "Pausa",
            state.pomodoro.break_mins,
            locked,
            HitAction::PomodoroBreakDelta(-1),
            HitAction::PomodoroBreakDelta(1),
            alpha,
            scale,
        );

        // 3. Right controls: circular Reset (38×38) + pill Start/Pause (104×38)
        let ctrl_h = 38.0;
        let ctrl_y = cy - ctrl_h * 0.5;
        let start_w = 112.0;
        let start_x = x + w - start_w - 8.0;
        let reset_d = 38.0;
        let reset_x = start_x - reset_d - 10.0;

        let reset_hover = pointer.is_some_and(|(px, py)| {
            px >= reset_x && px <= reset_x + reset_d && py >= ctrl_y && py <= ctrl_y + reset_d
        });
        draw_frosted_button(
            pixmap,
            reset_x,
            ctrl_y,
            reset_d,
            reset_d,
            reset_hover,
            theme,
            alpha,
            scale,
        );
        self.draw_cached_icon(
            pixmap,
            CachedIconId::Reset,
            (reset_x + reset_d * 0.5) * scale,
            (ctrl_y + reset_d * 0.5) * scale,
            14.5 * scale,
            theme.text_primary.with_alpha(0.92 * alpha),
        );
        hits.targets.push(HitTarget {
            x: reset_x,
            y: ctrl_y,
            width: reset_d,
            height: reset_d,
            action: HitAction::PomodoroReset,
        });

        let start_hover = pointer.is_some_and(|(px, py)| {
            px >= start_x && px <= start_x + start_w && py >= ctrl_y && py <= ctrl_y + ctrl_h
        });
        draw_frosted_button(
            pixmap,
            start_x,
            ctrl_y,
            start_w,
            ctrl_h,
            start_hover,
            theme,
            alpha,
            scale,
        );
        self.draw_cached_icon(
            pixmap,
            if state.pomodoro.running {
                CachedIconId::Pause
            } else {
                CachedIconId::Play
            },
            (start_x + 26.0) * scale,
            (ctrl_y + ctrl_h * 0.5) * scale,
            13.5 * scale,
            theme.text_primary.with_alpha(alpha),
        );
        self.draw_text(
            pixmap,
            if state.pomodoro.running {
                "Pausar"
            } else {
                "Iniciar"
            },
            start_x + 42.0,
            ctrl_y + 10.5,
            13.2,
            true,
            theme.text_primary.with_alpha(alpha),
            scale,
        );
        hits.targets.push(HitTarget {
            x: start_x,
            y: ctrl_y,
            width: start_w,
            height: ctrl_h,
            action: HitAction::PomodoroToggle,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_stepper_pill(
        &mut self,
        pixmap: &mut Pixmap,
        state: &IslandState,
        hits: &mut UiHits,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        value: u32,
        locked: bool,
        dec_action: HitAction,
        inc_action: HitAction,
        alpha: f32,
        scale: f32,
    ) {
        let theme = &state.theme;
        let pointer = state.pointer_pos;
        if let Some(p) = rounded_rect_path(
            x * scale,
            y * scale,
            w * scale,
            h * scale,
            (h * 0.5) * scale,
        ) {
            fill_path(
                pixmap,
                &p,
                theme
                    .glass_card
                    .with_alpha((theme.glass_card.a as f32 / 255.0) * alpha),
            );
        }

        self.draw_text(
            pixmap,
            label,
            x + 14.0,
            y + 9.0,
            11.5,
            false,
            theme.text_secondary.with_alpha(0.84 * alpha),
            scale,
        );
        let val_str = format!("{value:>2}");
        self.draw_text(
            pixmap,
            &val_str,
            x + 62.0,
            y + 7.5,
            13.8,
            true,
            theme
                .text_primary
                .with_alpha((if locked { 0.65 } else { 1.0 }) * alpha),
            scale,
        );

        let btn_d = 24.0;
        let btn_y = y + (h - btn_d) * 0.5;
        let dec_x = x + w - btn_d * 2.0 - 8.0;
        let inc_x = x + w - btn_d - 4.0;
        let btn_alpha = if locked { 0.30 } else { 0.85 };

        for (bx, sym, act) in [(dec_x, "−", dec_action), (inc_x, "+", inc_action)] {
            let hov = !locked
                && pointer.is_some_and(|(px, py)| {
                    px >= bx && px <= bx + btn_d && py >= btn_y && py <= btn_y + btn_d
                });
            if hov {
                draw_circle(
                    pixmap,
                    (bx + btn_d * 0.5) * scale,
                    (btn_y + btn_d * 0.5) * scale,
                    (btn_d * 0.5) * scale,
                    Rgba::rgb(255, 255, 255).with_alpha(0.14 * alpha),
                );
            }
            self.draw_text(
                pixmap,
                sym,
                bx + 7.5,
                btn_y + 4.5,
                13.0,
                true,
                theme.text_primary.with_alpha(btn_alpha * alpha),
                scale,
            );
            if !locked {
                hits.targets.push(HitTarget {
                    x: bx,
                    y: btn_y,
                    width: btn_d,
                    height: btn_d,
                    action: act,
                });
            }
        }
    }
}
