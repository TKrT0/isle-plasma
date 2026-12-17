//! Call tab: only there while an app uses the microphone or the camera.

use super::*;

const BUTTON_H: f32 = 34.0;

impl Renderer {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn draw_call_page(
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
        let Some(call) = &state.call else {
            return;
        };
        let theme = &state.theme;
        let mic = state.visible_mic_active();
        let muted = mic.is_some() && state.mic_muted;
        let (icon, color) = match mic {
            Some(_) if muted => (CachedIconId::MicMuted, theme.negative),
            Some(_) if !state.camera_live() => (CachedIconId::Mic, theme.reminders_orange),
            None if !state.camera_live() => (CachedIconId::Screen, theme.reminders_orange),
            _ => (CachedIconId::Camera, theme.signal_green),
        };
        let (cx, cy) = ((x + 24.0) * scale, (y + 32.0) * scale);
        draw_circle(pixmap, cx, cy, 23.0 * scale, color.with_alpha(0.22 * alpha));
        self.draw_cached_icon(pixmap, icon, cx, cy, 22.0 * scale, color.with_alpha(alpha));

        // Time on the right. In minutes: they turn with the clock, at no cost.
        let time = elapsed_label(call.minutes());
        let time_w = self.text_width(&time, 24.0, true, scale);
        let since = format!("desde las {}", call.since.format("%H:%M"));
        let since_w = self.text_width(&since, 11.4, false, scale);
        let right = x + w - 4.0;
        let faint = theme.text_secondary.with_alpha(0.85 * alpha);
        let strong = theme.text_primary.with_alpha(alpha);
        self.draw_text(
            pixmap,
            &time,
            right - time_w,
            y + 8.0,
            24.0,
            true,
            strong,
            scale,
        );
        self.draw_text(
            pixmap,
            &since,
            right - since_w,
            y + 40.0,
            11.4,
            false,
            faint,
            scale,
        );

        let name = state.call_name();
        let title = call.place.title.as_deref().unwrap_or(name);
        let room = right - time_w.max(since_w) - 16.0 - (x + 62.0);
        let title = truncate(title, (room / 10.2) as usize);
        self.draw_text(
            pixmap,
            &title,
            x + 62.0,
            y + 11.0,
            17.0,
            true,
            strong,
            scale,
        );
        let used = [
            (mic.is_some(), "micrófono"),
            (state.camera_live(), "cámara"),
            (state.screen_shared(), "pantalla"),
        ];
        let used = used.into_iter().filter(|(on, _)| *on).map(|(_, what)| what);
        let using = used.collect::<Vec<_>>().join(", ");
        let sub = if call.place.title.is_some() {
            format!("{name} · {using}")
        } else {
            match &state.sharing {
                Some((_, with)) if mic.is_none() => with.clone(),
                _ => format!("Usa {using}"),
            }
        };
        let sub = truncate(&sub, (room / 6.9) as usize);
        self.draw_text(pixmap, &sub, x + 62.0, y + 38.0, 11.6, false, faint, scale);

        let mut buttons = Vec::new();
        if mic.is_some() {
            buttons.push(if muted {
                (
                    CachedIconId::MicMuted,
                    "Activar micro".to_string(),
                    HitAction::ToggleMicMute,
                )
            } else {
                (
                    CachedIconId::Mic,
                    "Silenciar".to_string(),
                    HitAction::ToggleMicMute,
                )
            });
        }
        if state.screen_shared() {
            let label = "Dejar de compartir".to_string();
            buttons.push((CachedIconId::Screen, label, HitAction::StopSharing));
        }
        if call.place.window.is_some() {
            let label = "Ir a la llamada".to_string();
            buttons.push((CachedIconId::OpenOut, label, HitAction::GoToCall));
        }
        let output = state.audio_outputs.iter();
        if state.audio_outputs.len() > 1
            && let Some(output) = output.clone().find(|o| o.name == state.audio_default)
        {
            let label = truncate(&output.description, 15);
            buttons.push((CachedIconId::Headphones, label, HitAction::NextAudioOutput));
        }
        let waiting = state.queued_in_meeting();
        if waiting > 0 {
            let label = format!(
                "{waiting} {}",
                if waiting == 1 { "aviso" } else { "avisos" }
            );
            let action = HitAction::SelectTab(ExpandedTab::Notifications);
            buttons.push((CachedIconId::Bell, label, action));
        }
        let mut widths: Vec<f32> = buttons
            .iter()
            .map(|(_, label, _)| 48.0 + self.text_width(label, 11.6, true, scale))
            .collect();
        // Too many for one row: these are clear enough as icons.
        for spare in [HitAction::NextAudioOutput, HitAction::GoToCall] {
            let row = widths.iter().sum::<f32>() + 8.0 * (widths.len().max(1) - 1) as f32;
            if row > w
                && let Some(i) = buttons.iter().position(|(.., action)| *action == spare)
            {
                buttons[i].1.clear();
                widths[i] = 38.0;
            }
        }
        let (mut bx, by) = (x, y + h - BUTTON_H - 8.0);
        for ((icon, label, action), bw) in buttons.into_iter().zip(widths) {
            let target = HitTarget {
                x: bx,
                y: by,
                width: bw,
                height: BUTTON_H,
                action,
            };
            let hot = state
                .pointer_pos
                .is_some_and(|(px, py)| target.contains(px, py));
            let alarm = muted && action == HitAction::ToggleMicMute;
            let r = BUTTON_H * 0.5 * scale;
            if !alarm {
                draw_frosted_button(pixmap, bx, by, bw, BUTTON_H, hot, theme, alpha, scale);
            } else if let Some(p) =
                rounded_rect_path(bx * scale, by * scale, bw * scale, BUTTON_H * scale, r)
            {
                let strength = if hot { 0.44 } else { 0.28 };
                fill_path(pixmap, &p, theme.negative.with_alpha(strength * alpha));
            }
            let mid = (by + BUTTON_H * 0.5) * scale;
            self.draw_cached_icon(pixmap, icon, (bx + 19.0) * scale, mid, 14.0 * scale, strong);
            self.draw_text(
                pixmap,
                &label,
                bx + 33.0,
                by + 9.5,
                11.6,
                true,
                strong,
                scale,
            );
            hits.targets.push(target);
            bx += bw + 8.0;
        }
    }
}
