//! C ABI for `castor-motion` (spring and sway physics).

use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_motion::{spring2_step, sway_step, Spring};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

crate::castor_ffi! {
    /// Advances a damped spring in place and returns the new value.
    fn castor_motion_spring_step(
        value: *mut f32,
        velocity: *mut f32,
        frequency: f32,
        damping_ratio: f32,
        target: f32,
        delta_time: f32,
    ) -> i32 {
        if value.is_null() || velocity.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut spring = Spring { value: *value, velocity: *velocity, frequency, damping_ratio };
        spring.step(target, delta_time);
        *value = spring.value;
        *velocity = spring.velocity;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Two-axis spring: `value_xy` and `velocity_xy` each hold two floats.
    fn castor_motion_spring2_step(
        value_xy: *mut f32,
        velocity_xy: *mut f32,
        frequency: f32,
        damping_ratio: f32,
        target_x: f32,
        target_y: f32,
        delta_time: f32,
    ) -> i32 {
        if value_xy.is_null() || velocity_xy.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut value = *(value_xy as *const [f32; 2]);
        let mut velocity = *(velocity_xy as *const [f32; 2]);
        spring2_step(&mut value, &mut velocity, frequency, damping_ratio, [target_x, target_y], delta_time);
        *(value_xy as *mut [f32; 2]) = value;
        *(velocity_xy as *mut [f32; 2]) = velocity;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// One sway-oscillator step including its safety clamps.
    fn castor_motion_sway_step(
        position: *mut f32,
        velocity: *mut f32,
        frequency: f32,
        damping_ratio: f32,
        drive: f32,
        delta_time: f32,
    ) -> i32 {
        if position.is_null() || velocity.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut p = *position;
        let mut v = *velocity;
        sway_step(&mut p, &mut v, frequency, damping_ratio, drive, delta_time);
        *position = p;
        *velocity = v;
        CASTOR_OK
    }
}

// ------------------------------------------------------------ controller ---

use castor_motion::controller::{
    Behavior, Configuration, Controller, FaceTracking, Ids, Inputs, MicroKind, Personality, SwayChannel,
};

pub struct CastorMotionController {
    controller: Controller,
    parameter_count: usize,
    poisoned: AtomicBool,
}

impl FfiHandle for CastorMotionController {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

#[repr(C)]
pub struct CastorMotionSwayChannel {
    pub output: u32,
    pub frequency: f32,
    pub damping_ratio: f32,
    pub head_drive: f32,
    pub breeze: f32,
}

#[repr(C)]
pub struct CastorMotionConfiguration {
    pub seed: u64,
    pub sneeze_interval: f64,
    pub hesitation: f32,
    pub responsiveness: f32,
    pub idle_amplitude: f32,
    pub blink_rate: f32,
    pub fidget_rate: f32,
    pub shyness: f32,
    pub expressiveness: f32,
    pub micro_actions_enabled: u8,
    pub head_turn_gain: f32,
}

#[repr(C)]
pub struct CastorMotionInputs {
    pub has_pointer: u8,
    pub pointer_x: f32,
    pub pointer_y: f32,
    pub is_speaking: u8,
    pub has_lip_sync: u8,
    pub lip_open: f32,
    pub lip_form: f32,
    pub lip_smoothing: f32,
    pub has_petting: u8,
    pub petting_x: f32,
    pub petting_y: f32,
    pub petting_velocity_x: f32,
    pub petting_velocity_y: f32,
    pub energy: f32,
    pub has_head_pitch: u8,
    pub head_pitch: f32,
    pub has_face_tracking: u8,
    pub face_yaw: f32,
    pub face_pitch: f32,
    pub face_roll: f32,
    pub face_left_eye: f32,
    pub face_right_eye: f32,
    pub face_mouth: f32,
    pub face_confidence: f32,
    pub face_tracking_blend: f32,
    /// 0 idle, 1 listening, 2 thinking, 3 speaking, 4 surprised.
    pub behavior: i32,
    pub has_hesitation: u8,
    pub hesitation: f32,
    pub has_listener_voice_level: u8,
    pub listener_voice_level: f32,
}

fn behavior_from(code: i32) -> Behavior {
    match code {
        1 => Behavior::Listening,
        2 => Behavior::Thinking,
        3 => Behavior::Speaking,
        4 => Behavior::Surprised,
        _ => Behavior::Idle,
    }
}

fn behavior_code(b: Behavior) -> i32 {
    match b {
        Behavior::Idle => 0,
        Behavior::Listening => 1,
        Behavior::Thinking => 2,
        Behavior::Speaking => 3,
        Behavior::Surprised => 4,
    }
}

crate::castor_ffi! {
    /// `names` holds `parameter_count` NUL-terminated UTF-8 ids back to back.
    /// `has_descriptor[i]` marks entries with (minimum, maximum, default).
    /// The table must contain every standard parameter id.
    fn castor_motion_controller_create(
        names: *const u8,
        names_length: usize,
        parameter_count: usize,
        has_descriptor: *const u8,
        minimums: *const f32,
        maximums: *const f32,
        defaults: *const f32,
        configuration: *const CastorMotionConfiguration,
        sway_channels: *const CastorMotionSwayChannel,
        sway_channel_count: usize,
        out_controller: *mut *mut CastorMotionController,
    ) -> i32 {
        if names.is_null() || configuration.is_null() || out_controller.is_null() || parameter_count == 0
            || has_descriptor.is_null() || minimums.is_null() || maximums.is_null() || defaults.is_null()
            || (sway_channels.is_null() && sway_channel_count > 0)
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let raw = slice::from_raw_parts(names, names_length);
        let table: Vec<String> = raw.split(|&b| b == 0).take(parameter_count).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
        if table.len() != parameter_count {
            return CASTOR_INVALID_ARGUMENT;
        }
        let find = |name: &str| table.iter().position(|n| n == name);
        let ids = match (|| {
            Some(Ids {
                angle_x: find("angleX")?,
                angle_y: find("angleY")?,
                angle_z: find("angleZ")?,
                eye_left_open: find("eyeLeftOpen")?,
                eye_right_open: find("eyeRightOpen")?,
                eye_ball_x: find("eyeBallX")?,
                eye_ball_y: find("eyeBallY")?,
                mouth_open: find("mouthOpen")?,
                mouth_form: find("mouthForm")?,
                body_angle_x: find("bodyAngleX")?,
                body_angle_z: find("bodyAngleZ")?,
                body_y: find("bodyY")?,
                breath: find("breath")?,
                shoulder_y: find("shoulderY")?,
                arm_left_sway: find("armLeftSway")?,
                arm_right_sway: find("armRightSway")?,
                touch_squash: find("touchSquash")?,
            })
        })() {
            Some(ids) => ids,
            None => return CASTOR_INVALID_ARGUMENT,
        };
        let has = slice::from_raw_parts(has_descriptor, parameter_count);
        let lo = slice::from_raw_parts(minimums, parameter_count);
        let hi = slice::from_raw_parts(maximums, parameter_count);
        let de = slice::from_raw_parts(defaults, parameter_count);
        let descriptors = (0..parameter_count).map(|i| (has[i] != 0).then(|| (lo[i], hi[i], de[i]))).collect();
        let c = &*configuration;
        let channels: &[CastorMotionSwayChannel] = if sway_channel_count == 0 { &[] } else { slice::from_raw_parts(sway_channels, sway_channel_count) };
        let mut sway = Vec::with_capacity(channels.len());
        for ch in channels {
            let output = ch.output as usize;
            if output >= parameter_count {
                return CASTOR_INVALID_ARGUMENT;
            }
            sway.push(SwayChannel {
                output,
                output_name: table[output].clone(),
                frequency: ch.frequency,
                damping_ratio: ch.damping_ratio,
                head_drive: ch.head_drive,
                breeze: ch.breeze,
            });
        }
        let configuration = Configuration {
            seed: c.seed,
            sway_channels: sway,
            sneeze_interval: c.sneeze_interval,
            personality: Personality {
                hesitation: c.hesitation,
                responsiveness: c.responsiveness,
                idle_amplitude: c.idle_amplitude,
                blink_rate: c.blink_rate,
                fidget_rate: c.fidget_rate,
                shyness: c.shyness,
                expressiveness: c.expressiveness,
            },
            micro_actions_enabled: c.micro_actions_enabled != 0,
            head_turn_gain: c.head_turn_gain,
        };
        let controller = Controller::new(descriptors, ids, &configuration);
        *out_controller = Box::into_raw(Box::new(CastorMotionController {
            controller,
            parameter_count,
            poisoned: AtomicBool::new(false),
        }));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_motion_controller_destroy(controller: *mut CastorMotionController) -> () {
        if !controller.is_null() {
            drop(Box::from_raw(controller));
        }
    }
}

crate::castor_ffi! {
    /// One frame. Writes a value and a presence flag per parameter-table entry.
    fn castor_motion_controller_update(
        controller: *mut CastorMotionController,
        time: f64,
        inputs: *const CastorMotionInputs,
        out_values: *mut f32,
        out_present: *mut u8,
        count: usize,
    ) handle(controller) -> i32 {
        if controller.is_null() || inputs.is_null() || out_values.is_null() || out_present.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let c = &mut *controller;
        if count != c.parameter_count {
            return CASTOR_INVALID_ARGUMENT;
        }
        let i = &*inputs;
        let inputs = Inputs {
            pointer: (i.has_pointer != 0).then_some([i.pointer_x, i.pointer_y]),
            is_speaking: i.is_speaking != 0,
            lip_sync: (i.has_lip_sync != 0).then_some((i.lip_open, i.lip_form, i.lip_smoothing)),
            petting: (i.has_petting != 0).then_some(([i.petting_x, i.petting_y], [i.petting_velocity_x, i.petting_velocity_y])),
            energy: i.energy,
            head_pitch: (i.has_head_pitch != 0).then_some(i.head_pitch),
            face_tracking: (i.has_face_tracking != 0).then_some(FaceTracking {
                yaw: i.face_yaw,
                pitch: i.face_pitch,
                roll: i.face_roll,
                left_eye: i.face_left_eye,
                right_eye: i.face_right_eye,
                mouth: i.face_mouth,
                confidence: i.face_confidence,
            }),
            face_tracking_blend: i.face_tracking_blend,
            behavior: behavior_from(i.behavior),
            hesitation: (i.has_hesitation != 0).then_some(i.hesitation),
            listener_voice_level: (i.has_listener_voice_level != 0).then_some(i.listener_voice_level),
        };
        let resolved = c.controller.update(time, inputs);
        if resolved.len() != count {
            return CASTOR_INTERNAL_ERROR;
        }
        let values = slice::from_raw_parts_mut(out_values, count);
        let present = slice::from_raw_parts_mut(out_present, count);
        for (k, v) in resolved.iter().enumerate() {
            values[k] = v.unwrap_or(0.0);
            present[k] = v.is_some() as u8;
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_motion_controller_request_sneeze(controller: *mut CastorMotionController) handle(controller) -> () {
        if !controller.is_null() {
            (*controller).controller.request_sneeze();
        }
    }
}

crate::castor_ffi! {
    /// 0 glance, 1 weight shift, 2 sigh, 3 yawn, 4 doze.
    fn castor_motion_controller_request_micro_action(controller: *mut CastorMotionController, kind: i32) handle(controller) -> () {
        if controller.is_null() {
            return;
        }
        let kind = match kind {
            0 => MicroKind::Glance,
            1 => MicroKind::WeightShift,
            2 => MicroKind::Sigh,
            3 => MicroKind::Yawn,
            4 => MicroKind::Doze,
            _ => return,
        };
        (*controller).controller.request_micro_action(kind);
    }
}

crate::castor_ffi! {
    fn castor_motion_controller_nod_count(controller: *const CastorMotionController) handle(controller) -> i64 {
        if controller.is_null() {
            return 0;
        }
        (*controller).controller.nod_count()
    }
}

crate::castor_ffi! {
    fn castor_motion_controller_applied_behavior(controller: *const CastorMotionController) handle(controller) fallback 0 => i32 {
        if controller.is_null() {
            return 0;
        }
        behavior_code((*controller).controller.applied_behavior())
    }
}

crate::castor_ffi! {
    /// Number of micro-actions started so far.
    fn castor_motion_controller_history_count(controller: *const CastorMotionController) handle(controller) -> usize {
        if controller.is_null() {
            return 0;
        }
        (*controller).controller.micro_action_history().len()
    }
}

crate::castor_ffi! {
    /// The `index`-th started micro-action: kind code and start time.
    fn castor_motion_controller_history_entry(
        controller: *const CastorMotionController,
        index: usize,
        out_kind: *mut i32,
        out_start: *mut f64,
    ) handle(controller) -> i32 {
        if controller.is_null() || out_kind.is_null() || out_start.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(&(kind, start)) = (*controller).controller.micro_action_history().get(index) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        *out_kind = kind as i32;
        *out_start = start;
        CASTOR_OK
    }
}

// -------------------------------------------------------------- lip sync ---

use castor_motion::lipsync;

crate::castor_ffi! {
    /// `LipSyncAnalyzer.analyze` (portable DFT): `window` holds 1024 samples.
    fn castor_lipsync_analyze(
        window: *const f32,
        window_length: usize,
        sample_rate: f64,
        out_open: *mut f32,
        out_form: *mut f32,
    ) -> i32 {
        if window.is_null() || out_open.is_null() || out_form.is_null() || window_length != lipsync::WINDOW_SIZE {
            return CASTOR_INVALID_ARGUMENT;
        }
        let hann = lipsync::hann_window(lipsync::WINDOW_SIZE);
        let (open, form) = lipsync::analyze(slice::from_raw_parts(window, window_length), sample_rate, &hann);
        *out_open = open;
        *out_form = form;
        CASTOR_OK
    }
}

fn timeline_frame_count(sample_count: usize, sample_rate: f64, frame_rate: f64) -> usize {
    if sample_count == 0 || !sample_rate.is_finite() || !(sample_rate > 0.0) || !(frame_rate > 0.0) {
        return 0;
    }
    (sample_count as f64 / sample_rate * frame_rate).ceil() as usize
}

crate::castor_ffi! {
    /// Number of frames `castor_lipsync_timeline` writes for these samples.
    fn castor_lipsync_timeline_frame_count(sample_count: usize, sample_rate: f64, frame_rate: f64) -> usize {
        timeline_frame_count(sample_count, sample_rate, frame_rate)
    }
}

crate::castor_ffi! {
    /// `LipSyncTimeline.analyze`: writes open and form per frame.
    fn castor_lipsync_timeline(
        samples: *const f32,
        sample_count: usize,
        sample_rate: f64,
        frame_rate: f64,
        out_open: *mut f32,
        out_form: *mut f32,
        frame_capacity: usize,
    ) -> i32 {
        if (samples.is_null() && sample_count > 0) || out_open.is_null() || out_form.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let expected = timeline_frame_count(sample_count, sample_rate, frame_rate);
        if frame_capacity < expected {
            return CASTOR_INVALID_ARGUMENT;
        }
        let input = if sample_count == 0 { &[][..] } else { slice::from_raw_parts(samples, sample_count) };
        let hann = lipsync::hann_window(lipsync::WINDOW_SIZE);
        let frames = lipsync::timeline(input, sample_rate, frame_rate, &hann);
        if frames.len() > frame_capacity {
            return CASTOR_INTERNAL_ERROR;
        }
        let open = slice::from_raw_parts_mut(out_open, frame_capacity);
        let form = slice::from_raw_parts_mut(out_form, frame_capacity);
        for (i, (o, f)) in frames.iter().enumerate() {
            open[i] = *o;
            form[i] = *f;
        }
        CASTOR_OK
    }
}
