//! Port of `SurfacePose.applyPosture` and `SurfaceInteraction`
//! (ArilsPlayer/Model/SurfaceGrip.swift), including the exact
//! `SpringDamper` / `SpringDamper2` integration used at 1/120 s substeps.

use crate::math::{
    length2, length_squared2, pow2, smax, smax_f64, smin, smin_f64, V2, SWIFT_PI,
};
use crate::surface::Response;

const MAX_STEP: f32 = 1.0 / 60.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring1 {
    pub value: f32,
    pub velocity: f32,
    pub frequency: f32,
    pub damping_ratio: f32,
}

impl Spring1 {
    pub fn new(value: f32, frequency: f32, damping_ratio: f32) -> Spring1 {
        Spring1 { value, velocity: 0.0, frequency, damping_ratio }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.velocity = 0.0;
    }

    pub fn step(&mut self, target: f32, delta_time: f32) -> f32 {
        if !(delta_time > 0.0) {
            return self.value;
        }
        let omega = 2.0 * SWIFT_PI * smax(0.0001, self.frequency);
        let mut remaining = smin(delta_time, 1.0);
        while remaining > 0.0 {
            let dt = smin(remaining, MAX_STEP);
            remaining -= dt;
            let acceleration =
                -omega * omega * (self.value - target) - 2.0 * self.damping_ratio * omega * self.velocity;
            self.velocity += acceleration * dt;
            self.value += self.velocity * dt;
        }
        self.value
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring2 {
    pub value: V2,
    pub velocity: V2,
    pub frequency: f32,
    pub damping_ratio: f32,
}

impl Spring2 {
    pub fn new(value: V2, frequency: f32, damping_ratio: f32) -> Spring2 {
        Spring2 { value, velocity: [0.0, 0.0], frequency, damping_ratio }
    }

    pub fn snap(&mut self, value: V2) {
        self.value = value;
        self.velocity = [0.0, 0.0];
    }

    pub fn step(&mut self, target: V2, delta_time: f32) -> V2 {
        if !(delta_time > 0.0) {
            return self.value;
        }
        let omega = 2.0 * SWIFT_PI * smax(0.0001, self.frequency);
        let mut remaining = smin(delta_time, 1.0);
        while remaining > 0.0 {
            let dt = smin(remaining, MAX_STEP);
            remaining -= dt;
            let k = -omega * omega;
            let c = 2.0 * self.damping_ratio * omega;
            for axis in 0..2 {
                let acceleration = k * (self.value[axis] - target[axis]) - c * self.velocity[axis];
                self.velocity[axis] += acceleration * dt;
                self.value[axis] += self.velocity[axis] * dt;
            }
        }
        self.value
    }
}

/// The subset of a `SurfaceGrip` that `SurfaceInteraction` reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionGrip {
    pub response: Response,
    pub separated: bool,
    pub start: V2,
    pub edge: f32,
    pub radius: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PoseChange {
    Keep,
    Set { translation: V2, depth: f32, drape: V2 },
    Clear,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpdateOutcome {
    pub pose: PoseChange,
    pub grip_cleared: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Interaction {
    pub grip: Option<MotionGrip>,
    pub has_held: bool,
    pub hand: V2,
    pub pin: Spring2,
    pub lift: Spring1,
    pub skirt: Spring2,
    pub time: Option<f64>,
}

impl Default for Interaction {
    fn default() -> Self {
        Interaction::new()
    }
}

impl Interaction {
    pub fn new() -> Interaction {
        Interaction {
            grip: None,
            has_held: false,
            hand: [0.0, 0.0],
            pin: Spring2::new([0.0, 0.0], 1.0, 1.0),
            lift: Spring1::new(0.0, 1.0, 1.0),
            skirt: Spring2::new([0.0, 0.0], 2.45, 0.48),
            time: None,
        }
    }

    pub fn begin(&mut self, contact: Option<MotionGrip>) {
        let Some(contact) = contact else {
            self.end();
            return;
        };
        self.pin.snap([0.0, 0.0]);
        self.lift.snap(0.0);
        self.skirt.snap([0.0, 0.0]);
        self.hand = [0.0, 0.0];
        self.grip = Some(contact);
        self.has_held = true;
    }

    pub fn move_to(&mut self, point: V2) {
        let Some(grip) = self.grip else { return };
        if !self.has_held || !point[0].is_finite() || !point[1].is_finite() {
            return;
        }
        let d = [
            (point[0] - grip.start[0]) / grip.radius,
            (point[1] - grip.start[1]) / grip.radius,
        ];
        let length = length2(d);
        if !length.is_finite() {
            return;
        }
        let scale = smax(0.0, smin(2.0, length - 0.012)) / smax(length, 1e-6);
        self.hand = [d[0] * scale, d[1] * scale];
    }

    pub fn end(&mut self) {
        self.has_held = false;
        self.hand = [0.0, 0.0];
    }

    pub fn update(&mut self, now: f64) -> UpdateOutcome {
        let mut outcome = UpdateOutcome { pose: PoseChange::Keep, grip_cleared: false };
        if !now.is_finite() {
            return outcome;
        }
        let delta = match self.time {
            Some(previous) => now - previous,
            None => now - (now - 1.0 / 60.0),
        };
        let dt = smin_f64(0.25, smax_f64(0.0, delta)) as f32;
        self.time = Some(now);
        let Some(grip) = self.grip else { return outcome };
        let edge = grip.edge;
        let uses_patch = grip.response.uses_patch();
        let softness = grip.response.softness();
        let lateral: V2 = if !uses_patch {
            [0.42, 0.36]
        } else if grip.separated || grip.response == Response::Hair {
            [0.20 + 0.26 * edge, 0.18 + 0.20 * edge]
        } else {
            [0.11 + 0.33 * edge, 0.095 + 0.23 * edge]
        };
        let d = [self.hand[0] / lateral[0], self.hand[1] / lateral[1]];
        let stretch = length_squared2(d);
        let follow = (1.0 + stretch * stretch).sqrt().sqrt();
        let target = [softness * self.hand[0] / follow, softness * self.hand[1] / follow];
        let tension = (length2(self.hand) * 2.7).tanh() * softness;
        let depth = if uses_patch { tension * (0.40 - 0.31 * edge) } else { 0.0 };
        let holding = self.has_held;
        self.pin.frequency = if holding { 6.6 } else { 2.9 };
        self.pin.damping_ratio = if holding { 0.92 } else if uses_patch { 0.46 } else { 0.82 };
        self.lift.frequency = if holding { 5.8 } else { 3.6 };
        self.lift.damping_ratio = if holding { 0.9 } else { 0.62 };
        let mut remaining = dt;
        while remaining > 0.0 {
            let h = smin(remaining, 1.0 / 120.0);
            remaining -= h;
            let load = smin(
                1.0,
                2.4 * length2(self.pin.value) + 2.7 * smax(0.0, self.lift.value),
            );
            let gravity = if uses_patch { 24.0 * load } else { 0.0 };
            let drop = if holding {
                0.0
            } else {
                gravity / pow2((2.0 * SWIFT_PI) * self.pin.frequency)
            };
            self.pin.step([target[0] + 0.0, target[1] + drop], h);
            self.lift.step(depth, h);
            let sag = gravity / pow2((2.0 * SWIFT_PI) * self.skirt.frequency);
            if uses_patch {
                self.skirt.step([self.pin.value[0] + 0.0, self.pin.value[1] + sag], h);
            } else {
                self.skirt.snap(self.pin.value);
            }
        }
        let offset_scale = smin(1.0, 0.425 / smax(1e-6, length2(self.pin.value)));
        let offset = [self.pin.value[0] * offset_scale, self.pin.value[1] * offset_scale];
        let trail = [self.skirt.value[0] - offset[0], self.skirt.value[1] - offset[1]];
        let drape_scale = smin(1.0, 0.115 / smax(1e-6, length2(trail)));
        let drape = [trail[0] * drape_scale, trail[1] * drape_scale];
        let active = length2(offset) + self.lift.value.abs() + length2(drape) > 0.0006
            || length2(self.pin.velocity) + self.lift.velocity.abs() + length2(self.skirt.velocity) > 0.012;
        if active {
            outcome.pose = PoseChange::Set {
                translation: offset,
                depth: smax(0.0, smin(0.4, self.lift.value)),
                drape,
            };
        } else {
            outcome.pose = PoseChange::Clear;
            if !holding {
                self.grip = None;
                outcome.grip_cleared = true;
            }
        }
        outcome
    }
}

// ------------------------------------------------------ applyPosture ---

pub const POSTURE_SLOT_COUNT: usize = 9;
pub const POSTURE_IDS: [&str; POSTURE_SLOT_COUNT] = [
    "angleX",
    "angleY",
    "angleZ",
    "bodyAngleX",
    "bodyAngleZ",
    "bodyY",
    "shoulderY",
    "armLeftAngle",
    "armRightAngle",
];

const SLOT_ANGLE_X: usize = 0;
const SLOT_ANGLE_Y: usize = 1;
const SLOT_ANGLE_Z: usize = 2;
const SLOT_BODY_ANGLE_X: usize = 3;
const SLOT_BODY_ANGLE_Z: usize = 4;
const SLOT_BODY_Y: usize = 5;
const SLOT_SHOULDER_Y: usize = 6;
const SLOT_ARM_LEFT_ANGLE: usize = 7;
const SLOT_ARM_RIGHT_ANGLE: usize = 8;

fn descriptor_limits(slot: usize) -> (f32, f32, f32) {
    match slot {
        SLOT_ANGLE_X | SLOT_ANGLE_Y | SLOT_ANGLE_Z => (-30.0, 30.0, 0.0),
        SLOT_BODY_ANGLE_X | SLOT_BODY_ANGLE_Z => (-10.0, 10.0, 0.0),
        SLOT_BODY_Y | SLOT_SHOULDER_Y => (-1.0, 1.0, 0.0),
        SLOT_ARM_LEFT_ANGLE | SLOT_ARM_RIGHT_ANGLE => (-16.0, 16.0, 0.0),
        _ => (0.0, 0.0, 0.0),
    }
}

fn add_value(values: &mut [f32; POSTURE_SLOT_COUNT], present: &mut [u8; POSTURE_SLOT_COUNT], slot: usize, delta: f32) {
    let (minimum, maximum, default) = descriptor_limits(slot);
    let current = if present[slot] != 0 { values[slot] } else { default };
    let sum = current + delta;
    values[slot] = smin(smax(sum, minimum), maximum);
    present[slot] = 1;
}

fn add_arm(
    values: &mut [f32; POSTURE_SLOT_COUNT],
    present: &mut [u8; POSTURE_SLOT_COUNT],
    slot: usize,
    is_left: bool,
    delta: f32,
) {
    let (minimum, maximum, default) = descriptor_limits(slot);
    let lo: f32 = if is_left { -6.0 } else { -15.0 };
    let hi: f32 = if is_left { 15.0 } else { 6.0 };
    let current = if present[slot] != 0 { values[slot] } else { default };
    let limited = smin(smax(current + delta, lo), hi);
    values[slot] = smin(smax(limited, minimum), maximum);
    present[slot] = 1;
}

/// `SurfacePose.applyPosture(to:)` on the nine standard parameters it edits.
pub fn apply_posture(
    response: Response,
    part_id: &str,
    translation: V2,
    values: &mut [f32; POSTURE_SLOT_COUNT],
    present: &mut [u8; POSTURE_SLOT_COUNT],
) {
    let tx = translation[0];
    let ty = translation[1];
    match response {
        Response::Head => {
            add_value(values, present, SLOT_ANGLE_Z, tx * 28.0);
            add_value(values, present, SLOT_ANGLE_X, tx * 18.0);
            add_value(values, present, SLOT_ANGLE_Y, (-ty) * 16.0);
            add_value(values, present, SLOT_BODY_ANGLE_Z, tx * 5.0);
            add_value(values, present, SLOT_BODY_Y, (-ty) * 0.65);
        }
        Response::Support => {
            add_value(values, present, SLOT_BODY_ANGLE_Z, tx * 15.0);
            add_value(values, present, SLOT_BODY_ANGLE_X, tx * 6.0);
            add_value(values, present, SLOT_ANGLE_Z, tx * 7.0);
            add_value(values, present, SLOT_BODY_Y, (-ty) * 0.9);
        }
        Response::LimbLeft => {
            let lift = smax(0.0, -ty) * 14.0;
            add_arm(values, present, SLOT_ARM_LEFT_ANGLE, true, (-tx) * 36.0 + lift);
            add_value(values, present, SLOT_BODY_ANGLE_Z, tx * 8.0);
            add_value(values, present, SLOT_SHOULDER_Y, (-ty) * 0.6);
        }
        Response::LimbRight => {
            let lift = smax(0.0, -ty) * 14.0;
            add_arm(values, present, SLOT_ARM_RIGHT_ANGLE, false, (-tx) * 36.0 - lift);
            add_value(values, present, SLOT_BODY_ANGLE_Z, tx * 8.0);
            add_value(values, present, SLOT_SHOULDER_Y, (-ty) * 0.6);
        }
        Response::Hair => {
            add_value(values, present, SLOT_ANGLE_Z, tx * 9.0);
            add_value(values, present, SLOT_BODY_ANGLE_Z, tx * 3.0);
        }
        Response::Fabric => {
            add_value(values, present, SLOT_BODY_ANGLE_Z, tx * 3.2);
            if part_id == "armLeftParts" {
                add_arm(values, present, SLOT_ARM_LEFT_ANGLE, true, (-tx) * 14.0);
            } else if part_id == "armRightParts" {
                add_arm(values, present, SLOT_ARM_RIGHT_ANGLE, false, (-tx) * 14.0);
            }
        }
    }
}
