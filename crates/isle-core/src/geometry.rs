use crate::config::{PositionAnchor, PositionConfig};

/// Fixed logical surface canvas so animations never resize Wayland buffers.
/// Fits zickrian/isle's exact 600×216 expanded island plus soft shadow headroom.
pub const CANVAS_WIDTH: u32 = 640;
pub const CANVAS_HEIGHT: u32 = 264;

/// Horizontal margin inside the canvas to keep drop shadows unclipped on left/right edges.
const SIDE_SHADOW_PAD: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectI32 {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

impl PillRect {
    /// Places the pill inside the logical Wayland surface according to `PositionConfig`.
    /// Vertical distance from the screen edge is controlled via `zwlr_layer_surface_v1.set_margin`
    /// so `offset_y = 0` sits flush at the very top (or bottom) of the monitor.
    pub fn positioned(width: f32, height: f32, radius: f32, position: &PositionConfig) -> Self {
        let w = width.clamp(0.0, (CANVAS_WIDTH as f32) - SIDE_SHADOW_PAD * 2.0);
        let h = height.clamp(0.0, (CANVAS_HEIGHT as f32) - 16.0);
        let r = radius.clamp(0.0, w.min(h) * 0.5);

        let x = match position.anchor {
            PositionAnchor::TopLeft | PositionAnchor::BottomLeft => SIDE_SHADOW_PAD,
            PositionAnchor::TopRight | PositionAnchor::BottomRight => {
                (CANVAS_WIDTH as f32) - SIDE_SHADOW_PAD - w
            }
            PositionAnchor::TopCenter | PositionAnchor::BottomCenter => {
                let centered = ((CANVAS_WIDTH as f32) - w) * 0.5;
                (centered + position.offset_x as f32)
                    .clamp(SIDE_SHADOW_PAD, (CANVAS_WIDTH as f32) - SIDE_SHADOW_PAD - w)
            }
        };

        let y = if position.anchor.is_bottom() {
            ((CANVAS_HEIGHT as f32) - h - 4.0).max(0.0)
        } else {
            // Flush at y = 0 inside the surface; layer margin controls exact distance from top bezel.
            0.0
        };

        Self {
            x,
            y,
            width: w,
            height: h,
            radius: r,
        }
    }

    pub fn centered(width: f32, height: f32, radius: f32, edge_margin: i32) -> Self {
        let mut p = Self::positioned(width, height, radius, &PositionConfig::default());
        p.y = edge_margin.max(0) as f32;
        p
    }

    pub fn is_empty(&self) -> bool {
        self.width < 1.0 || self.height < 1.0
    }

    /// Exact rounded-rectangle hit test in surface-local logical coordinates.
    pub fn contains(&self, px: f32, py: f32) -> bool {
        if self.is_empty() {
            return false;
        }
        if px < self.x || px > self.x + self.width || py < self.y || py > self.y + self.height {
            return false;
        }
        let r = self.radius;
        let cx_left = self.x + r;
        let cx_right = self.x + self.width - r;
        let cy_top = self.y + r;
        let cy_bottom = self.y + self.height - r;

        let dx = if px < cx_left {
            cx_left - px
        } else if px > cx_right {
            px - cx_right
        } else {
            0.0
        };
        let dy = if py < cy_top {
            cy_top - py
        } else if py > cy_bottom {
            py - cy_bottom
        } else {
            0.0
        };

        dx * dx + dy * dy <= r * r + 0.25
    }

    /// Approximates the rounded pill as horizontal integer bands for Wayland `wl_region`
    /// (used for `ext_background_effect_v1.set_blur_region` so KWin's blur never leaks square corners).
    pub fn blur_region_rects(&self) -> Vec<RectI32> {
        if self.is_empty() {
            return Vec::new();
        }
        let x0 = self.x.round() as i32;
        let y0 = self.y.round() as i32;
        let w = self.width.round() as i32;
        let h = self.height.round() as i32;
        let r = (self.radius.round() as i32).min(w / 2).min(h / 2);

        if r <= 1 {
            return vec![RectI32 {
                x: x0,
                y: y0,
                width: w,
                height: h,
            }];
        }

        let mut rects = Vec::with_capacity((r as usize) * 2 + 1);
        let rf = r as f32;

        // Top rounded cap (1px scanlines, merged when consecutive widths match).
        for row in 0..r {
            let dy = rf - (row as f32 + 0.5);
            let inset = (rf - (rf * rf - dy * dy).max(0.0).sqrt()).round() as i32;
            let row_w = (w - inset * 2).max(0);
            if row_w > 0 {
                push_or_merge(
                    &mut rects,
                    RectI32 {
                        x: x0 + inset,
                        y: y0 + row,
                        width: row_w,
                        height: 1,
                    },
                );
            }
        }

        // Middle straight body.
        let mid_h = h - r * 2;
        if mid_h > 0 {
            push_or_merge(
                &mut rects,
                RectI32 {
                    x: x0,
                    y: y0 + r,
                    width: w,
                    height: mid_h,
                },
            );
        }

        // Bottom rounded cap.
        for row in 0..r {
            let dy = row as f32 + 0.5;
            let inset = (rf - (rf * rf - dy * dy).max(0.0).sqrt()).round() as i32;
            let row_w = (w - inset * 2).max(0);
            if row_w > 0 {
                push_or_merge(
                    &mut rects,
                    RectI32 {
                        x: x0 + inset,
                        y: y0 + h - r + row,
                        width: row_w,
                        height: 1,
                    },
                );
            }
        }

        rects
    }

    /// Bounding integer rect for `wl_surface.set_input_region` (with optional thin edge reveal strip in autohide).
    pub fn input_rect(&self, autohide_strip: bool, bottom_anchored: bool) -> RectI32 {
        if self.is_empty() {
            if autohide_strip {
                let strip_w = 160;
                return RectI32 {
                    x: (CANVAS_WIDTH as i32 - strip_w) / 2,
                    y: if bottom_anchored {
                        CANVAS_HEIGHT as i32 - 6
                    } else {
                        0
                    },
                    width: strip_w,
                    height: 6,
                };
            }
            return RectI32 {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            };
        }
        RectI32 {
            x: self.x.floor() as i32,
            y: self.y.floor().max(0.0) as i32,
            width: self.width.ceil() as i32,
            height: self.height.ceil() as i32,
        }
    }
}

fn push_or_merge(rects: &mut Vec<RectI32>, next: RectI32) {
    if let Some(last) = rects.last_mut()
        && last.x == next.x
        && last.width == next.width
        && last.y + last.height == next.y
    {
        last.height += next.height;
        return;
    }
    rects.push(next);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_respects_rounded_corners() {
        let pill = PillRect::centered(180.0, 36.0, 18.0, 4);
        assert!(pill.contains(pill.x + 90.0, pill.y + 18.0));
        // Extreme top-left bounding corner lies outside the rounded cap.
        assert!(!pill.contains(pill.x + 1.0, pill.y + 1.0));
        // Just inside the circle arc.
        assert!(pill.contains(pill.x + 18.0, pill.y + 1.0));
    }

    #[test]
    fn blur_scanlines_cover_exact_height() {
        let pill = PillRect::centered(200.0, 36.0, 18.0, 4);
        let rects = pill.blur_region_rects();
        assert!(!rects.is_empty());
        let total_h: i32 = rects.iter().map(|r| r.height).sum();
        assert_eq!(total_h, 36);
        assert!(rects.first().unwrap().width < 200);
        assert!(rects.iter().any(|r| r.width == 200));
    }
}
