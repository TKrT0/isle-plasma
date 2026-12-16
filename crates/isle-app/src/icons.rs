use isle_core::Rgba;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};

fn skia_color(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn fill(pixmap: &mut Pixmap, path: &Path, color: Rgba) {
    if color.a == 0 {
        return;
    }
    let mut paint = Paint::default();
    paint.set_color(skia_color(color));
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Safe vector stroke (always enforces width >= 1.25px to stay clear of tiny-skia's hairline_aa bug).
pub fn stroke_safe(pixmap: &mut Pixmap, path: &Path, color: Rgba, width: f32) {
    if color.a == 0 {
        return;
    }
    let mut paint = Paint::default();
    paint.set_color(skia_color(color));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: width.max(1.25),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

/// Crisp vector speaker icon with dynamic volume waves or mute slash.
pub fn draw_speaker(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    size: f32,
    percent: u8,
    muted: bool,
    color: Rgba,
) {
    let s = size / 16.0;
    let x0 = cx - 8.0 * s;
    let y0 = cy - 8.0 * s;

    // Speaker body + cone
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + 2.0 * s, y0 + 6.0 * s);
    pb.line_to(x0 + 5.2 * s, y0 + 6.0 * s);
    pb.line_to(x0 + 8.8 * s, y0 + 3.0 * s);
    pb.line_to(x0 + 8.8 * s, y0 + 13.0 * s);
    pb.line_to(x0 + 5.2 * s, y0 + 10.0 * s);
    pb.line_to(x0 + 2.0 * s, y0 + 10.0 * s);
    pb.close();
    if let Some(p) = pb.finish() {
        fill(pixmap, &p, color);
    }

    if muted || percent == 0 {
        // Clean diagonal X beside speaker
        let mut pb = PathBuilder::new();
        pb.move_to(x0 + 11.2 * s, y0 + 6.0 * s);
        pb.line_to(x0 + 14.8 * s, y0 + 10.0 * s);
        pb.move_to(x0 + 14.8 * s, y0 + 6.0 * s);
        pb.line_to(x0 + 11.2 * s, y0 + 10.0 * s);
        if let Some(p) = pb.finish() {
            stroke_safe(pixmap, &p, color, 1.6 * s);
        }
        return;
    }

    // Inner sound arc (always shown when > 0%)
    if let Some(arc1) = arc_path(x0 + 9.4 * s, cy, 2.8 * s, -0.78, 0.78, 8) {
        stroke_safe(pixmap, &arc1, color, 1.5 * s);
    }
    // Outer sound arc (shown when >= 45%)
    if percent >= 45
        && let Some(arc2) = arc_path(x0 + 9.4 * s, cy, 5.2 * s, -0.82, 0.82, 10)
    {
        stroke_safe(
            pixmap,
            &arc2,
            color.with_alpha(if percent >= 80 { 1.0 } else { 0.75 }),
            1.5 * s,
        );
    }
}

/// Crisp vector sun icon for screen brightness.
pub fn draw_sun(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(disc) = PathBuilder::from_circle(cx, cy, 3.3 * s) {
        fill(pixmap, &disc, color);
    }
    let mut pb = PathBuilder::new();
    for i in 0..8 {
        let angle = (i as f32) * (TAU / 8.0);
        let (sin, cos) = angle.sin_cos();
        pb.move_to(cx + cos * 5.2 * s, cy + sin * 5.2 * s);
        pb.line_to(cx + cos * 7.2 * s, cy + sin * 7.2 * s);
    }
    if let Some(rays) = pb.finish() {
        stroke_safe(pixmap, &rays, color, 1.5 * s);
    }
}

/// Crisp vector battery icon with live fill bar and optional charging accent.
pub fn draw_battery(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    size: f32,
    percent: u8,
    charging: bool,
    color: Rgba,
) {
    let s = size / 16.0;
    let w = 12.6 * s;
    let h = 7.6 * s;
    let x0 = cx - w * 0.5 - 0.6 * s;
    let y0 = cy - h * 0.5;

    // Outer shell
    if let Some(shell) = rounded_rect(x0, y0, w, h, 2.0 * s) {
        stroke_safe(pixmap, &shell, color.with_alpha(0.88), 1.35 * s);
    }
    // Positive terminal nub
    if let Some(nub) = rounded_rect(x0 + w + 0.9 * s, cy - 1.8 * s, 1.6 * s, 3.6 * s, 0.8 * s) {
        fill(pixmap, &nub, color.with_alpha(0.85));
    }
    // Inner charge fill
    let pad = 2.0 * s;
    let max_fw = (w - pad * 2.0).max(1.0);
    let fw = (max_fw * (percent as f32 / 100.0).clamp(0.08, 1.0)).max(1.5 * s);
    if let Some(bar) = rounded_rect(x0 + pad, y0 + pad, fw, (h - pad * 2.0).max(1.5), 1.0 * s) {
        fill(pixmap, &bar, color);
    }
    if charging {
        // Tiny bright dot/spark centered on battery
        if let Some(dot) = PathBuilder::from_circle(cx - 0.6 * s, cy, 1.5 * s) {
            fill(pixmap, &dot, Rgba::rgb(255, 255, 255));
        }
    }
}

/// Crisp vector microphone icon for live mic indicator.
pub fn draw_mic(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(capsule) = rounded_rect(cx - 2.4 * s, cy - 6.6 * s, 4.8 * s, 8.2 * s, 2.4 * s) {
        fill(pixmap, &capsule, color);
    }
    if let Some(cradle) = arc_path(cx, cy - 1.0 * s, 4.6 * s, 0.0, PI, 12) {
        stroke_safe(pixmap, &cradle, color, 1.45 * s);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy + 3.6 * s);
    pb.line_to(cx, cy + 6.4 * s);
    pb.move_to(cx - 2.6 * s, cy + 6.4 * s);
    pb.line_to(cx + 2.6 * s, cy + 6.4 * s);
    if let Some(stand) = pb.finish() {
        stroke_safe(pixmap, &stand, color, 1.45 * s);
    }
}

/// Crisp vector muted microphone icon (mic silhouette + diagonal slash).
pub fn draw_mic_muted(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    draw_mic(pixmap, cx, cy, size, color.with_alpha(0.62));
    let s = size / 16.0;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.8 * s, cy - 5.6 * s);
    pb.line_to(cx + 5.8 * s, cy + 5.6 * s);
    if let Some(slash) = pb.finish() {
        stroke_safe(pixmap, &slash, color, 1.75 * s);
    }
}

/// Crisp vector Play triangle or Pause double-bar icon.
pub fn draw_play_pause(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    size: f32,
    playing: bool,
    color: Rgba,
) {
    let s = size / 16.0;
    if playing {
        if let Some(left) = rounded_rect(cx - 3.6 * s, cy - 4.8 * s, 2.5 * s, 9.6 * s, 1.0 * s) {
            fill(pixmap, &left, color);
        }
        if let Some(right) = rounded_rect(cx + 1.1 * s, cy - 4.8 * s, 2.5 * s, 9.6 * s, 1.0 * s) {
            fill(pixmap, &right, color);
        }
    } else {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 3.0 * s, cy - 5.0 * s);
        pb.line_to(cx + 5.2 * s, cy);
        pb.line_to(cx - 3.0 * s, cy + 5.0 * s);
        pb.close();
        if let Some(tri) = pb.finish() {
            fill(pixmap, &tri, color);
        }
    }
}

/// Crisp circular reset arrow icon.
pub fn draw_reset(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(arc) = arc_path(
        cx,
        cy,
        4.6 * s,
        -FRAC_PI_2 + 0.45,
        TAU - FRAC_PI_2 - 0.15,
        18,
    ) {
        stroke_safe(pixmap, &arc, color, 1.55 * s);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 0.5 * s, cy - 6.6 * s);
    pb.line_to(cx + 2.4 * s, cy - 4.5 * s);
    pb.line_to(cx - 0.4 * s, cy - 2.4 * s);
    if let Some(arrow) = pb.finish() {
        stroke_safe(pixmap, &arrow, color, 1.45 * s);
    }
}

/// Circular progress ring (used for Pomodoro timer in Expanded & Compact modes).
#[allow(clippy::too_many_arguments)]
pub fn draw_progress_ring(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    progress: f32,
    track_color: Rgba,
    fill_color: Rgba,
) {
    if let Some(track) = arc_path(cx, cy, radius, 0.0, TAU, 36) {
        stroke_safe(pixmap, &track, track_color, thickness);
    }
    let p = progress.clamp(0.0, 1.0);
    if p > 0.005 {
        let end = -FRAC_PI_2 + TAU * p;
        if let Some(arc) = arc_path(cx, cy, radius, -FRAC_PI_2, end, 36) {
            stroke_safe(pixmap, &arc, fill_color, thickness);
        }
    }
}

/// Minimal geometric tab icons for the bottom pill switcher.
pub fn draw_timer_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(ring) = arc_path(cx, cy + 0.6 * s, 5.0 * s, 0.0, TAU, 24) {
        stroke_safe(pixmap, &ring, color, 1.45 * s);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy + 0.6 * s);
    pb.line_to(cx, cy - 2.2 * s);
    pb.move_to(cx, cy + 0.6 * s);
    pb.line_to(cx + 2.2 * s, cy + 1.6 * s);
    pb.move_to(cx - 1.8 * s, cy - 6.0 * s);
    pb.line_to(cx + 1.8 * s, cy - 6.0 * s);
    if let Some(hands) = pb.finish() {
        stroke_safe(pixmap, &hands, color, 1.4 * s);
    }
}

pub fn draw_clipboard_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(board) = rounded_rect(cx - 4.4 * s, cy - 4.6 * s, 8.8 * s, 10.6 * s, 1.8 * s) {
        stroke_safe(pixmap, &board, color, 1.4 * s);
    }
    if let Some(clip) = rounded_rect(cx - 2.2 * s, cy - 6.2 * s, 4.4 * s, 2.4 * s, 1.0 * s) {
        fill(pixmap, &clip, color);
    }
}

pub fn draw_calendar_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(frame) = rounded_rect(cx - 5.0 * s, cy - 4.2 * s, 10.0 * s, 9.6 * s, 2.0 * s) {
        stroke_safe(pixmap, &frame, color, 1.4 * s);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.0 * s, cy - 1.0 * s);
    pb.line_to(cx + 5.0 * s, cy - 1.0 * s);
    pb.move_to(cx - 2.4 * s, cy - 6.0 * s);
    pb.line_to(cx - 2.4 * s, cy - 3.6 * s);
    pb.move_to(cx + 2.4 * s, cy - 6.0 * s);
    pb.line_to(cx + 2.4 * s, cy - 3.6 * s);
    if let Some(lines) = pb.finish() {
        stroke_safe(pixmap, &lines, color, 1.4 * s);
    }
}

/// Crisp speedometer/gauge icon for the Usage tab (matches zickrian/isle usage.webp).
pub fn draw_usage_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    // Semi-circular speedometer arc (from ~150 deg to ~390 deg)
    let start = PI * 0.82;
    let end = TAU + PI * 0.18;
    if let Some(arc) = arc_path(cx, cy + 1.0 * s, 5.4 * s, start, end, 18) {
        stroke_safe(pixmap, &arc, color, 1.5 * s);
    }
    // Needle pointing up-right
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy + 1.2 * s);
    pb.line_to(cx + 3.2 * s, cy - 2.4 * s);
    if let Some(needle) = pb.finish() {
        stroke_safe(pixmap, &needle, color, 1.5 * s);
    }
    if let Some(hub) = PathBuilder::from_circle(cx, cy + 1.2 * s, 1.45 * s) {
        fill(pixmap, &hub, color);
    }
}

/// Crisp Antigravity 4-point sparkle mark (#3186ff) for the Usage header.
pub fn draw_agy_mark(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let r = 6.6 * s;
    let mid = 1.9 * s;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.quad_to(cx + mid * 0.6, cy - mid * 0.6, cx + r, cy);
    pb.quad_to(cx + mid * 0.6, cy + mid * 0.6, cx, cy + r);
    pb.quad_to(cx - mid * 0.6, cy + mid * 0.6, cx - r, cy);
    pb.quad_to(cx - mid * 0.6, cy - mid * 0.6, cx, cy - r);
    pb.close();
    if let Some(star) = pb.finish() {
        fill(pixmap, &star, color);
    }
}

/// Crisp vector notification bell icon.
pub fn draw_bell(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(dome) = arc_path(cx, cy - 1.2 * s, 4.2 * s, PI, TAU, 14) {
        stroke_safe(pixmap, &dome, color, 1.45 * s);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.2 * s, cy - 1.2 * s);
    pb.line_to(cx - 4.8 * s, cy + 3.2 * s);
    pb.line_to(cx + 4.8 * s, cy + 3.2 * s);
    pb.line_to(cx + 4.2 * s, cy - 1.2 * s);
    if let Some(body) = pb.finish() {
        stroke_safe(pixmap, &body, color, 1.45 * s);
    }
    if let Some(clapper) = PathBuilder::from_circle(cx, cy + 5.2 * s, 1.3 * s) {
        fill(pixmap, &clapper, color);
    }
}

/// Filled crescent moon (Do Not Disturb): the outer disc minus a disc offset up-right.
pub fn draw_moon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let r = 6.0 * s;
    // Carving disc, relative to the moon centre (y grows downwards).
    let (dx, dy, ri) = (3.4 * s, -2.6 * s, 5.0 * s);
    let d = (dx * dx + dy * dy).sqrt();
    let a = (r * r - ri * ri + d * d) / (2.0 * d);
    let h = (r * r - a * a).max(0.0).sqrt();
    let (ux, uy) = (dx / d, dy / d);
    let (bx, by) = (a * ux, a * uy);
    let p1 = (bx - h * uy, by + h * ux);
    let p2 = (bx + h * uy, by - h * ux);
    let toward_carve = dy.atan2(dx);

    let mut pb = PathBuilder::new();
    // Outer rim from p1 to p2, the long way round (away from the carving disc).
    arc_into(
        &mut pb,
        (cx, cy),
        r,
        p1.1.atan2(p1.0),
        p2.1.atan2(p2.0),
        toward_carve + PI,
        true,
    );
    // Inner rim back from p2 to p1, the side of the carving disc facing the moon centre.
    let (q2, q1) = ((p2.0 - dx, p2.1 - dy), (p1.0 - dx, p1.1 - dy));
    arc_into(
        &mut pb,
        (cx + dx, cy + dy),
        ri,
        q2.1.atan2(q2.0),
        q1.1.atan2(q1.0),
        toward_carve + PI,
        false,
    );
    pb.close();
    if let Some(path) = pb.finish() {
        fill(pixmap, &path, color);
    }
}

/// Appends an arc from `start` to `end` (radians) that passes through the `via` angle.
fn arc_into(
    pb: &mut PathBuilder,
    (cx, cy): (f32, f32),
    r: f32,
    start: f32,
    end: f32,
    via: f32,
    move_first: bool,
) {
    let wrap = |v: f32| v.rem_euclid(TAU);
    let ccw = wrap(end - start);
    let sweep = if wrap(via - start) <= ccw {
        ccw
    } else {
        ccw - TAU
    };
    let steps = 24;
    for i in 0..=steps {
        let t = start + sweep * (i as f32 / steps as f32);
        let (x, y) = (cx + t.cos() * r, cy + t.sin() * r);
        if i == 0 && move_first {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
}

/// Thin × for dismissing a card.
pub fn draw_close(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let d = size * 0.26;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - d, cy - d);
    pb.line_to(cx + d, cy + d);
    pb.move_to(cx + d, cy - d);
    pb.line_to(cx - d, cy + d);
    if let Some(path) = pb.finish() {
        stroke_safe(pixmap, &path, color, size * 0.11);
    }
}

/// Crisp mini checkmark for completed tasks.
pub fn draw_check(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.2 * s, cy + 0.2 * s);
    pb.line_to(cx - 1.2 * s, cy + 3.4 * s);
    pb.line_to(cx + 4.6 * s, cy - 3.2 * s);
    if let Some(p) = pb.finish() {
        stroke_safe(pixmap, &p, color, 1.8 * s);
    }
}

/// Crisp lightning bolt icon (for zickrian/isle's Charging ring badge).
pub fn draw_bolt(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let mut pb = PathBuilder::new();
    pb.move_to(cx + 1.0 * s, cy - 6.0 * s);
    pb.line_to(cx - 4.2 * s, cy + 0.8 * s);
    pb.line_to(cx - 0.2 * s, cy + 0.8 * s);
    pb.line_to(cx - 1.2 * s, cy + 6.0 * s);
    pb.line_to(cx + 4.2 * s, cy - 0.8 * s);
    pb.line_to(cx + 0.2 * s, cy - 0.8 * s);
    pb.close();
    if let Some(p) = pb.finish() {
        fill(pixmap, &p, color);
    }
}

/// Crisp trash can icon for Shelf clear button.
pub fn draw_trash(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 5.2 * s, cy - 3.6 * s);
    pb.line_to(cx + 5.2 * s, cy - 3.6 * s);
    pb.move_to(cx - 2.2 * s, cy - 5.6 * s);
    pb.line_to(cx + 2.2 * s, cy - 5.6 * s);
    pb.move_to(cx - 3.8 * s, cy - 3.6 * s);
    pb.line_to(cx - 3.2 * s, cy + 5.0 * s);
    pb.line_to(cx + 3.2 * s, cy + 5.0 * s);
    pb.line_to(cx + 3.8 * s, cy - 3.6 * s);
    if let Some(p) = pb.finish() {
        stroke_safe(pixmap, &p, color, 1.35 * s);
    }
}

/// Crisp shelf / inbox tray icon (zickrian/isle's Shelf tab icon).
pub fn draw_shelf_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let mut pb = PathBuilder::new();
    // Tray bowl
    pb.move_to(cx - 5.4 * s, cy + 0.8 * s);
    pb.line_to(cx - 5.4 * s, cy + 4.8 * s);
    pb.line_to(cx + 5.4 * s, cy + 4.8 * s);
    pb.line_to(cx + 5.4 * s, cy + 0.8 * s);
    // Down arrow into tray
    pb.move_to(cx, cy - 5.4 * s);
    pb.line_to(cx, cy + 1.4 * s);
    pb.move_to(cx - 2.8 * s, cy - 1.2 * s);
    pb.line_to(cx, cy + 1.6 * s);
    pb.line_to(cx + 2.8 * s, cy - 1.2 * s);
    if let Some(p) = pb.finish() {
        stroke_safe(pixmap, &p, color, 1.45 * s);
    }
}

/// Crisp rounded square checkmark icon (zickrian/isle's Reminders tab icon).
pub fn draw_reminders_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(frame) = rounded_rect(cx - 5.2 * s, cy - 5.2 * s, 10.4 * s, 10.4 * s, 3.0 * s) {
        stroke_safe(pixmap, &frame, color, 1.4 * s);
    }
    draw_check(pixmap, cx, cy, size * 0.62, color);
}

/// Crisp image landscape icon for Shelf image filter.
pub fn draw_image_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    if let Some(frame) = rounded_rect(cx - 5.2 * s, cy - 4.4 * s, 10.4 * s, 8.8 * s, 1.8 * s) {
        stroke_safe(pixmap, &frame, color, 1.35 * s);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.2 * s, cy + 3.4 * s);
    pb.line_to(cx - 1.2 * s, cy - 0.2 * s);
    pb.line_to(cx + 1.0 * s, cy + 1.8 * s);
    pb.line_to(cx + 2.6 * s, cy + 0.2 * s);
    pb.line_to(cx + 4.4 * s, cy + 3.4 * s);
    if let Some(p) = pb.finish() {
        stroke_safe(pixmap, &p, color, 1.25 * s);
    }
}

/// Crisp document/file icon for Shelf files filter.
pub fn draw_file_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 3.8 * s, cy - 5.2 * s);
    pb.line_to(cx + 1.4 * s, cy - 5.2 * s);
    pb.line_to(cx + 4.2 * s, cy - 2.4 * s);
    pb.line_to(cx + 4.2 * s, cy + 5.2 * s);
    pb.line_to(cx - 3.8 * s, cy + 5.2 * s);
    pb.close();
    if let Some(p) = pb.finish() {
        stroke_safe(pixmap, &p, color, 1.35 * s);
    }
}

/// Crisp text-lines icon for Shelf text filter.
pub fn draw_text_lines_icon(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 4.6 * s, cy - 3.2 * s);
    pb.line_to(cx + 4.6 * s, cy - 3.2 * s);
    pb.move_to(cx - 4.6 * s, cy);
    pb.line_to(cx + 4.6 * s, cy);
    pb.move_to(cx - 4.6 * s, cy + 3.2 * s);
    pb.line_to(cx + 1.6 * s, cy + 3.2 * s);
    if let Some(p) = pb.finish() {
        stroke_safe(pixmap, &p, color, 1.4 * s);
    }
}

/// Wi-Fi fan: a dot plus three arcs; arcs above `bars - 1` are dimmed. `off` dims every
/// part and adds a slash (Wi-Fi disabled or disconnected).
pub fn draw_wifi(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    size: f32,
    bars: u8,
    off: bool,
    color: Rgba,
) {
    let s = size / 16.0;
    let ox = cx;
    let oy = cy + 5.0 * s;
    let dim = color.with_alpha(color.a as f32 / 255.0 * 0.3);
    let start = -3.0 * std::f32::consts::FRAC_PI_4;
    let end = -std::f32::consts::FRAC_PI_4;
    let dot = if off || bars == 0 { dim } else { color };
    if let Some(path) = PathBuilder::from_circle(ox, oy, 1.4 * s) {
        fill(pixmap, &path, dot);
    }
    for (i, r) in [4.4_f32, 7.6, 10.8].into_iter().enumerate() {
        let lit = !off && bars as usize > i + 1;
        if let Some(path) = arc_path(ox, oy, r * s, start, end, 18) {
            stroke_safe(pixmap, &path, if lit { color } else { dim }, 1.7 * s);
        }
    }
    if off {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 6.0 * s, cy - 6.5 * s);
        pb.line_to(cx + 6.0 * s, cy + 5.5 * s);
        if let Some(path) = pb.finish() {
            stroke_safe(pixmap, &path, color, 1.6 * s);
        }
    }
}

/// Bluetooth rune.
pub fn draw_bluetooth(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let x = |v: f32| cx + (v - 8.0) * s;
    let y = |v: f32| cy + (v - 8.0) * s;
    let mut pb = PathBuilder::new();
    pb.move_to(x(4.2), y(4.8));
    pb.line_to(x(11.6), y(11.2));
    pb.line_to(x(8.0), y(14.4));
    pb.line_to(x(8.0), y(1.6));
    pb.line_to(x(11.6), y(4.8));
    pb.line_to(x(4.2), y(11.2));
    if let Some(path) = pb.finish() {
        stroke_safe(pixmap, &path, color, 1.5 * s);
    }
}

/// Night Light: a sun setting behind the horizon.
pub fn draw_night_light(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let hy = cy + 3.0 * s;
    if let Some(path) = arc_path(
        cx,
        hy,
        4.6 * s,
        std::f32::consts::PI,
        std::f32::consts::TAU,
        20,
    ) {
        stroke_safe(pixmap, &path, color, 1.5 * s);
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 7.0 * s, hy);
    pb.line_to(cx + 7.0 * s, hy);
    for a in [-150.0_f32, -120.0, -90.0, -60.0, -30.0] {
        let r = a.to_radians();
        pb.move_to(cx + r.cos() * 6.6 * s, hy + r.sin() * 6.6 * s);
        pb.line_to(cx + r.cos() * 8.2 * s, hy + r.sin() * 8.2 * s);
    }
    pb.move_to(cx - 3.5 * s, hy + 3.2 * s);
    pb.line_to(cx + 3.5 * s, hy + 3.2 * s);
    if let Some(path) = pb.finish() {
        stroke_safe(pixmap, &path, color, 1.4 * s);
    }
}

/// Control tab icon: two slider tracks with knobs.
pub fn draw_sliders(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let mut pb = PathBuilder::new();
    for (row, knob) in [(-3.5_f32, 3.0_f32), (3.5, -3.0)] {
        pb.move_to(cx - 7.0 * s, cy + row * s);
        pb.line_to(cx + 7.0 * s, cy + row * s);
        if let Some(path) = PathBuilder::from_circle(cx + knob * s, cy + row * s, 2.4 * s) {
            fill(pixmap, &path, color);
        }
    }
    if let Some(path) = pb.finish() {
        stroke_safe(pixmap, &path, color, 1.5 * s);
    }
}

/// Wired network: one box on top linked to two boxes below.
/// USB stick: body with a connector on top.
pub fn draw_usb(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let x0 = cx - 8.0 * s;
    let y0 = cy - 8.0 * s;
    if let Some(path) = rounded_rect(x0 + 4.5 * s, y0 + 5.5 * s, 7.0 * s, 9.5 * s, 1.6 * s) {
        fill(pixmap, &path, color);
    }
    if let Some(path) = rounded_rect(x0 + 5.75 * s, y0 + 1.0 * s, 4.5 * s, 4.0 * s, 0.6 * s) {
        stroke_safe(pixmap, &path, color, 1.2 * s);
    }
}

pub fn draw_ethernet(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let x0 = cx - 8.0 * s;
    let y0 = cy - 8.0 * s;
    for (x, y) in [(5.5, 1.5), (1.5, 10.5), (9.5, 10.5)] {
        if let Some(path) = rounded_rect(x0 + x * s, y0 + y * s, 5.0 * s, 4.2 * s, 1.0 * s) {
            fill(pixmap, &path, color);
        }
    }
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + 8.0 * s, y0 + 5.7 * s);
    pb.line_to(x0 + 8.0 * s, y0 + 8.2 * s);
    pb.move_to(x0 + 4.0 * s, y0 + 10.5 * s);
    pb.line_to(x0 + 4.0 * s, y0 + 8.2 * s);
    pb.line_to(x0 + 12.0 * s, y0 + 8.2 * s);
    pb.line_to(x0 + 12.0 * s, y0 + 10.5 * s);
    if let Some(path) = pb.finish() {
        stroke_safe(pixmap, &path, color, 1.4 * s);
    }
}

fn arc_path(cx: f32, cy: f32, r: f32, start_rad: f32, end_rad: f32, steps: usize) -> Option<Path> {
    if r <= 0.0 || steps == 0 {
        return None;
    }
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_rad + (end_rad - start_rad) * t;
        let x = cx + a.cos() * r;
        let y = cy + a.sin() * r;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish()
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.clamp(0.0, (w * 0.5).min(h * 0.5));
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Steaming cup: the screen is kept on.
pub fn draw_cup(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let (x, y) = (cx - 8.0 * s, cy - 8.0 * s);
    let mut pb = PathBuilder::new();
    pb.move_to(x + 2.5 * s, y + 6.5 * s);
    pb.line_to(x + 11.0 * s, y + 6.5 * s);
    pb.line_to(x + 11.0 * s, y + 10.5 * s);
    pb.quad_to(x + 11.0 * s, y + 14.0 * s, x + 7.5 * s, y + 14.0 * s);
    pb.line_to(x + 6.0 * s, y + 14.0 * s);
    pb.quad_to(x + 2.5 * s, y + 14.0 * s, x + 2.5 * s, y + 10.5 * s);
    pb.close();
    // Handle, then steam.
    pb.move_to(x + 11.0 * s, y + 7.8 * s);
    pb.quad_to(x + 14.4 * s, y + 7.8 * s, x + 14.0 * s, y + 9.8 * s);
    pb.quad_to(x + 13.6 * s, y + 11.6 * s, x + 11.0 * s, y + 11.4 * s);
    for dx in [5.2, 8.4] {
        pb.move_to(x + dx * s, y + 2.0 * s);
        pb.line_to(x + dx * s, y + 4.2 * s);
    }
    if let Some(path) = pb.finish() {
        stroke_safe(pixmap, &path, color, 1.4 * s);
    }
}

/// Eyedropper, for the colour picker.
pub fn draw_dropper(pixmap: &mut Pixmap, cx: f32, cy: f32, size: f32, color: Rgba) {
    let s = size / 16.0;
    let (x, y) = (cx - 8.0 * s, cy - 8.0 * s);
    let mut pb = PathBuilder::new();
    pb.move_to(x + 8.6 * s, y + 5.0 * s);
    pb.line_to(x + 2.6 * s, y + 11.0 * s);
    pb.line_to(x + 2.2 * s, y + 13.8 * s);
    pb.line_to(x + 5.0 * s, y + 13.4 * s);
    pb.line_to(x + 11.0 * s, y + 7.4 * s);
    pb.move_to(x + 7.4 * s, y + 3.8 * s);
    pb.line_to(x + 12.2 * s, y + 8.6 * s);
    if let Some(path) = pb.finish() {
        stroke_safe(pixmap, &path, color, 1.4 * s);
    }
    let mut bulb = PathBuilder::new();
    bulb.move_to(x + 10.0 * s, y + 6.0 * s);
    bulb.line_to(x + 12.4 * s, y + 3.6 * s);
    if let Some(path) = bulb.finish() {
        stroke_safe(pixmap, &path, color, 3.4 * s);
    }
}
