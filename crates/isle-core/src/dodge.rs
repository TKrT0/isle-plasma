//! Window dodging: a pill that a window covers tucks into a thin line at the top edge, and
//! peeks back out when the pointer rests on it. Pure logic; the app reports coverage and
//! hover, and draws from `amount()`.

use crate::motion::Spring1D;
use std::time::{Duration, Instant};

/// Height of the tucked line, in logical px.
pub const SLIVER_H: f32 = 5.0;
/// Width of the tucked line (narrower pills keep their own width).
pub const SLIVER_W: f32 = 64.0;
/// The pointer has to rest on the line this long before the pill comes out, so passing on
/// the way to a browser tab doesn't pop it.
pub const PEEK_DWELL: Duration = Duration::from_millis(150);
/// After the pointer leaves a peeking pill, it tucks back in after this long.
pub const PEEK_LINGER: Duration = Duration::from_millis(400);

#[derive(Debug, Clone)]
pub struct Dodge {
    /// A window overlaps the pill.
    pub covered: bool,
    hovered: bool,
    hover_since: Option<Instant>,
    left_at: Option<Instant>,
    peek: bool,
    /// Tuck progress, 0 (shown) → 100 (a line). The island drives its own springs instead.
    pub tuck: Spring1D,
}

impl Default for Dodge {
    fn default() -> Self {
        Self {
            covered: false,
            hovered: false,
            hover_since: None,
            left_at: None,
            peek: false,
            // A small elastic settle, like Punchi Dock's reveal.
            tuck: Spring1D::new(0.0, 260.0, 26.0),
        }
    }
}

impl Dodge {
    pub fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if hovered == self.hovered {
            return;
        }
        self.hovered = hovered;
        if hovered {
            self.left_at = None;
            if !self.peek {
                self.hover_since = Some(now);
            }
        } else {
            self.hover_since = None;
            if self.peek {
                self.left_at = Some(now);
            }
        }
    }

    /// Whether the pill should be a line now. `hold` keeps it out (a menu or alert showing).
    pub fn wants_tuck(&self, enabled: bool, hold: bool) -> bool {
        enabled && self.covered && !self.peek && !hold
    }

    /// Runs the dwell/linger timers and the spring. Returns true while something changes.
    pub fn tick(
        &mut self,
        now: Instant,
        dt: f32,
        enabled: bool,
        hold: bool,
        reduced: bool,
    ) -> bool {
        let before = self.wants_tuck(enabled, hold);
        if self.hover_since.is_some_and(|t| now >= t + PEEK_DWELL) {
            self.hover_since = None;
            self.peek = true;
        }
        if self.left_at.is_some_and(|t| now >= t + PEEK_LINGER) {
            self.left_at = None;
            self.peek = false;
        }
        if !self.covered {
            self.peek = false;
        }
        let want = self.wants_tuck(enabled, hold);
        let target = if want { 100.0 } else { 0.0 };
        if self.tuck.target != target {
            self.tuck.set_target(target, reduced);
        }
        let moving = self.tuck.step(dt, reduced);
        moving || before != want
    }

    /// Next instant a timer fires, so the event loop can wake for it.
    pub fn deadline(&self) -> Option<Instant> {
        match (self.hover_since, self.left_at) {
            (Some(h), _) => Some(h + PEEK_DWELL),
            (None, Some(l)) => Some(l + PEEK_LINGER),
            (None, None) => None,
        }
    }

    /// 0.0 shown … 1.0 tucked (may overshoot slightly while settling).
    pub fn amount(&self) -> f32 {
        self.tuck.value / 100.0
    }

    pub fn is_animating(&self) -> bool {
        !self.tuck.is_settled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(d: &mut Dodge, from: Instant, ms: u64) -> Instant {
        let mut now = from;
        for _ in 0..ms / 10 {
            now += Duration::from_millis(10);
            d.tick(now, 0.01, true, false, false);
        }
        now
    }

    #[test]
    fn tucks_when_covered_and_peeks_after_dwell() {
        let t0 = Instant::now();
        let mut d = Dodge {
            covered: true,
            ..Dodge::default()
        };
        let now = run(&mut d, t0, 600);
        assert!(d.amount() > 0.99, "tucked: {}", d.amount());

        // A quick pass doesn't peek.
        d.set_hovered(true, now);
        let now = run(&mut d, now, 100);
        d.set_hovered(false, now);
        let now = run(&mut d, now, 300);
        assert!(d.amount() > 0.99);

        // Resting on it does; leaving tucks it back after the linger.
        d.set_hovered(true, now);
        let now = run(&mut d, now, 600);
        assert!(d.amount() < 0.01, "peeking: {}", d.amount());
        d.set_hovered(false, now);
        let now = run(&mut d, now, 300);
        assert!(d.amount() < 0.01, "still out during linger");
        run(&mut d, now, 700);
        assert!(d.amount() > 0.99);
    }

    #[test]
    fn hold_and_uncovered_keep_it_out() {
        let t0 = Instant::now();
        let mut d = Dodge {
            covered: true,
            ..Dodge::default()
        };
        let mut now = t0;
        for _ in 0..60 {
            now += Duration::from_millis(10);
            d.tick(now, 0.01, true, true, false);
        }
        assert!(d.amount() < 0.01);
        d.covered = false;
        run(&mut d, now, 600);
        assert!(d.amount() < 0.01);
    }
}
