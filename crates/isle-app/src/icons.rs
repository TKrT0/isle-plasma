use isle_core::Rgba;
use std::f32::consts::{FRAC_PI_2, TAU};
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

/// Draws `svg` (an icon of `assets/icons`) `size` px wide, centred on (`cx`, `cy`).
pub fn draw_svg(pixmap: &mut Pixmap, svg: &[u8], cx: f32, cy: f32, size: f32) {
    let Ok(tree) = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()) else {
        return;
    };
    let scale = size / tree.size().width();
    let at = Transform::from_row(scale, 0.0, 0.0, scale, cx - size * 0.5, cy - size * 0.5);
    resvg::render(&tree, at, &mut pixmap.as_mut());
}
