/// Damped harmonic oscillator for fluid Dynamic Island morph transitions.
#[derive(Debug, Clone, Copy)]
pub struct Spring1D {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring1D {
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
            stiffness,
            damping,
        }
    }

    /// Exact zickrian/isle size spring (`spring.js` ISLAND: stiffness 155, damping 18 -> ~3.5% organic overshoot).
    pub fn island(initial: f32) -> Self {
        Self::new(initial, 155.0, 18.0)
    }

    /// Exact zickrian/isle corner radius spring (`spring.js` GENTLE: stiffness 155, damping 25 -> no overshoot).
    pub fn gentle(initial: f32) -> Self {
        Self::new(initial, 155.0, 25.0)
    }

    pub fn set_target(&mut self, target: f32, reduced_motion: bool) {
        self.target = target;
        if reduced_motion {
            self.value = target;
            self.velocity = 0.0;
        }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Advances the spring by `dt_secs`, using fixed sub-steps so it stays stable at any refresh rate.
    pub fn step(&mut self, dt_secs: f32, reduced_motion: bool) -> bool {
        if reduced_motion {
            let moved = (self.value - self.target).abs() > 0.001;
            self.value = self.target;
            self.velocity = 0.0;
            return moved;
        }

        let mut remaining = dt_secs.clamp(0.0, 0.25);
        const MAX_SUBSTEP: f32 = 1.0 / 240.0;

        while remaining > 0.0 {
            let h = remaining.min(MAX_SUBSTEP);
            let force = (self.target - self.value) * self.stiffness;
            let damping_force = self.velocity * self.damping;
            let accel = force - damping_force;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            remaining -= h;
        }

        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }

    pub fn is_settled(&self) -> bool {
        (self.target - self.value).abs() < 0.25 && self.velocity.abs() < 2.0
    }
}

/// Shared cubic-bezier curves matching `PunchiMotion.js`.
#[derive(Debug, Clone, Copy)]
pub struct CubicBezier {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl CubicBezier {
    /// `cubic-bezier(0.23, 1, 0.32, 1)`: appearing, arriving, responding to input.
    pub const ENTER: Self = Self {
        x1: 0.23,
        y1: 1.0,
        x2: 0.32,
        y2: 1.0,
    };
    /// `cubic-bezier(0.215, 0.61, 0.355, 1)`: closing on shorter duration.
    pub const EXIT: Self = Self {
        x1: 0.215,
        y1: 0.61,
        x2: 0.355,
        y2: 1.0,
    };
    /// `cubic-bezier(0.77, 0, 0.175, 1)`: movement between equivalent states.
    pub const MOVE: Self = Self {
        x1: 0.77,
        y1: 0.0,
        x2: 0.175,
        y2: 1.0,
    };
    /// `cubic-bezier(0.32, 0.72, 0, 1)`: drawer-like travel.
    pub const DRAWER: Self = Self {
        x1: 0.32,
        y1: 0.72,
        x2: 0.0,
        y2: 1.0,
    };

    pub fn eval(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        // Newton-Raphson to solve B_x(t) = x
        let mut t = x;
        for _ in 0..6 {
            let bx = sample_curve(t, self.x1, self.x2) - x;
            let dx = sample_derivative(t, self.x1, self.x2);
            if dx.abs() < 1e-5 {
                break;
            }
            t = (t - bx / dx).clamp(0.0, 1.0);
        }
        sample_curve(t, self.y1, self.y2).clamp(0.0, 1.0)
    }
}

fn sample_curve(t: f32, p1: f32, p2: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
}

fn sample_derivative(t: f32, p1: f32, p2: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * p1 + 6.0 * u * t * (p2 - p1) + 3.0 * t * t * (1.0 - p2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_smoothly_to_target() {
        let mut s = Spring1D::island(140.0);
        s.set_target(420.0, false);
        for _ in 0..120 {
            s.step(1.0 / 60.0, false);
        }
        assert!(s.is_settled());
        assert!((s.value - 420.0).abs() < 0.1);
    }

    #[test]
    fn bezier_endpoints_are_exact() {
        assert!((CubicBezier::ENTER.eval(0.0) - 0.0).abs() < 1e-4);
        assert!((CubicBezier::ENTER.eval(1.0) - 1.0).abs() < 1e-4);
        assert!(CubicBezier::ENTER.eval(0.5) > 0.75);
    }
}
