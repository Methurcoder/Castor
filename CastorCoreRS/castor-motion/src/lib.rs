//! Motion physics shared by macOS and Windows.
//!
//! Ports of `SpringDamper` / `SpringDamper2` (ArilsCore/Math/SpringDamper.swift)
//! and the oscillator integration of `SwaySimulator` (ArilsMotion/Physics).
//! Every expression keeps Swift's evaluation order and `min`/`max` semantics,
//! so both backends produce identical floats.

pub mod controller;
pub mod core;
pub mod lipsync;

/// Swift's `Float.pi`, which is rounded toward zero (0x40490FDA), one ulp
/// below Rust's correctly rounded `std::f32::consts::PI`.
pub const SWIFT_PI: f32 = f32::from_bits(0x4049_0FDA);
use SWIFT_PI as PI;

/// Largest integration step shared by the spring and the sway oscillator.
const MAX_STEP: f32 = 1.0 / 60.0;

/// Swift's `min(x, y)`: `y < x ? y : x`.
#[inline(always)]
fn smin(x: f32, y: f32) -> f32 {
    if y < x { y } else { x }
}

/// Swift's `max(x, y)`: `y >= x ? y : x`.
#[inline(always)]
fn smax(x: f32, y: f32) -> f32 {
    if y >= x { y } else { x }
}

/// Damped harmonic spring (semi-implicit Euler, 1/60 s substeps).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub frequency: f32,
    pub damping_ratio: f32,
}

impl Spring {
    /// `SpringDamper.step(toward:deltaTime:)`.
    pub fn step(&mut self, target: f32, delta_time: f32) -> f32 {
        if !(delta_time > 0.0) {
            return self.value;
        }
        let omega = 2.0 * PI * smax(0.0001, self.frequency);
        let mut remaining = smin(delta_time, 1.0);
        while remaining > 0.0 {
            let dt = smin(remaining, MAX_STEP);
            remaining -= dt;
            let acceleration = -omega * omega * (self.value - target) - 2.0 * self.damping_ratio * omega * self.velocity;
            self.velocity += acceleration * dt;
            self.value += self.velocity * dt;
        }
        self.value
    }
}

/// `SpringDamper2.step(toward:deltaTime:)`: the same spring on two axes.
pub fn spring2_step(
    value: &mut [f32; 2],
    velocity: &mut [f32; 2],
    frequency: f32,
    damping_ratio: f32,
    target: [f32; 2],
    delta_time: f32,
) {
    if !(delta_time > 0.0) {
        return;
    }
    let omega = 2.0 * PI * smax(0.0001, frequency);
    let mut remaining = smin(delta_time, 1.0);
    while remaining > 0.0 {
        let dt = smin(remaining, MAX_STEP);
        remaining -= dt;
        // Swift evaluates the scalar products first, then scales the vectors.
        let k = -omega * omega;
        let c = 2.0 * damping_ratio * omega;
        for axis in 0..2 {
            let acceleration = k * (value[axis] - target[axis]) - c * velocity[axis];
            velocity[axis] += acceleration * dt;
            value[axis] += velocity[axis] * dt;
        }
    }
}

/// One `SwaySimulator` channel step: integrates the driven oscillator over
/// `delta_time` (capped at 0.5 s) and applies the safety clamps.
pub fn sway_step(
    position: &mut f32,
    velocity: &mut f32,
    frequency: f32,
    damping_ratio: f32,
    drive: f32,
    delta_time: f32,
) {
    let omega = 2.0 * PI * frequency;
    let mut remaining = smin(delta_time, 0.5);
    while remaining > 0.0 {
        let dt = smin(remaining, MAX_STEP);
        remaining -= dt;
        let acceleration = -omega * omega * *position - 2.0 * damping_ratio * omega * *velocity + drive * omega * omega;
        *velocity += acceleration * dt;
        *position += *velocity * dt;
    }
    // Interpolation.clamp: min(max(value, lower), upper).
    *velocity = smin(smax(*velocity, -25.0), 25.0);
    *position = smin(smax(*position, -1.0), 1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_swifts_pi() {
        assert_eq!(PI.to_bits(), 0x4049_0FDA);
        assert_eq!(std::f32::consts::PI.to_bits(), 0x4049_0FDB);
    }

    #[test]
    fn spring_settles_on_its_target() {
        let mut s = Spring { value: 0.0, velocity: 0.0, frequency: 2.0, damping_ratio: 1.0 };
        for _ in 0..600 {
            s.step(1.0, 1.0 / 60.0);
        }
        assert!((s.value - 1.0).abs() < 1e-4);
        assert_eq!(s.step(5.0, 0.0), s.value);
    }

    #[test]
    fn long_frames_are_split_and_capped() {
        let mut a = Spring { value: 0.0, velocity: 0.0, frequency: 3.0, damping_ratio: 0.4 };
        let mut b = a;
        a.step(1.0, 5.0); // capped at 1 s
        b.step(1.0, 1.0);
        assert_eq!(a, b);
    }

    #[test]
    fn sway_stays_bounded() {
        let (mut p, mut v) = (0.0f32, 0.0f32);
        for _ in 0..1000 {
            sway_step(&mut p, &mut v, 1.7, 0.0, 50.0, 0.5);
        }
        assert!((-1.0..=1.0).contains(&p));
        assert!((-25.0..=25.0).contains(&v));
    }

    #[test]
    fn spring2_matches_two_springs() {
        let (mut value, mut velocity) = ([0.2f32, -0.4], [0.0f32, 0.1]);
        let mut x = Spring { value: 0.2, velocity: 0.0, frequency: 1.3, damping_ratio: 0.7 };
        let mut y = Spring { value: -0.4, velocity: 0.1, frequency: 1.3, damping_ratio: 0.7 };
        for i in 0..50 {
            let dt = 0.01 + i as f32 * 0.003;
            spring2_step(&mut value, &mut velocity, 1.3, 0.7, [0.9, 0.3], dt);
            x.step(0.9, dt);
            y.step(0.3, dt);
        }
        assert_eq!(value, [x.value, y.value]);
    }

    #[test]
    fn values_are_additive_and_append_unregistered_parameters() {
        use crate::core::Values;
        let mut values = Values::new(vec![Some((-30.0, 30.0, 0.0))]);
        values.add(0, 40.0);
        values.set(0, 5.0);
        assert_eq!(values.resolved(), vec![Some(30.0)]);
        let extra = values.add_parameter(None);
        assert_eq!(extra, 1);
        assert_eq!(values.resolved()[1], None);
        values.set(extra, 0.25);
        values.add(extra, 0.5);
        assert_eq!(values.resolved()[1], Some(0.75));
        values.clear();
        assert_eq!(values.resolved(), vec![Some(0.0), None]);
        let delta = values.add_parameter(None);
        values.add(delta, 2.0);
        assert_eq!(values.resolved()[delta], Some(2.0));
    }
}
