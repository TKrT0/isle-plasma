//! Panel mode: the strip the pills melt into when a window reaches the top of the screen.
//! Each pill's glass stretches toward its stretch of the bar; when done it is one bar.

use super::*;

/// Shapes of the panel at melt progress `t` (0 pills … 1 bar), from the pills' rects in
/// the panel surface's coordinates (left to right; missing pills are skipped).
pub fn panel_shapes(pills: &[PillRect], bar_w: f32, bar_h: f32, t: f32) -> Vec<PillRect> {
    let bar = PillRect {
        x: 0.0,
        y: 0.0,
        width: bar_w,
        height: bar_h,
        radius: 0.0,
    };
    if t >= 0.999 || pills.is_empty() {
        return if t <= 0.001 { Vec::new() } else { vec![bar] };
    }
    if t <= 0.001 {
        return Vec::new();
    }
    let mut sorted: Vec<PillRect> = pills.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));
    let n = sorted.len();
    (0..n)
        .map(|i| {
            let p = sorted[i];
            let left = if i == 0 {
                0.0
            } else {
                let prev = sorted[i - 1];
                (prev.x + prev.width + p.x) * 0.5
            };
            let right = if i + 1 == n {
                bar_w
            } else {
                let next = sorted[i + 1];
                (p.x + p.width + next.x) * 0.5
            };
            // Stretch as capsules (round ends) until neighbours touch at 80%, like two drops
            // fusing; then flatten into the bar over the last stretch.
            let reach = (t / 0.8).min(1.0);
            let lerp = |a: f32, b: f32| a + (b - a) * reach;
            let height = lerp(p.height, bar_h);
            let flat = smoothstep((t - 0.8) / 0.2);
            PillRect {
                x: lerp(p.x, left),
                y: lerp(p.y, 0.0),
                width: lerp(p.width, right - left),
                height,
                radius: height * 0.5 * (1.0 - flat),
            }
        })
        .collect()
}

/// How close (px) two capsules get before a neck starts pulling them together.
const BRIDGE_REACH: f32 = 70.0;

/// A gooey neck between two neighbouring capsules about to fuse: it runs between their
/// cap centres, `neck` is its half-thickness at the middle (0 far apart … full when they
/// touch), so they join without a V-shaped notch.
struct Bridge {
    x0: f32,
    x1: f32,
    a: PillRect,
    b: PillRect,
    neck: f32,
}

impl Bridge {
    fn mid_y(&self) -> f32 {
        (self.a.y * 2.0 + self.a.height + self.b.y * 2.0 + self.b.height) * 0.25
    }
    /// Control points of the concave top / bottom quadratics: their middle sits `neck`
    /// from the centre line (control = 2·mid − ends/2).
    fn top_ctrl(&self) -> f32 {
        2.0 * (self.mid_y() - self.neck) - (self.a.y + self.b.y) * 0.5
    }
    fn bottom_ctrl(&self) -> f32 {
        2.0 * (self.mid_y() + self.neck)
            - (self.a.y + self.a.height + self.b.y + self.b.height) * 0.5
    }
    fn quad(a: f32, c: f32, b: f32, u: f32) -> f32 {
        (1.0 - u) * (1.0 - u) * a + 2.0 * u * (1.0 - u) * c + u * u * b
    }
    fn top(&self, u: f32) -> f32 {
        Self::quad(self.a.y, self.top_ctrl(), self.b.y, u)
    }
    fn bottom(&self, u: f32) -> f32 {
        Self::quad(
            self.a.y + self.a.height,
            self.bottom_ctrl(),
            self.b.y + self.b.height,
            u,
        )
    }
}

fn bridges(shapes: &[PillRect]) -> Vec<Bridge> {
    shapes
        .windows(2)
        .filter_map(|w| {
            let (a, b) = (w[0], w[1]);
            if a.radius <= 1.0 || b.radius <= 1.0 {
                return None;
            }
            let gap = b.x - (a.x + a.width);
            let k = smoothstep(1.0 - gap / BRIDGE_REACH);
            (k > 0.01).then(|| Bridge {
                x0: a.x + a.width - a.radius,
                x1: b.x + b.radius,
                a,
                b,
                neck: a.height.min(b.height) * 0.5 * k,
            })
        })
        .collect()
}

/// Blur region for the panel: the shapes and necks, inset 1 px so the region's pixel
/// staircase hides under the anti-aliased edge of the fill. Edges where neighbours touch
/// are not inset (that would open a seam), and a neck is covered by thin slices following
/// its curved edges.
pub fn panel_blur_shapes(shapes: &[PillRect]) -> Vec<PillRect> {
    let n = shapes.len();
    let touches = |i: usize| i + 1 < n && shapes[i + 1].x - (shapes[i].x + shapes[i].width) <= 0.5;
    let mut out: Vec<PillRect> = (0..n)
        .map(|i| {
            let p = shapes[i];
            // A flat bar has no staircase to hide: inset it and its 1 px rim shows the
            // desktop unblurred, as if the panel stood off the screen's edges.
            let inset = if p.radius > 0.0 { 1.0 } else { 0.0 };
            let l = if i > 0 && touches(i - 1) { 0.0 } else { inset };
            let r = if touches(i) { 0.0 } else { inset };
            PillRect {
                x: p.x + l,
                y: p.y + inset,
                width: (p.width - l - r).max(0.0),
                height: (p.height - 2.0 * inset).max(0.0),
                radius: (p.radius - 1.0).max(0.0),
            }
        })
        .collect();
    const SLICES: usize = 12;
    for br in bridges(shapes) {
        for k in 0..SLICES {
            let (u0, u1) = (k as f32 / SLICES as f32, (k + 1) as f32 / SLICES as f32);
            let top = br.top(u0).max(br.top(u1)) + 1.0;
            let bot = br.bottom(u0).min(br.bottom(u1)) - 1.0;
            if bot > top {
                let x = br.x0 + (br.x1 - br.x0) * u0;
                out.push(PillRect {
                    x,
                    y: top,
                    width: (br.x1 - br.x0) / SLICES as f32 + 0.5,
                    height: bot - top,
                    radius: 0.0,
                });
            }
        }
    }
    out
}

impl Renderer {
    /// Draws the panel; the whole canvas is damaged (it only redraws while melting).
    pub fn render_panel(
        &mut self,
        shapes: &[PillRect],
        theme: &ResolvedTheme,
        dst_argb8888: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        scale: f32,
    ) -> Option<PixelRect> {
        let Some(mut pixmap) = self.panel_frame.begin(buf_w, buf_h) else {
            dst_argb8888.fill(0);
            return None;
        };
        // Painted opaque on a layer, then laid down once with the glass's alpha, so
        // overlapping capsules and necks never double it (or cancel out).
        if let Some(mut layer) = Pixmap::new(buf_w, buf_h) {
            let solid = Rgba {
                a: 255,
                ..theme.surface
            };
            for (i, s) in shapes.iter().enumerate() {
                // Reach 1 px into a touching neighbour: two anti-aliased edges meeting
                // mid-pixel would leave a faint seam (overlap is harmless on this layer).
                let overlap = shapes
                    .get(i + 1)
                    .is_some_and(|n| n.x - (s.x + s.width) <= 0.5);
                if let Some(p) = rounded_rect_path(
                    s.x * scale,
                    s.y * scale,
                    (s.width + if overlap { 1.0 } else { 0.0 }) * scale,
                    s.height * scale,
                    s.radius * scale,
                ) {
                    fill_path(&mut layer, &p, solid);
                }
            }
            for br in bridges(shapes) {
                let xm = (br.x0 + br.x1) * 0.5;
                let (ta, tb) = (br.a.y, br.b.y);
                let (ba, bb) = (br.a.y + br.a.height, br.b.y + br.b.height);
                let mut pb = PathBuilder::new();
                pb.move_to(br.x0 * scale, ta * scale);
                pb.quad_to(xm * scale, br.top_ctrl() * scale, br.x1 * scale, tb * scale);
                pb.line_to(br.x1 * scale, bb * scale);
                pb.quad_to(
                    xm * scale,
                    br.bottom_ctrl() * scale,
                    br.x0 * scale,
                    ba * scale,
                );
                pb.close();
                if let Some(p) = pb.finish() {
                    fill_path(&mut layer, &p, solid);
                }
            }
            pixmap.draw_pixmap(
                0,
                0,
                layer.as_ref(),
                &tiny_skia::PixmapPaint {
                    opacity: theme.surface.a as f32 / 255.0,
                    ..Default::default()
                },
                Transform::identity(),
                None,
            );
        }
        // A hairline along the bottom once it is a bar, so it reads against light windows.
        if let [bar] = shapes
            && bar.radius == 0.0
            && let Some(p) = rounded_rect_path(
                0.0,
                (bar.height * scale - scale).max(0.0),
                bar.width * scale,
                scale,
                0.0,
            )
        {
            fill_path(&mut pixmap, &p, theme.edge_bottom);
        }
        let all = Some(PixelRect {
            x0: 0,
            y0: 0,
            x1: buf_w,
            y1: buf_h,
        });
        self.panel_frame.finish(pixmap, dst_argb8888, buf_w, all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pill(x: f32, w: f32) -> PillRect {
        PillRect {
            x,
            y: 3.0,
            width: w,
            height: 28.0,
            radius: 14.0,
        }
    }

    #[test]
    fn pills_stretch_to_meet_and_end_as_one_bar() {
        let pills = [pill(10.0, 100.0), pill(600.0, 160.0), pill(1100.0, 250.0)];
        assert!(panel_shapes(&pills, 1366.0, 34.0, 0.0).is_empty());
        let half = panel_shapes(&pills, 1366.0, 34.0, 0.5);
        assert_eq!(half.len(), 3);
        // Neighbours never overlap mid-way.
        for w in half.windows(2) {
            assert!(w[0].x + w[0].width <= w[1].x + 0.01);
        }
        let done = panel_shapes(&pills, 1366.0, 34.0, 1.0);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].width, 1366.0);
        assert_eq!(done[0].radius, 0.0);
        // Segments' targets tile the bar exactly.
        let almost = panel_shapes(&pills, 1366.0, 34.0, 0.998);
        let total: f32 = almost.iter().map(|s| s.width).sum();
        assert!((total - 1366.0).abs() < 4.0);
    }

    #[test]
    fn finished_bar_blurs_edge_to_edge() {
        let bar = panel_shapes(&[pill(10.0, 100.0)], 1366.0, 34.0, 1.0);
        assert_eq!(panel_blur_shapes(&bar), bar);
    }
}
