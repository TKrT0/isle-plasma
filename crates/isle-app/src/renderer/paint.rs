//! 2D drawing primitives: paths, glass rims, badges, buttons and buffer copies.

use super::*;

/// Copies a pre-rendered capsule pixmap directly into a freshly cleared target pixmap.
pub(in crate::renderer) fn copy_pixmap_opaque(
    dst: &mut Pixmap,
    src: &Pixmap,
    dst_x: i32,
    dst_y: i32,
) {
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    let sw = src.width() as i32;
    let sh = src.height() as i32;

    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + sw).min(dw);
    let y1 = (dst_y + sh).min(dh);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let src_data = src.data();
    let dst_data = dst.data_mut();
    let src_stride = (sw * 4) as usize;
    let dst_stride = (dw * 4) as usize;
    let copy_bytes = ((x1 - x0) * 4) as usize;
    let src_x_off = ((x0 - dst_x) * 4) as usize;
    let dst_x_off = (x0 * 4) as usize;

    for row in y0..y1 {
        let s_off = ((row - dst_y) as usize) * src_stride + src_x_off;
        let d_off = (row as usize) * dst_stride + dst_x_off;
        dst_data[d_off..d_off + copy_bytes].copy_from_slice(&src_data[s_off..s_off + copy_bytes]);
    }
}

pub(in crate::renderer) fn clear_rgba_rect(buf: &mut [u8], row_stride: usize, rect: PixelRect) {
    if rect.is_empty() {
        return;
    }
    let bx0 = (rect.x0 * 4) as usize;
    let bx1 = (rect.x1 * 4) as usize;
    for row in rect.y0..rect.y1 {
        let off = (row as usize) * row_stride;
        buf[off + bx0..off + bx1].fill(0);
    }
}

pub(in crate::renderer) fn to_skia_color(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

pub(in crate::renderer) fn fill_path(pixmap: &mut Pixmap, path: &Path, color: Rgba) {
    if color.a == 0 {
        return;
    }
    let mut paint = Paint::default();
    paint.set_color(to_skia_color(color));
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Draws zickrian/isle's signature specular glass edge (brighter on top, gentler on bottom)
/// via `FillRule::EvenOdd` + vertical `LinearGradient` (100% immune to hairline_aa panics).
#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn draw_glass_rim_gradient(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    thickness: f32,
    top_color: Rgba,
    bottom_color: Rgba,
) {
    if (top_color.a == 0 && bottom_color.a == 0) || w <= thickness * 2.0 || h <= thickness * 2.0 {
        return;
    }
    let mut pb = PathBuilder::new();
    append_rounded_rect(&mut pb, x, y, w, h, r);
    append_rounded_rect(
        &mut pb,
        x + thickness,
        y + thickness,
        w - thickness * 2.0,
        h - thickness * 2.0,
        (r - thickness).max(0.0),
    );
    let Some(path) = pb.finish() else {
        return;
    };
    let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x, y + h),
        vec![
            GradientStop::new(0.0, to_skia_color(top_color)),
            GradientStop::new(1.0, to_skia_color(bottom_color)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::EvenOdd,
        Transform::identity(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn draw_top_highlight_rim(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    alpha: f32,
    scale: f32,
) {
    draw_glass_rim_gradient(
        pixmap,
        x,
        y,
        w,
        h,
        r,
        1.0 * scale,
        Rgba::rgb(255, 255, 255).with_alpha(0.14 * alpha),
        Rgba::new(255, 255, 255, 0),
    );
}

#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn draw_rounded_border(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    thickness: f32,
    color: Rgba,
) {
    if color.a == 0 || w <= thickness * 2.0 || h <= thickness * 2.0 || thickness <= 0.0 {
        return;
    }
    let mut pb = PathBuilder::new();
    append_rounded_rect(&mut pb, x, y, w, h, r);
    append_rounded_rect(
        &mut pb,
        x + thickness,
        y + thickness,
        w - thickness * 2.0,
        h - thickness * 2.0,
        (r - thickness).max(0.0),
    );
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(color));
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::EvenOdd,
            Transform::identity(),
            None,
        );
    }
}

pub(in crate::renderer) fn fill_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: Rgba,
) {
    let sx = x.round();
    let sy = y.round();
    let sw = w.round().max(1.0);
    let sh = h.round().max(1.0);
    if let Some(rect) = Rect::from_xywh(sx, sy, sw, sh) {
        let mut paint = Paint::default();
        paint.set_color(to_skia_color(color));
        paint.anti_alias = false;
        pixmap.fill_rect(rect, &paint, Transform::identity(), None);
    }
}

pub(in crate::renderer) fn draw_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Rgba) {
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        fill_path(pixmap, &path, color);
    }
}

/// Top-lit circular alert badge matching `badgeStyle()` in `zickrian/isle/src/peek.js`.
#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn draw_top_lit_badge(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    color: Rgba,
    tinted: bool,
    alpha: f32,
    scale: f32,
) {
    let (top_a, bot_a) = if tinted { (0.34, 0.16) } else { (0.16, 0.08) };
    let Some(path) = PathBuilder::from_circle(cx * scale, cy * scale, radius * scale) else {
        return;
    };
    let Some(shader) = LinearGradient::new(
        Point::from_xy(cx * scale, (cy - radius) * scale),
        Point::from_xy(cx * scale, (cy + radius) * scale),
        vec![
            GradientStop::new(0.0, to_skia_color(color.with_alpha(top_a * alpha))),
            GradientStop::new(1.0, to_skia_color(color.with_alpha(bot_a * alpha))),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    draw_top_highlight_rim(
        pixmap,
        (cx - radius) * scale,
        (cy - radius) * scale,
        (radius * 2.0) * scale,
        (radius * 2.0) * scale,
        radius * scale,
        alpha,
        scale,
    );
}

/// Exact zickrian/isle frosted pill button (`.isle-start-pill`, `.isle-button-round`, `.isle-pill-small`).
#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn draw_frosted_button(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    hovered: bool,
    theme: &ResolvedTheme,
    alpha: f32,
    scale: f32,
) {
    let r = h * 0.5;
    let bg = if hovered {
        theme.glass_button_hover
    } else {
        theme.glass_button
    };
    if let Some(p) = rounded_rect_path(x * scale, y * scale, w * scale, h * scale, r * scale) {
        fill_path(pixmap, &p, bg.with_alpha((bg.a as f32 / 255.0) * alpha));
    }
    if theme.translucent {
        draw_top_highlight_rim(
            pixmap,
            x * scale,
            y * scale,
            w * scale,
            h * scale,
            r * scale,
            alpha,
            scale,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn draw_isle_level_bar(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    ratio: f32,
    fill_color: Rgba,
    alpha: f32,
    scale: f32,
) {
    let r = h * 0.5;
    if let Some(track) = rounded_rect_path(x * scale, y * scale, w * scale, h * scale, r * scale) {
        fill_path(
            pixmap,
            &track,
            Rgba::rgb(255, 255, 255).with_alpha(0.22 * alpha),
        );
    }
    let fw = (w * ratio.clamp(0.0, 1.0)).max(0.0);
    if fw >= 2.0
        && let Some(fill) =
            rounded_rect_path(x * scale, y * scale, fw * scale, h * scale, r * scale)
    {
        fill_path(pixmap, &fill, fill_color.with_alpha(0.96 * alpha));
    }
}

pub(in crate::renderer) fn append_rounded_rect(
    pb: &mut PathBuilder,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) {
    let r = r.clamp(0.0, (w * 0.5).min(h * 0.5));
    let k = 0.552_284_8 * r;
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
}

pub(in crate::renderer) fn rounded_rect_path(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut pb = PathBuilder::new();
    append_rounded_rect(&mut pb, x, y, w, h, r);
    pb.finish()
}

pub(in crate::renderer) fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Draws a silky sinusoidal breathing orb (outer soft halo + mid bloom + bright core).
/// Rests as a calm static dot when `amp` is 0 (settled orb or reduced motion).
#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn draw_breathing_dot(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    core_r: f32,
    color: Rgba,
    anim_time: f32,
    period_secs: f32,
    alpha: f32,
    scale: f32,
    amp: f32,
) {
    // `amp` blends between the calm static glow (0) and the full breath (1).
    let breath = if amp <= 0.0 || period_secs <= 0.0 {
        0.55
    } else {
        let wave = 0.5 - 0.5 * (anim_time * TAU / period_secs).cos();
        0.55 + (wave - 0.55) * amp.min(1.0)
    };

    // Soft expanding outer halo
    let outer_r = core_r * (1.55 + 0.95 * breath);
    let outer_a = (0.07 + 0.23 * breath) * alpha;
    draw_circle(
        pixmap,
        cx * scale,
        cy * scale,
        outer_r * scale,
        color.with_alpha(outer_a),
    );

    // Mid bloom ring
    let mid_r = core_r * (1.22 + 0.30 * breath);
    let mid_a = (0.18 + 0.24 * breath) * alpha;
    draw_circle(
        pixmap,
        cx * scale,
        cy * scale,
        mid_r * scale,
        color.with_alpha(mid_a),
    );

    // Crisp luminous core
    let inner_r = core_r * (0.90 + 0.14 * breath);
    let inner_a = (0.76 + 0.24 * breath) * alpha;
    draw_circle(
        pixmap,
        cx * scale,
        cy * scale,
        inner_r * scale,
        color.with_alpha(inner_a),
    );
}
