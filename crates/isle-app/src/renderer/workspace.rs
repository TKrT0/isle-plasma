//! Workspace pill at the top-left corner: one chip per virtual desktop (the active one
//! lit) and the current KDE activity when there is more than one.

use super::*;
use isle_core::WorkspaceView;

pub const WORKSPACE_CANVAS_WIDTH: u32 = 360;
pub const WORKSPACE_CANVAS_HEIGHT: u32 = 48;

const PILL_H: f32 = 28.0;
const LEFT_PAD: f32 = 10.0;
const SIDE: f32 = 6.0;
const CHIP_H: f32 = 22.0;
const FONT: f32 = 11.6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WorkspaceHitKind {
    Desktop(usize),
    Activity,
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceFrame {
    pub pill: Option<PillRect>,
    hits: Vec<(f32, f32, f32, f32, WorkspaceHitKind)>,
}

impl WorkspaceFrame {
    pub fn hit(&self, x: f32, y: f32) -> Option<WorkspaceHitKind> {
        self.hits
            .iter()
            .find(|(hx, hy, w, h, _)| x >= *hx && x <= hx + w && y >= *hy && y <= hy + h)
            .map(|h| h.4)
    }
}

fn text_w(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.6
}

fn chip_w(index: usize) -> f32 {
    text_w(&(index + 1).to_string(), FONT).max(0.0) + 14.0
}

/// Activity label, when there is more than one activity.
fn activity_label(view: &WorkspaceView) -> Option<String> {
    (view.activities.len() > 1)
        .then(|| truncate(view.current_activity_name().unwrap_or("Actividad"), 16))
}

/// The workspace pill at rest (untucked), in surface coordinates; None when hidden.
pub fn workspace_pill_rect(view: &WorkspaceView) -> Option<PillRect> {
    if !view.worth_showing() || view.hidden {
        return None;
    }
    let chips: f32 = if view.desktops.len() > 1 {
        (0..view.desktops.len()).map(chip_w).sum::<f32>() + 2.0 * (view.desktops.len() - 1) as f32
    } else {
        0.0
    };
    let activity_w = activity_label(view).map_or(0.0, |a| text_w(&a, FONT) + 20.0);
    let sep = if chips > 0.0 && activity_w > 0.0 {
        9.0
    } else {
        0.0
    };
    let width = (SIDE * 2.0 + chips + sep + activity_w).round();
    Some(PillRect {
        x: LEFT_PAD,
        y: 0.0,
        width,
        height: PILL_H,
        radius: PILL_H * 0.5,
    })
}

impl Renderer {
    pub fn render_workspace(
        &mut self,
        view: &WorkspaceView,
        theme: &ResolvedTheme,
        dst_argb8888: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        scale: f32,
    ) -> (WorkspaceFrame, Option<PixelRect>) {
        let mut frame = WorkspaceFrame::default();
        let Some(mut pixmap) = self.workspace_frame.begin(buf_w, buf_h) else {
            dst_argb8888.fill(0);
            return (frame, None);
        };
        let mut dirty = None;
        if let Some(full) = workspace_pill_rect(view) {
            let activity = activity_label(view);
            let chips: f32 = if view.desktops.len() > 1 {
                (0..view.desktops.len()).map(chip_w).sum::<f32>()
                    + 2.0 * (view.desktops.len() - 1) as f32
            } else {
                0.0
            };
            let sep = if chips > 0.0 && activity.is_some() {
                9.0
            } else {
                0.0
            };
            let (pill, t) = tuck_rect(full, view.tuck, view.lift, false);
            frame.pill = Some(pill);
            if t >= TUCK_CONTENT_MAX {
                ensure_capsule(&mut self.workspace_capsule, theme, pill, 1.0, false, scale);
                if let Some(cap) = &self.workspace_capsule {
                    let dst_x = (pill.x * scale).round() as i32 - cap.pad_px;
                    let dst_y = (pill.y * scale).round() as i32 - cap.pad_px;
                    copy_pixmap_opaque(&mut pixmap, &cap.pixmap, dst_x, dst_y);
                }
                draw_sliver_tint(&mut pixmap, pill, 1.0, scale);
            } else {
                self.draw_workspace(
                    &mut pixmap,
                    view,
                    theme,
                    pill,
                    activity,
                    chips,
                    sep,
                    scale,
                    &mut frame,
                );
            }
            dirty = pill_dirty_rect(pill, scale, buf_w, buf_h);
        }
        let damage = self
            .workspace_frame
            .finish(pixmap, dst_argb8888, buf_w, dirty);
        (frame, damage)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_workspace(
        &mut self,
        pixmap: &mut Pixmap,
        view: &WorkspaceView,
        theme: &ResolvedTheme,
        pill: PillRect,
        activity: Option<String>,
        chips: f32,
        sep: f32,
        scale: f32,
        frame: &mut WorkspaceFrame,
    ) {
        let hovered_rim = view.pointer.is_some();
        ensure_capsule(
            &mut self.workspace_capsule,
            theme,
            pill,
            1.0 - (view.merge as f32 / 1000.0).clamp(0.0, 1.0),
            hovered_rim,
            scale,
        );
        if let Some(cap) = &self.workspace_capsule {
            let dst_x = (pill.x * scale).round() as i32 - cap.pad_px;
            let dst_y = (pill.y * scale).round() as i32 - cap.pad_px;
            copy_pixmap_opaque(pixmap, &cap.pixmap, dst_x, dst_y);
        }
        let pointer = view.pointer.map(|(x, y)| (x as f32, y as f32));
        let cy = pill.y + pill.height * 0.5;
        let mut x = pill.x + SIDE;

        if view.desktops.len() > 1 {
            for (i, desktop) in view.desktops.iter().enumerate() {
                let w = chip_w(i);
                let cy0 = cy - CHIP_H * 0.5;
                let hovered = pointer.is_some_and(|(px, py)| {
                    px >= x && px <= x + w && py >= cy0 && py <= cy0 + CHIP_H
                });
                if desktop.active || hovered {
                    let a = if desktop.active { 0.22 } else { 0.09 };
                    if let Some(p) = rounded_rect_path(
                        x * scale,
                        cy0 * scale,
                        w * scale,
                        CHIP_H * scale,
                        CHIP_H * 0.5 * scale,
                    ) {
                        fill_path(pixmap, &p, Rgba::rgb(255, 255, 255).with_alpha(a));
                    }
                }
                let label = (i + 1).to_string();
                let color = if desktop.active {
                    theme.text_primary
                } else {
                    theme.text_secondary.with_alpha(0.75)
                };
                self.draw_text(
                    pixmap,
                    &label,
                    x + (w - text_w(&label, FONT)) * 0.5,
                    cy - FONT * 0.6,
                    FONT,
                    desktop.active,
                    color,
                    scale,
                );
                frame
                    .hits
                    .push((x, pill.y, w, pill.height, WorkspaceHitKind::Desktop(i)));
                x += w + 2.0;
            }
            x += -2.0;
        }
        let _ = chips;
        if let Some(label) = activity {
            if sep > 0.0 {
                fill_rect(
                    pixmap,
                    (x + 4.0) * scale,
                    (cy - 7.0) * scale,
                    1.0_f32.max(scale.round()),
                    14.0 * scale,
                    Rgba::rgb(255, 255, 255).with_alpha(0.18),
                );
                x += sep;
            }
            let w = text_w(&label, FONT) + 20.0;
            let hovered = pointer.is_some_and(|(px, _)| px >= x && px <= x + w);
            self.draw_text(
                pixmap,
                &label,
                x + 10.0,
                cy - FONT * 0.6,
                FONT,
                true,
                theme
                    .text_primary
                    .with_alpha(if hovered { 1.0 } else { 0.85 }),
                scale,
            );
            frame
                .hits
                .push((x, pill.y, w, pill.height, WorkspaceHitKind::Activity));
        }
    }
}
