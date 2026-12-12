//! Taskbar glide trajectory calculation and cursor zone classification.
//!
//! Coordinates use position `0.0` for fully shown and `1.0` for fully hidden.
//! Velocity is expressed in taskbar-heights per millisecond.

/// A point along the taskbar glide trajectory.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sample {
    pub position: f64,
    pub velocity: f64,
}

/// A two-phase smooth trajectory: optional constant-deceleration brake phase
/// (when reversing direction mid-flight) followed by a cubic Bézier travel phase
/// matching Windows Composition's `CubicBezierEasingFunction`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Motion {
    pub start: Sample,
    pub turn: f64,
    pub target: f64,
    pub brake_ms: f64,
    pub travel_ms: f64,
    pub slope: f64,
}

impl Motion {
    /// Plans a smooth trajectory from `from` (current position & velocity) to `target`
    /// (`0.0` = shown, `1.0` = hidden), scaled to `full_ms` for a full-height glide.
    pub fn to(from: Sample, target: f64, full_ms: f64) -> Self {
        let mut brake = 0.0;
        let mut turn = from.position;
        if (target - turn) * from.velocity < 0.0 {
            // Decelerate uniformly to zero velocity before reversing, staying within [0, 1].
            let room = if from.velocity > 0.0 {
                1.0 - turn
            } else {
                turn
            };
            brake = 22.0_f64.min(1.8 * room / from.velocity.abs());
            turn += 0.5 * brake * from.velocity;
        }
        let distance = target - turn;
        let mut time = full_ms * distance.abs().sqrt();
        let mut slope = 0.0;
        if brake == 0.0 && distance * from.velocity > 0.0 {
            time = time.min(3.0 * distance / from.velocity);
            slope = time * from.velocity / distance;
        }
        Self {
            start: from,
            turn,
            target,
            brake_ms: brake,
            travel_ms: time,
            slope,
        }
    }

    /// Total duration of the trajectory in milliseconds.
    #[inline]
    pub fn duration(&self) -> f64 {
        self.brake_ms + self.travel_ms
    }

    /// Evaluates position and velocity at `ms` milliseconds after motion start.
    pub fn at(&self, ms: f64) -> Sample {
        let total = self.duration();
        if ms >= total {
            return Sample {
                position: self.target,
                velocity: 0.0,
            };
        }
        if ms <= 0.0 {
            return self.start;
        }
        if ms < self.brake_ms {
            let t = ms / self.brake_ms;
            return Sample {
                position: self.start.position + self.start.velocity * ms * (1.0 - t / 2.0),
                velocity: self.start.velocity * (1.0 - t),
            };
        }
        // Matches Composition's cubic Bézier control points (1/3, slope/3) and (2/3, 1).
        let t = (ms - self.brake_ms) / self.travel_ms;
        let one_minus_t = 1.0 - t;
        let p = t * t * (3.0 - 2.0 * t) + self.slope * t * one_minus_t * one_minus_t;
        let v = 6.0 * t * one_minus_t + self.slope * one_minus_t * (1.0 - 3.0 * t);
        Sample {
            position: self.turn + (self.target - self.turn) * p,
            velocity: (self.target - self.turn) * v / self.travel_ms,
        }
    }

    /// Returns the Composition cubic Bézier control points for the travel phase.
    #[inline]
    pub fn travel_bezier_controls(&self) -> ([f32; 2], [f32; 2]) {
        ([1.0 / 3.0, (self.slope / 3.0) as f32], [2.0 / 3.0, 1.0])
    }

    /// Returns the Composition cubic Bézier control points for the brake phase.
    #[inline]
    pub const fn brake_bezier_controls() -> ([f32; 2], [f32; 2]) {
        ([1.0 / 3.0, 2.0 / 3.0], [2.0 / 3.0, 1.0])
    }
}

/// Cursor location relative to the primary monitor's bottom taskbar band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Outside,
    Bar,
    Edge,
}

/// Classifies a physical-pixel cursor coordinate `(x, y)` relative to the
/// primary monitor `[left, right) x [bottom - height, bottom)` and trigger `edge`.
pub fn pointer_zone(
    x: i32,
    y: i32,
    left: i32,
    right: i32,
    bottom: i32,
    height: i32,
    edge: i32,
) -> Zone {
    if x < left || x >= right || y >= bottom || y < bottom - height {
        return Zone::Outside;
    }
    if y >= bottom - edge {
        Zone::Edge
    } else {
        Zone::Bar
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_motion(motion: &Motion) {
        let duration = motion.duration();
        assert!(duration.is_finite() && duration >= 0.0);
        for step in 0..=200 {
            let s = motion.at(duration * step as f64 / 200.0);
            assert!(
                s.position >= -1e-10 && s.position <= 1.0 + 1e-10,
                "position out of bounds: {}",
                s.position
            );
            assert!(s.velocity.is_finite());
        }
        if motion.brake_ms > 0.0 {
            let mid = motion.at(motion.brake_ms);
            assert!(mid.velocity.abs() < 1e-9);
            assert!((mid.position - motion.turn).abs() < 1e-9);
        }
        let end = motion.at(duration);
        assert_eq!(end.velocity, 0.0);
        assert_eq!(end.position, motion.target);
    }

    #[test]
    fn pointer_zone_boundaries() {
        assert_eq!(pointer_zone(0, 2152, 0, 3840, 2160, 84, 8), Zone::Edge);
        assert_eq!(pointer_zone(3839, 2159, 0, 3840, 2160, 84, 8), Zone::Edge);
        assert_eq!(pointer_zone(3839, 2151, 0, 3840, 2160, 84, 8), Zone::Bar);
        assert_eq!(pointer_zone(105, 2076, 0, 3840, 2160, 84, 8), Zone::Bar);
        assert_eq!(pointer_zone(105, 2075, 0, 3840, 2160, 84, 8), Zone::Outside);
        assert_eq!(pointer_zone(3840, 2159, 0, 3840, 2160, 84, 8), Zone::Outside);
        assert_eq!(pointer_zone(-1, 2159, 0, 3840, 2160, 84, 8), Zone::Outside);
        assert_eq!(pointer_zone(100, 2160, 0, 3840, 2160, 84, 8), Zone::Outside);
    }

    #[test]
    fn dynamic_edge_pixel_threshold() {
        // Edge = 16: 17th pixel from bottom (y = 2143) is Bar, 16th (y = 2144) is Edge.
        assert_eq!(pointer_zone(640, 2160 - 17, 0, 3840, 2160, 84, 16), Zone::Bar);
        assert_eq!(pointer_zone(640, 2160 - 16, 0, 3840, 2160, 84, 16), Zone::Edge);
        // Restore Edge = 8: 9th pixel (y = 2151) is Bar, 8th (y = 2152) is Edge.
        assert_eq!(pointer_zone(640, 2160 - 9, 0, 3840, 2160, 84, 8), Zone::Bar);
        assert_eq!(pointer_zone(640, 2160 - 8, 0, 3840, 2160, 84, 8), Zone::Edge);
    }

    #[test]
    fn motion_808_reversals_and_3232_second_reversals() {
        let mut reversals = 0usize;
        let mut second_reversals = 0usize;
        for duration in [60.0, 145.0, 165.0, 500.0] {
            for start in [0.0, 1.0] {
                let full = Motion::to(Sample { position: start, velocity: 0.0 }, 1.0 - start, duration);
                assert_eq!(full.duration(), duration);
                check_motion(&full);
                for i in 0..=100 {
                    let interrupted = full.at(i as f64 * duration / 100.0);
                    let reverse = Motion::to(interrupted, start, duration);
                    check_motion(&reverse);
                    assert_eq!(reverse.at(0.0).position, interrupted.position);
                    assert_eq!(reverse.at(0.0).velocity, interrupted.velocity);
                    reversals += 1;
                    for fraction in [0.1, 0.5, 0.9, 1.0] {
                        let again = reverse.at(reverse.brake_ms * fraction);
                        let resume = Motion::to(again, 1.0 - start, duration);
                        check_motion(&resume);
                        assert_eq!(resume.at(0.0).position, again.position);
                        assert_eq!(resume.at(0.0).velocity, again.velocity);
                        second_reversals += 1;
                    }
                }
            }
        }
        assert_eq!(reversals, 808);
        assert_eq!(second_reversals, 3232);
    }
}
