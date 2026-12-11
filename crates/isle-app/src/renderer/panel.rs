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
/// staircase always hides under the anti-aliased edge of the fill.
pub fn panel_blur_shapes(shapes: &[PillRect]) -> Vec<PillRect> {
    let inset = |p: PillRect| PillRect {
        x: p.x + 1.0,
        y: p.y + 1.0,
        width: (p.width - 2.0).max(0.0),
        height: (p.height - 2.0).max(0.0),
        radius: (p.radius - 1.0).max(0.0),
    };
    let mut out: Vec<PillRect> = shapes.iter().map(|&p| inset(p)).collect();
    for br in bridges(shapes) {
        let cy = (br.a.y + br.a.height * 0.5 + br.b.y + br.b.height * 0.5) * 0.5;
        out.push(inset(PillRect {
            x: br.x0,
            y: cy - br.neck,
            width: br.x1 - br.x0,
            height: br.neck * 2.0,
            radius: 0.0,
        }));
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
        // One path, filled once: overlapping capsules and necks never double the glass.
        let mut pb = PathBuilder::new();
        for s in shapes {
            append_rounded_rect(
                &mut pb,
                s.x * scale,
                s.y * scale,
                s.width * scale,
                s.height * scale,
                s.radius * scale,
            );
        }
        for br in bridges(shapes) {
            // Concave top and bottom edges: quadratic curves whose middle sits `neck` from
            // the centre line (control point = 2·mid − ends/2).
            let (ta, tb) = (br.a.y, br.b.y);
            let (ba, bb) = (br.a.y + br.a.height, br.b.y + br.b.height);
            let cy = (ta + ba + tb + bb) * 0.25;
            let xm = (br.x0 + br.x1) * 0.5;
            pb.move_to(br.x0 * scale, ta * scale);
            pb.quad_to(
                xm * scale,
                (2.0 * (cy - br.neck) - (ta + tb) * 0.5) * scale,
                br.x1 * scale,
                tb * scale,
            );
            pb.line_to(br.x1 * scale, bb * scale);
            pb.quad_to(
                xm * scale,
                (2.0 * (cy + br.neck) - (ba + bb) * 0.5) * scale,
                br.x0 * scale,
                ba * scale,
            );
            pb.close();
        }
        if let Some(p) = pb.finish() {
            fill_path(&mut pixmap, &p, theme.surface);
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
}
