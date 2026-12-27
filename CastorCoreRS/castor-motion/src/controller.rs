//! Port of `MotionController` and its layers (Arils/Sources/ArilsMotion).
//!
//! Parameters are indices into a table the host provides; the controller
//! looks up the standard ids by name. Layer order, randomness streams and
//! float arithmetic follow the Swift code exactly.

use crate::core::*;
use crate::{sway_step, Spring};

// ---------------------------------------------------------------- inputs ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behavior {
    Idle,
    Listening,
    Thinking,
    Speaking,
    Surprised,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FaceTracking {
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub left_eye: f32,
    pub right_eye: f32,
    pub mouth: f32,
    pub confidence: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct TugInput {
    pub grab: usize,
    pub grab_y: usize,
    pub pull: usize,
    pub pull_x: usize,
    pub pull_y: usize,
    pub grab_value: [f32; 2],
    pub offset: [f32; 2],
}

#[derive(Clone, Copy, Debug)]
pub struct Inputs {
    pub pointer: Option<[f32; 2]>,
    pub is_speaking: bool,
    /// (open, form, smoothing)
    pub lip_sync: Option<(f32, f32, f32)>,
    /// (position, velocity)
    pub petting: Option<([f32; 2], [f32; 2])>,
    pub energy: f32,
    pub head_pitch: Option<f32>,
    pub face_tracking: Option<FaceTracking>,
    pub face_tracking_blend: f32,
    pub behavior: Behavior,
    pub hesitation: Option<f32>,
    pub listener_voice_level: Option<f32>,
    pub tug: Option<TugInput>,
}

impl Inputs {
    pub fn effective_behavior(&self) -> Behavior {
        if self.behavior == Behavior::Surprised {
            return Behavior::Surprised;
        }
        if self.is_speaking {
            Behavior::Speaking
        } else {
            self.behavior
        }
    }
}

struct Context {
    time: f64,
    dt: f32,
    inputs: Inputs,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Personality {
    pub hesitation: f32,
    pub responsiveness: f32,
    pub idle_amplitude: f32,
    pub blink_rate: f32,
    pub fidget_rate: f32,
    pub shyness: f32,
    pub expressiveness: f32,
}

impl Personality {
    pub fn sanitized(&self) -> Personality {
        let c = |v: f32, lo: f32, hi: f32, fallback: f32| if v.is_finite() { smin(smax(v, lo), hi) } else { fallback };
        Personality {
            hesitation: c(self.hesitation, 0.0, 1.0, 0.35),
            responsiveness: c(self.responsiveness, 0.5, 1.8, 1.0),
            idle_amplitude: c(self.idle_amplitude, 0.0, 2.0, 1.0),
            blink_rate: c(self.blink_rate, 0.3, 2.0, 1.0),
            fidget_rate: c(self.fidget_rate, 0.0, 2.5, 1.0),
            shyness: c(self.shyness, 0.0, 1.0, 0.4),
            expressiveness: c(self.expressiveness, 0.0, 2.0, 1.0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SwayChannel {
    pub output: usize,
    pub output_name: String,
    pub frequency: f32,
    pub damping_ratio: f32,
    pub head_drive: f32,
    pub breeze: f32,
}

#[derive(Clone, Debug)]
pub struct Configuration {
    pub seed: u64,
    pub sway_channels: Vec<SwayChannel>,
    pub sneeze_interval: f64,
    pub personality: Personality,
    pub micro_actions_enabled: bool,
    pub head_turn_gain: f32,
}

/// Table indices of the standard parameters the layers write.
#[derive(Clone, Copy, Debug)]
pub struct Ids {
    pub angle_x: usize,
    pub angle_y: usize,
    pub angle_z: usize,
    pub eye_left_open: usize,
    pub eye_right_open: usize,
    pub eye_ball_x: usize,
    pub eye_ball_y: usize,
    pub mouth_open: usize,
    pub mouth_form: usize,
    pub body_angle_x: usize,
    pub body_angle_z: usize,
    pub body_y: usize,
    pub breath: usize,
    pub shoulder_y: usize,
    pub arm_left_sway: usize,
    pub arm_right_sway: usize,
    pub arm_left_angle: usize,
    pub arm_right_angle: usize,
    pub eyebrow_y: usize,
    pub touch_squash: usize,
}

// ------------------------------------------------------------------ cues ---

#[derive(Clone, Copy, Debug, PartialEq)]
enum BlinkCue {
    GazeShift(f32),
    PhraseBoundary,
    UtteranceEnd,
    BehaviorChange,
    Forced,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Glance {
    start: f64,
    duration: f64,
    target: [f32; 2],
    residual_attention: f32,
}

struct Cues {
    blink_requests: Vec<(f64, BlinkCue)>,
    blink_suppressed_until: f64,
    glance_requests: Vec<Glance>,
    end_glance_requested: bool,
    thinking_side: f32,
    hair_impulse: f32,
    transient_busy: bool,
    last_engagement: f64,
    speech_level: f32,
}

impl Cues {
    fn new() -> Self {
        Self {
            blink_requests: Vec::new(),
            blink_suppressed_until: -f64::MAX,
            glance_requests: Vec::new(),
            end_glance_requested: false,
            thinking_side: 1.0,
            hair_impulse: 0.0,
            transient_busy: false,
            last_engagement: 0.0,
            speech_level: 0.0,
        }
    }
    fn consume_hair_impulse(&mut self) -> f32 {
        let v = self.hair_impulse;
        self.hair_impulse = 0.0;
        v
    }
}

fn bump(elapsed: f64, duration: f64) -> f32 {
    if !(elapsed >= 0.0 && elapsed < duration && duration > 0.0) {
        return 0.0;
    }
    trig::sin64(std::f64::consts::PI * elapsed / duration) as f32
}

fn plateau(elapsed: f64, attack: f64, hold: f64, release: f64) -> f32 {
    if !(elapsed >= 0.0) {
        return 0.0;
    }
    if elapsed < attack {
        return smoothstep(0.0, 1.0, (elapsed / dmax(attack, 1e-6)) as f32);
    }
    if elapsed < attack + hold {
        return 1.0;
    }
    let fall = elapsed - attack - hold;
    if !(fall < release) {
        return 0.0;
    }
    1.0 - smoothstep(0.0, 1.0, (fall / dmax(release, 1e-6)) as f32)
}

fn minimum_jerk(s: f32) -> f32 {
    let t = clamp(s, 0.0, 1.0);
    t * t * t * (10.0 - 15.0 * t + 6.0 * t * t)
}

fn spring(value: f32, frequency: f32, damping_ratio: f32) -> Spring {
    Spring { value, velocity: 0.0, frequency, damping_ratio }
}

// ------------------------------------------------------------- breathing ---

struct Breathing {
    rate_noise: ValueNoise,
    depth_noise: ValueNoise,
    phase: f64,
    depth_scale: Spring,
}

impl Breathing {
    fn new(seed: u64) -> Self {
        Self {
            rate_noise: ValueNoise::named(seed, "breath.rate"),
            depth_noise: ValueNoise::named(seed, "breath.depth"),
            phase: 0.0,
            depth_scale: spring(1.0, 0.4, 1.0),
        }
    }
    fn update(&mut self, c: &Context, v: &mut Values, ids: &Ids) {
        let t = c.time as f32;
        let behavior = c.inputs.effective_behavior();
        let tempo: f64 = if behavior == Behavior::Thinking { 1.2 } else if behavior == Behavior::Surprised { 0.7 } else { 1.0 };
        let period = (3.4 + self.rate_noise.value(t * 0.11) as f64 * 0.7) / (0.85 + 0.3 * c.inputs.energy) as f64 * tempo;
        self.phase += c.dt as f64 / dmax(1.5, period);
        let wave = 0.5 - 0.5 * trig::cos(self.phase as f32 * 2.0 * SWIFT_PI);
        let held_target = if behavior == Behavior::Thinking { 0.65 } else if behavior == Behavior::Surprised { 1.2 } else { 1.0 };
        let held = self.depth_scale.step(held_target, c.dt);
        let depth = (0.75 + 0.25 * self.depth_noise.value(t * 0.05 + 7.0)) * held;
        let breath = wave * depth;
        v.add(ids.breath, breath);
        v.add(ids.shoulder_y, 0.18 * breath);
        v.add(ids.arm_left_angle, 1.1 * breath);
        v.add(ids.arm_right_angle, -1.1 * breath);
    }
}

// ------------------------------------------------------------ idle sway ---

struct IdleChannel {
    parameter: usize,
    noise: ValueNoise,
    frequency: f32,
    amplitude: f32,
    spring: Spring,
}

struct IdleSway {
    channels: Vec<IdleChannel>,
    personality: Personality,
    focus: Spring,
}

fn focus_scale(b: Behavior) -> f32 {
    match b {
        Behavior::Idle => 1.0,
        Behavior::Listening => 0.75,
        Behavior::Thinking => 0.6,
        Behavior::Speaking => 0.9,
        Behavior::Surprised => 0.5,
    }
}

impl IdleSway {
    fn new(seed: u64, personality: Personality, ids: &Ids) -> Self {
        let ch = |parameter: usize, name: &str, frequency: f32, amplitude: f32| IdleChannel {
            parameter,
            noise: ValueNoise::named(seed, name),
            frequency,
            amplitude,
            spring: spring(0.0, 0.5, 1.0),
        };
        Self {
            channels: vec![
                ch(ids.angle_x, "angleX", 0.13, 5.0),
                ch(ids.angle_y, "angleY", 0.11, 3.0),
                ch(ids.angle_z, "angleZ", 0.09, 5.0),
                ch(ids.body_angle_x, "bodyAngleX", 0.07, 2.2),
                ch(ids.body_angle_z, "bodyAngleZ", 0.06, 2.2),
                ch(ids.body_y, "bodyY", 0.10, 0.05),
                ch(ids.arm_left_sway, "armLeftSway", 0.08, 0.45),
                ch(ids.arm_right_sway, "armRightSway", 0.085, 0.45),
                ch(ids.arm_left_angle, "armLeftAngle", 0.075, 2.4),
                ch(ids.arm_right_angle, "armRightAngle", 0.08, 2.4),
            ],
            personality: personality.sanitized(),
            focus: spring(1.0, 0.5, 1.0),
        }
    }
    fn update(&mut self, c: &Context, v: &mut Values) {
        let t = c.time as f32;
        let focus = self.focus.step(focus_scale(c.inputs.effective_behavior()), c.dt);
        let energy_scale = (0.6 + 0.8 * c.inputs.energy) * self.personality.idle_amplitude * focus;
        for ch in &mut self.channels {
            let target = ch.noise.fbm(t * ch.frequency, 3) * ch.amplitude * energy_scale;
            let value = ch.spring.step(target, c.dt);
            v.add(ch.parameter, value);
        }
    }
}

// -------------------------------------------------------------- attitude ---

type Pose = [f32; 12];

fn pose_for(b: Behavior, side: f32) -> Pose {
    // angleX, angleY, angleZ, eyeOpen, mouthForm, mouthOpen, bodyY, bodyAngleZ,
    // shoulderY, eyebrowY, armLeftAngle, armRightAngle
    let mut p = [0f32; 12];
    match b {
        Behavior::Idle => {}
        Behavior::Listening => {
            p[1] = -2.0;
            p[2] = 9.5;
            p[3] = 0.06;
            p[9] = 0.18;
            p[4] = 0.18;
            p[6] = -0.02;
            p[7] = 1.4;
        }
        Behavior::Thinking => {
            p[0] = 5.0 * side;
            p[1] = 4.0;
            p[2] = -10.5 * side;
            p[3] = -0.12;
            p[9] = -0.22;
            p[4] = -0.25;
            p[7] = -2.2 * side;
        }
        Behavior::Speaking => {
            p[1] = 1.5;
            p[2] = 1.8;
            p[3] = 0.04;
            p[9] = 0.08;
            p[4] = 0.1;
        }
        Behavior::Surprised => {
            p[1] = 8.5;
            p[2] = -4.5;
            p[3] = 0.2;
            p[9] = 0.85;
            p[5] = 0.3;
            p[4] = -0.35;
            p[6] = 0.08;
            p[8] = 0.25;
            p[10] = 5.5;
            p[11] = -5.5;
        }
    }
    p
}

fn pose_scaled(p: Pose, f: f32) -> Pose {
    p.map(|x| x * f)
}

fn pose_lerp(a: Pose, b: Pose, t: f32) -> Pose {
    let mut out = [0f32; 12];
    for i in 0..12 {
        out[i] = a[i] + (b[i] - a[i]) * t;
    }
    out
}

struct Attitude {
    rng: SeededRandom,
    personality: Personality,
    springs: [Spring; 12],
    applied: Behavior,
    pending: Option<Behavior>,
    onset_at: f64,
    start_pose: Pose,
    target_pose: Pose,
    hitch_until: f64,
    hitch_fraction: f32,
    surprise_started_at: f64,
}

fn reaction_delay(b: Behavior, hesitation: f32, responsiveness: f32) -> f64 {
    let base = match b {
        Behavior::Surprised => 0.03 + 0.08 * hesitation,
        Behavior::Speaking => 0.04 + 0.16 * hesitation,
        _ => 0.06 + 0.40 * hesitation,
    };
    (base / responsiveness.sqrt()) as f64
}

impl Attitude {
    fn new(seed: u64, personality: Personality) -> Self {
        Self {
            rng: SeededRandom::new(seed, "attitude"),
            personality: personality.sanitized(),
            springs: [spring(0.0, 1.3, 1.0); 12],
            applied: Behavior::Idle,
            pending: None,
            onset_at: 0.0,
            start_pose: [0.0; 12],
            target_pose: [0.0; 12],
            hitch_until: -f64::MAX,
            hitch_fraction: 0.4,
            surprise_started_at: -f64::MAX,
        }
    }

    fn update(&mut self, c: &Context, v: &mut Values, cues: &mut Cues, ids: &Ids) {
        let time = c.time;
        let fallback_hesitation = if self.personality.hesitation.is_finite() {
            clamp(self.personality.hesitation, 0.0, 1.0)
        } else {
            0.0
        };
        let raw_hesitation = c.inputs.hesitation.unwrap_or(self.personality.hesitation);
        let hesitation = if raw_hesitation.is_finite() {
            clamp(raw_hesitation, 0.0, 1.0)
        } else {
            fallback_hesitation
        };
        let requested = c.inputs.effective_behavior();
        if requested != self.pending.unwrap_or(self.applied) {
            if requested == self.applied {
                self.pending = None;
            } else {
                self.pending = Some(requested);
                self.onset_at = time + reaction_delay(requested, hesitation, self.personality.responsiveness);
            }
        }
        if let Some(pending) = self.pending {
            if time >= self.onset_at {
                let at = self.onset_at;
                self.commit(pending, at, hesitation, cues);
            }
        }
        let mut target = self.target_pose;
        if time < self.hitch_until {
            target = pose_lerp(self.start_pose, self.target_pose, self.hitch_fraction);
        }
        if self.applied == Behavior::Surprised {
            let elapsed = (time - self.surprise_started_at) as f32;
            let relax = smoothstep(0.6, 2.5, elapsed);
            target = pose_scaled(target, 1.0 - 0.45 * relax);
        }
        let channel_ids: [&[usize]; 12] = [
            &[ids.angle_x],
            &[ids.angle_y],
            &[ids.angle_z],
            &[ids.eye_left_open, ids.eye_right_open],
            &[ids.mouth_form],
            &[ids.mouth_open],
            &[ids.body_y],
            &[ids.body_angle_z],
            &[ids.shoulder_y],
            &[ids.eyebrow_y],
            &[ids.arm_left_angle],
            &[ids.arm_right_angle],
        ];
        for (index, value) in target.iter().enumerate() {
            let output = self.springs[index].step(*value, c.dt);
            for &id in channel_ids[index] {
                v.add(id, output);
            }
        }
    }

    fn commit(&mut self, behavior: Behavior, time: f64, hesitation: f32, cues: &mut Cues) {
        let previous = self.applied;
        self.applied = behavior;
        self.pending = None;
        self.start_pose = self.springs.map(|s| s.value);
        let mut side = cues.thinking_side;
        if behavior == Behavior::Thinking {
            side = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
            cues.thinking_side = side;
        }
        self.target_pose = pose_scaled(pose_for(behavior, side), self.personality.expressiveness);
        let is_startle = behavior == Behavior::Surprised;
        let frequency = (if is_startle { 3.0 } else { 1.3 }) * self.personality.responsiveness;
        let damping = if is_startle { 0.42 } else { smax(0.4, 1.0 - 0.7 * hesitation) };
        for s in &mut self.springs {
            s.frequency = frequency;
            s.damping_ratio = damping;
        }
        self.hitch_until = -f64::MAX;
        if is_startle {
            self.surprise_started_at = time;
            self.springs[1].velocity += 45.0 * self.personality.expressiveness;
            self.springs[6].velocity += 0.9 * self.personality.expressiveness;
            cues.hair_impulse += 0.9;
            cues.blink_suppressed_until = time + 0.9;
        } else {
            if self.rng.chance(hesitation * 0.8) {
                self.hitch_fraction = self.rng.float(0.25, 0.5);
                self.hitch_until = time + (0.12 + 0.25 * hesitation) as f64;
            }
            if self.rng.chance(hesitation * 0.7) {
                let glance_side: f32 = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                let duration = (0.22 + 0.3 * hesitation) as f64;
                let tx = glance_side * self.rng.float(0.45, 0.75);
                let ty = self.rng.float(-0.35, 0.1);
                cues.glance_requests.push(Glance { start: time, duration, target: [tx, ty], residual_attention: 0.0 });
            }
        }
        if previous == Behavior::Surprised {
            cues.blink_requests.push((time, BlinkCue::Forced));
        } else if !is_startle {
            cues.blink_requests.push((time, BlinkCue::BehaviorChange));
        }
    }
}

// -------------------------------------------------------------- lip sync ---

struct LipSync {
    open: Envelope,
    form: Spring,
    noise: ValueNoise,
}

const LIP_ATTACK: f32 = 0.035;
const LIP_RELEASE: f32 = 0.11;

impl LipSync {
    fn new(seed: u64) -> Self {
        Self {
            open: Envelope { value: 0.0, attack: LIP_ATTACK, release: LIP_RELEASE },
            form: spring(0.0, 4.0, 1.0),
            noise: ValueNoise::named(seed, "lipsync"),
        }
    }
    fn update(&mut self, c: &Context, v: &mut Values, cues: &mut Cues, ids: &Ids) {
        let dt = c.dt;
        let (target_open, target_form) = if let Some((open, form, _)) = c.inputs.lip_sync {
            (
                if open.is_finite() { clamp(open, 0.0, 1.0) } else { 0.0 },
                if form.is_finite() { clamp(form, -1.0, 1.0) } else { 0.0 },
            )
        } else if c.inputs.is_speaking {
            let t = c.time as f32;
            let burst = self.noise.fbm(t * 6.2, 2);
            let gate = smoothstep(-0.15, 0.25, self.noise.value(t * 0.9 + 40.0));
            (clamp((0.12 + 0.62 * burst.abs()) * gate, 0.0, 1.0), self.noise.value(t * 2.1 + 80.0) * 0.5)
        } else {
            (0.0, 0.0)
        };
        let raw_smoothing = c.inputs.lip_sync.map(|l| l.2).unwrap_or(1.0);
        let smoothing = if raw_smoothing.is_finite() { clamp(raw_smoothing, 0.05, 1.0) } else { 1.0 };
        self.open.attack = LIP_ATTACK * smoothing;
        self.open.release = LIP_RELEASE * smoothing;
        let open = self.open.step(target_open, dt);
        let form = self.form.step(target_form, dt);
        cues.speech_level = target_open;
        v.set(ids.mouth_open, open);
        v.set(ids.mouth_form, form);
    }
}

// --------------------------------------------------------- speech gesture ---

#[derive(Clone, Copy, PartialEq)]
enum GestureKind {
    Nod,
    Beat,
    Inhale,
}

#[derive(Clone, Copy)]
struct Gesture {
    start: f64,
    kind: GestureKind,
    amplitude: f32,
    direction: f32,
}

struct SpeechGesture {
    rng: SeededRandom,
    personality: Personality,
    yaw: ValueNoise,
    roll: ValueNoise,
    pitch: ValueNoise,
    gate: Envelope,
    gestures: Vec<Gesture>,
    was_speaking: bool,
    last_boundary: f64,
    quiet_since: Option<f64>,
    boundary_fired: bool,
    beat_armed: bool,
    last_beat: f64,
    listener_voiced_since: Option<f64>,
    listener_quiet_since: Option<f64>,
    last_nod: f64,
    next_spontaneous_nod: f64,
    nod_count: i64,
}

impl SpeechGesture {
    fn new(seed: u64, personality: Personality) -> Self {
        Self {
            rng: SeededRandom::new(seed, "speech.gesture"),
            personality: personality.sanitized(),
            yaw: ValueNoise::named(seed, "speech.yaw"),
            roll: ValueNoise::named(seed, "speech.roll"),
            pitch: ValueNoise::named(seed, "speech.pitch"),
            gate: Envelope { value: 0.0, attack: 0.3, release: 0.8 },
            gestures: Vec::new(),
            was_speaking: false,
            last_boundary: -f64::MAX,
            quiet_since: None,
            boundary_fired: false,
            beat_armed: true,
            last_beat: -f64::MAX,
            listener_voiced_since: None,
            listener_quiet_since: None,
            last_nod: -f64::MAX,
            next_spontaneous_nod: f64::NAN,
            nod_count: 0,
        }
    }

    fn update(&mut self, c: &Context, v: &mut Values, cues: &mut Cues, ids: &Ids) {
        let time = c.time;
        let speaking = c.inputs.is_speaking;
        let level = cues.speech_level;
        let expressiveness = self.personality.expressiveness;
        if speaking && !self.was_speaking {
            self.utterance_started(time, cues);
        } else if !speaking && self.was_speaking {
            self.utterance_ended(time, cues);
        }
        self.was_speaking = speaking;
        if speaking {
            cues.last_engagement = time;
            self.track_phrases(level, time, cues);
            self.track_beats(level, time);
        } else if c.inputs.effective_behavior() == Behavior::Listening {
            self.track_listening(c.inputs.listener_voice_level, time, cues);
        } else {
            self.listener_voiced_since = None;
            self.listener_quiet_since = None;
        }
        let gate = self.gate.step(if speaking { 1.0 } else { 0.0 }, c.dt);
        if gate > 0.001 {
            let t = time as f32;
            v.add(ids.angle_x, self.yaw.fbm(t * 0.7, 2) * 3.0 * expressiveness * gate);
            v.add(ids.angle_z, self.roll.fbm(t * 0.6 + 11.0, 2) * 1.6 * expressiveness * gate);
            v.add(ids.angle_y, self.pitch.fbm(t * 0.5 + 23.0, 2) * 0.8 * expressiveness * gate);
        }
        self.gestures.retain(|g| !(time - g.start > 1.5));
        for g in self.gestures.clone() {
            self.apply(&g, time - g.start, v, ids);
        }
    }

    fn utterance_started(&mut self, time: f64, cues: &mut Cues) {
        self.last_boundary = time;
        self.quiet_since = None;
        self.boundary_fired = false;
        self.gestures.push(Gesture { start: time, kind: GestureKind::Inhale, amplitude: 0.35, direction: 0.0 });
        if self.rng.chance(0.35 + 0.4 * self.personality.shyness) {
            let side: f32 = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
            let duration = (self.rng.float(0.5, 1.3) * (0.8 + 0.5 * self.personality.shyness)) as f64;
            let tx = side * self.rng.float(0.4, 0.7);
            let ty = self.rng.float(-0.25, 0.3);
            cues.glance_requests.push(Glance { start: time + 0.05, duration, target: [tx, ty], residual_attention: 0.15 });
        }
    }

    fn utterance_ended(&mut self, time: f64, cues: &mut Cues) {
        cues.end_glance_requested = true;
        cues.blink_requests.push((time + 0.05, BlinkCue::UtteranceEnd));
        if self.rng.chance(0.45) {
            let a = self.rng.float(1.2, 2.2);
            self.nod(time + 0.05, a);
        }
    }

    fn track_phrases(&mut self, level: f32, time: f64, cues: &mut Cues) {
        if !(level < 0.08) {
            self.quiet_since = None;
            self.boundary_fired = false;
            return;
        }
        let since = self.quiet_since.unwrap_or(time);
        self.quiet_since = Some(since);
        let boundary_time = since + 0.16;
        if !(!self.boundary_fired && time >= boundary_time && since - self.last_boundary >= 0.8) {
            return;
        }
        self.boundary_fired = true;
        self.last_boundary = boundary_time;
        if self.rng.chance(0.1 + 0.55 * smin(1.0, self.personality.expressiveness)) {
            let a = self.rng.float(1.5, 3.2);
            self.nod(boundary_time, a);
        }
        cues.blink_requests.push((boundary_time, BlinkCue::PhraseBoundary));
        self.gestures.push(Gesture { start: boundary_time, kind: GestureKind::Inhale, amplitude: 0.2, direction: 0.0 });
    }

    fn track_beats(&mut self, level: f32, time: f64) {
        if level < 0.25 {
            self.beat_armed = true;
        } else if self.beat_armed && level > 0.45 && time - self.last_beat > 0.3 {
            self.beat_armed = false;
            self.last_beat = time;
            if self.rng.chance(0.35) {
                let amplitude = self.rng.float(0.6, 1.2);
                let direction = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                self.gestures.push(Gesture { start: time, kind: GestureKind::Beat, amplitude, direction });
            }
        }
    }

    fn track_listening(&mut self, level: Option<f32>, time: f64, cues: &mut Cues) {
        let level = match level {
            Some(l) if l.is_finite() => l,
            _ => {
                if self.next_spontaneous_nod.is_nan() {
                    self.next_spontaneous_nod = time + self.rng.float(1.5, 3.0) as f64;
                }
                if time >= self.next_spontaneous_nod {
                    self.next_spontaneous_nod = time + self.rng.float(3.0, 6.5) as f64;
                    if time - self.last_nod > 1.8 && self.rng.chance(0.55) {
                        let a = self.rng.float(2.0, 3.5);
                        self.nod(time, a);
                    }
                }
                return;
            }
        };
        if level > 0.18 {
            self.listener_voiced_since = Some(self.listener_voiced_since.unwrap_or(time));
            self.listener_quiet_since = None;
            cues.last_engagement = time;
            return;
        }
        let Some(voiced_since) = self.listener_voiced_since else { return };
        let quiet_start = self.listener_quiet_since.unwrap_or(time);
        self.listener_quiet_since = Some(quiet_start);
        if !(time - quiet_start >= 0.25) {
            return;
        }
        self.listener_voiced_since = None;
        let nod_time = quiet_start + 0.25;
        if quiet_start - voiced_since >= 0.7 && nod_time - self.last_nod > 1.8 && self.rng.chance(0.75) {
            let a = self.rng.float(2.0, 3.5);
            self.nod(nod_time, a);
            if self.rng.chance(0.3) {
                let b = self.rng.float(1.4, 2.4);
                self.nod(nod_time + 0.38, b);
            }
        }
    }

    fn nod(&mut self, time: f64, amplitude: f32) {
        self.last_nod = time;
        self.nod_count += 1;
        self.gestures.push(Gesture { start: time, kind: GestureKind::Nod, amplitude, direction: 0.0 });
    }

    fn apply(&self, g: &Gesture, elapsed: f64, v: &mut Values, ids: &Ids) {
        let scale = g.amplitude * self.personality.expressiveness;
        match g.kind {
            GestureKind::Nod => {
                let dip = bump(elapsed, 0.3);
                let rebound = bump(elapsed - 0.3, 0.22);
                v.add(ids.angle_y, -scale * dip + 0.3 * scale * rebound);
            }
            GestureKind::Beat => {
                let pulse = bump(elapsed, 0.22);
                v.add(ids.angle_y, -scale * pulse);
                v.add(ids.angle_x, 0.4 * scale * g.direction * pulse);
            }
            GestureKind::Inhale => {
                let breath = plateau(elapsed, 0.25, 0.05, 0.5);
                v.add(ids.breath, g.amplitude * breath);
                v.add(ids.shoulder_y, 0.12 * g.amplitude * breath);
                v.add(ids.angle_y, 1.2 * scale * breath);
            }
        }
    }
}

// ----------------------------------------------------------------- blink ---

struct Blink {
    rng: SeededRandom,
    personality: Personality,
    next_blink_at: f64,
    blink_started_at: f64,
    blink_depth: f32,
}

const BLINK_CLOSE: f32 = 0.06;
const BLINK_HOLD: f32 = 0.03;
const BLINK_OPEN: f32 = 0.11;
const BLINK_REFRACTORY: f64 = 0.45;

fn blink_rate_multiplier(b: Behavior) -> f32 {
    match b {
        Behavior::Idle => 1.0,
        Behavior::Listening => 1.05,
        Behavior::Thinking => 0.7,
        Behavior::Speaking => 1.0,
        Behavior::Surprised => 0.25,
    }
}

fn blink_probability(cue: BlinkCue) -> f32 {
    match cue {
        BlinkCue::GazeShift(amplitude) => smoothstep(0.25, 0.9, amplitude) * 0.55,
        BlinkCue::PhraseBoundary => 0.25,
        BlinkCue::UtteranceEnd => 0.55,
        BlinkCue::BehaviorChange => 0.45,
        BlinkCue::Forced => 1.0,
    }
}

impl Blink {
    fn new(seed: u64, personality: Personality) -> Self {
        Self {
            rng: SeededRandom::new(seed, "blink"),
            personality: personality.sanitized(),
            next_blink_at: f64::NAN,
            blink_started_at: -f64::MAX,
            blink_depth: 1.0,
        }
    }

    fn update(&mut self, c: &Context, v: &mut Values, cues: &mut Cues, ids: &Ids) {
        let time = c.time;
        if self.next_blink_at.is_nan() || time - self.next_blink_at > 1.0 {
            self.next_blink_at = time + self.rng.float(0.6, 2.0) as f64;
        }
        let requests = std::mem::take(&mut cues.blink_requests);
        for (request_time, cue) in requests {
            let forced = cue == BlinkCue::Forced;
            if !((forced || request_time >= cues.blink_suppressed_until) && request_time - self.blink_started_at >= BLINK_REFRACTORY) {
                continue;
            }
            if self.rng.chance(blink_probability(cue)) {
                // Swift: max(request.time, blinkStartedAt + refractory)
                let at = dmax(request_time, self.blink_started_at + BLINK_REFRACTORY);
                self.start(at, c.inputs.effective_behavior());
            }
        }
        if time >= self.next_blink_at {
            if self.next_blink_at < cues.blink_suppressed_until {
                self.next_blink_at = cues.blink_suppressed_until + self.rng.float(0.05, 0.4) as f64;
            } else {
                let at = self.next_blink_at;
                self.start(at, c.inputs.effective_behavior());
            }
        }
        let elapsed = (time - self.blink_started_at) as f32;
        let closed = if elapsed < 0.0 {
            0.0
        } else if elapsed < BLINK_CLOSE {
            smoothstep(0.0, BLINK_CLOSE, elapsed)
        } else if elapsed < BLINK_CLOSE + BLINK_HOLD {
            1.0
        } else {
            let opening = elapsed - BLINK_CLOSE - BLINK_HOLD;
            1.0 - smoothstep(0.0, BLINK_OPEN, opening)
        };
        let openness = 1.0 - closed * self.blink_depth;
        v.set(ids.eye_left_open, openness);
        v.set(ids.eye_right_open, openness);
    }

    fn start(&mut self, time: f64, behavior: Behavior) {
        self.blink_started_at = time;
        self.blink_depth = if self.rng.chance(0.18) { self.rng.float(0.5, 0.85) } else { 1.0 };
        if self.rng.chance(0.12) {
            self.next_blink_at = time + 0.34;
        } else {
            let rate = smax(0.1, self.personality.blink_rate * blink_rate_multiplier(behavior));
            let interval = self.rng.log_normal(2.8 / rate, 0.6);
            self.next_blink_at = time + clamp(interval, 0.5, 14.0) as f64;
        }
    }
}

// ------------------------------------------------------------------ gaze ---

#[derive(Clone, Copy)]
struct Saccade {
    from: [f32; 2],
    to: [f32; 2],
    start: f64,
    duration: f64,
}

const VESTIBULO_OCULAR_GAIN: f32 = 0.5;
const SACCADE_THRESHOLD: f32 = 0.12;

fn v2add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}
fn v2sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn v2mul(a: [f32; 2], s: f32) -> [f32; 2] {
    [a[0] * s, a[1] * s]
}
fn v2clamp1(a: [f32; 2]) -> [f32; 2] {
    [clamp(a[0], -1.0, 1.0), clamp(a[1], -1.0, 1.0)]
}
fn v2dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    (dx * dx + dy * dy).sqrt()
}
fn v2len(a: [f32; 2]) -> f32 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

struct Gaze {
    rng: SeededRandom,
    personality: Personality,
    head_turn_gain: f32,
    drift_x: ValueNoise,
    drift_y: ValueNoise,
    head: Spring2,
    body: Spring2,
    pursuit: Spring2,
    saccade: Option<Saccade>,
    last_saccade_end: f64,
    next_microsaccade_at: f64,
    last_desired: Option<[f32; 2]>,
    interest: f32,
    last_pointer: Option<[f32; 2]>,
    pointer_still_since: Option<f64>,
    aversion_until: f64,
    aversion_offset: [f32; 2],
    next_aversion_check: f64,
    idle_fixation: [f32; 2],
    idle_fixation_until: f64,
    thinking_fixation: [f32; 2],
    thinking_fixation_until: f64,
    glance: Option<Glance>,
    glance_started: bool,
    known_jump_time: Option<f64>,
}

impl Gaze {
    fn new(seed: u64, personality: Personality, head_turn_gain: f32) -> Self {
        let personality = personality.sanitized();
        Self {
            rng: SeededRandom::new(seed, "gaze"),
            personality,
            head_turn_gain: if head_turn_gain.is_finite() { smax(0.0, head_turn_gain) } else { 1.0 },
            drift_x: ValueNoise::named(seed, "gaze.drift.x"),
            drift_y: ValueNoise::named(seed, "gaze.drift.y"),
            head: Spring2::new(0.7 * personality.responsiveness, 1.05),
            body: Spring2::new(0.45, 1.0),
            pursuit: Spring2::new(4.0, 1.0),
            saccade: None,
            last_saccade_end: -f64::MAX,
            next_microsaccade_at: f64::NAN,
            last_desired: None,
            interest: 0.0,
            last_pointer: None,
            pointer_still_since: None,
            aversion_until: 0.0,
            aversion_offset: [0.0; 2],
            next_aversion_check: 0.0,
            idle_fixation: [0.0; 2],
            idle_fixation_until: -f64::MAX,
            thinking_fixation: [0.0; 2],
            thinking_fixation_until: -f64::MAX,
            glance: None,
            glance_started: false,
            known_jump_time: None,
        }
    }

    /// `glance`'s didSet: a changed value restarts the glance.
    fn set_glance(&mut self, new: Option<Glance>) {
        if new != self.glance {
            self.glance_started = false;
        }
        self.glance = new;
    }

    fn update(&mut self, c: &Context, v: &mut Values, cues: &mut Cues, ids: &Ids) {
        let time = c.time;
        let dt = c.dt;
        let behavior = c.inputs.effective_behavior();
        let pointer = c.inputs.pointer.and_then(|p| {
            if p[0].is_finite() && p[1].is_finite() {
                Some(p)
            } else {
                None
            }
        });
        self.update_interest(pointer, time, dt, cues);
        let attending = pointer.is_some() && self.interest > 0.12;

        if let Some(latest) = cues.glance_requests.last().copied() {
            self.set_glance(Some(latest));
        }
        cues.glance_requests.clear();
        if cues.end_glance_requested {
            if self.glance.is_some() {
                self.known_jump_time = Some(time);
            }
            self.set_glance(None);
            cues.end_glance_requested = false;
        }
        if let Some(active) = self.glance {
            if time >= active.start && !self.glance_started {
                self.glance_started = true;
                self.known_jump_time = Some(active.start);
            }
            if time >= active.start + active.duration {
                self.set_glance(None);
                self.known_jump_time = Some(active.start + active.duration);
            }
        }

        let mut target = self.base_target(behavior, if attending { pointer } else { None }, time, cues);
        if let Some(active) = self.glance {
            if time >= active.start {
                target = v2clamp1(v2add(active.target, v2mul(target, active.residual_attention)));
            }
        }
        let head = self.head.step(v2mul(target, 0.55), dt);
        let desired = v2clamp1(v2sub(target, v2mul(head, VESTIBULO_OCULAR_GAIN)));
        let eyes = self.move_eyes(desired, time, dt, cues);
        let drift = v2mul([self.drift_x.value(time as f32 * 0.9), self.drift_y.value(time as f32 * 0.9 + 31.0)], 0.006);
        let output = v2clamp1(v2add(eyes, drift));

        v.set(ids.eye_ball_x, output[0]);
        v.set(ids.eye_ball_y, output[1]);
        v.add(ids.angle_x, head[0] * 14.0 * self.head_turn_gain);
        if c.inputs.head_pitch.is_none() {
            v.add(ids.angle_y, head[1] * 9.0 * self.head_turn_gain);
        }
        v.add(ids.angle_z, head[0] * 5.2 * self.head_turn_gain);
        let body = self.body.step(head, dt);
        v.add(ids.body_angle_z, body[0] * 8.0);
        v.add(ids.arm_left_angle, -body[0] * 2.2);
        v.add(ids.arm_right_angle, -body[0] * 2.2);
        let extra_turn = self.head_turn_gain - 1.0;
        if extra_turn > 0.0 {
            v.add(ids.body_angle_x, body[0] * 10.0 * extra_turn);
            v.add(ids.body_angle_z, body[0] * 4.0 * extra_turn);
        }
        let lid = if output[1] < 0.0 { 0.3 * output[1] } else { 0.05 * output[1] };
        v.add(ids.eye_left_open, lid);
        v.add(ids.eye_right_open, lid);
        v.add(ids.eyebrow_y, output[1] * 0.25);
    }

    fn update_interest(&mut self, pointer: Option<[f32; 2]>, time: f64, dt: f32, cues: &mut Cues) {
        if let Some(pointer) = pointer {
            if self.last_pointer.is_none() {
                self.interest = smax(self.interest, 0.7);
                cues.last_engagement = time;
            }
            let speed = if dt > 0.0 { v2dist(pointer, self.last_pointer.unwrap_or(pointer)) / dt } else { 0.0 };
            if speed > 0.9 {
                self.pointer_still_since = None;
                self.interest = smin(1.0, self.interest + dt * (6.0 + speed * 2.0));
                cues.last_engagement = time;
            } else if dt > 0.0 {
                if self.pointer_still_since.is_none() {
                    self.pointer_still_since = Some(time);
                }
                let still_for = time - self.pointer_still_since.unwrap_or(time);
                self.interest -= dt * (if still_for > 4.0 { 0.18 } else { 0.03 });
            }
            self.last_pointer = Some(pointer);
        } else {
            self.interest -= dt * 0.8;
            self.last_pointer = None;
            self.pointer_still_since = None;
        }
        self.interest = clamp(self.interest, 0.0, 1.0);
    }

    fn base_target(&mut self, behavior: Behavior, pointer: Option<[f32; 2]>, time: f64, cues: &Cues) -> [f32; 2] {
        if behavior == Behavior::Thinking {
            if time >= self.thinking_fixation_until {
                let x = cues.thinking_side * self.rng.float(0.35, 0.7);
                let y = self.rng.float(0.2, 0.55);
                self.thinking_fixation = [x, y];
                self.thinking_fixation_until = time + self.rng.float(0.7, 2.0) as f64;
            }
            return v2add(self.thinking_fixation, v2mul(pointer.unwrap_or([0.0; 2]), 0.1));
        }
        if let Some(pointer) = pointer {
            if time < self.aversion_until {
                return v2clamp1(v2add(v2mul(pointer, 0.15), self.aversion_offset));
            }
            if time >= self.next_aversion_check {
                self.next_aversion_check = time + self.rng.float(2.6, 6.5) as f64;
                let probability = 0.15 + 0.6 * self.personality.shyness;
                if self.rng.chance(probability) {
                    let d = self.rng.float(0.6, 1.6) * (0.7 + 0.8 * self.personality.shyness);
                    self.aversion_until = time + d as f64;
                    let x = self.rng.float(0.35, 0.75);
                    let sign = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                    let y = self.rng.float(-0.1, 0.45);
                    self.aversion_offset = [x * sign, y];
                }
            }
            return v2mul(v2clamp1(pointer), 0.88);
        }
        if time >= self.idle_fixation_until {
            let x = self.rng.float(-0.35, 0.35);
            let y = self.rng.float(-0.15, 0.25);
            self.idle_fixation = [x, y];
            self.idle_fixation_until = time + self.rng.float(1.2, 3.4) as f64;
        }
        if behavior == Behavior::Listening || behavior == Behavior::Speaking {
            return v2add(v2mul(self.idle_fixation, 0.3), [0.0, 0.04]);
        }
        self.idle_fixation
    }

    fn move_eyes(&mut self, desired: [f32; 2], time: f64, dt: f32, cues: &mut Cues) -> [f32; 2] {
        let out = self.move_eyes_inner(desired, time, dt, cues);
        self.last_desired = Some(desired);
        self.known_jump_time = None;
        out
    }

    fn move_eyes_inner(&mut self, desired: [f32; 2], time: f64, dt: f32, cues: &mut Cues) -> [f32; 2] {
        if let Some(active) = self.saccade {
            if let Some(p) = position(&active, time) {
                return p;
            }
            self.saccade = None;
            self.pursuit.snap(active.to);
            self.last_saccade_end = active.start + active.duration;
        }
        let error = v2dist(desired, self.pursuit.value);
        if error > SACCADE_THRESHOLD && time - self.last_saccade_end > 0.12 {
            let mut onset = time;
            if let Some(known) = self.known_jump_time {
                if known <= time && time - known < smax(dt, 1e-4) as f64 + 1e-6 {
                    onset = known;
                }
            }
            let previous_error = self.last_desired.map(|d| v2dist(d, self.pursuit.value)).unwrap_or(error);
            let jump = self.last_desired.map(|d| v2dist(d, desired)).unwrap_or(f32::MAX);
            if jump < SACCADE_THRESHOLD && previous_error < SACCADE_THRESHOLD && error > previous_error && dt > 0.0 {
                let fraction = (error - SACCADE_THRESHOLD) / (error - previous_error);
                onset = time - (dt * clamp(fraction, 0.0, 1.0)) as f64;
            }
            onset = dmax(onset, self.last_saccade_end + 0.12);
            let from = self.pursuit.value;
            let gain: f32 = if error > 0.35 { 0.92 } else { 1.0 };
            let next = Saccade {
                from,
                to: v2add(from, v2mul(v2sub(desired, from), gain)),
                start: onset,
                duration: (0.025 + 0.085 * error) as f64,
            };
            self.saccade = Some(next);
            cues.blink_requests.push((onset, BlinkCue::GazeShift(error)));
            return position(&next, time).unwrap_or(next.to);
        }
        if self.next_microsaccade_at.is_nan() || time - self.next_microsaccade_at > 1.0 {
            self.next_microsaccade_at = time + self.rng.float(0.5, 1.6) as f64;
        }
        if time >= self.next_microsaccade_at {
            let scheduled = self.next_microsaccade_at;
            self.next_microsaccade_at = scheduled + self.rng.float(0.5, 1.6) as f64;
            if scheduled - self.last_saccade_end > 0.3 {
                let angle = self.rng.float(0.0, 2.0 * SWIFT_PI);
                let size = self.rng.float(0.015, 0.04);
                let from = self.pursuit.value;
                let (sin_angle, cos_angle) = crate::core::sincos(angle);
                let next = Saccade { from, to: v2add(from, v2mul([cos_angle, sin_angle], size)), start: scheduled, duration: 0.02 };
                self.saccade = Some(next);
                return position(&next, time).unwrap_or(next.to);
            }
        }
        self.pursuit.step(desired, dt)
    }
}

fn position(s: &Saccade, time: f64) -> Option<[f32; 2]> {
    let progress = ((time - s.start) / s.duration) as f32;
    if !(progress < 1.0) {
        return None;
    }
    Some(v2add(s.from, v2mul(v2sub(s.to, s.from), minimum_jerk(progress))))
}

// --------------------------------------------------------- face tracking ---

struct FaceTrackingLayer {
    yaw: Spring,
    pitch: Spring,
    roll: Spring,
    left: Spring,
    right: Spring,
    mouth: Spring,
}

fn finite_clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if !v.is_finite() {
        return smin(smax(0.0, lo), hi);
    }
    smin(smax(v, lo), hi)
}

impl FaceTrackingLayer {
    fn new() -> Self {
        Self {
            yaw: spring(0.0, 4.5, 1.05),
            pitch: spring(0.0, 4.0, 1.05),
            roll: spring(0.0, 4.0, 1.05),
            left: spring(0.0, 7.0, 1.0),
            right: spring(0.0, 7.0, 1.0),
            mouth: spring(0.0, 7.0, 1.0),
        }
    }
    fn bias(input: Option<FaceTracking>, blend: f32) -> [f32; 6] {
        let Some(input) = input else { return [0.0; 6] };
        let safe_blend = finite_clamp(blend, 0.0, 1.0);
        let confidence = finite_clamp(input.confidence, 0.0, 1.0);
        let weight = safe_blend * confidence;
        if !(weight > 0.0) {
            return [0.0; 6];
        }
        let yaw = if input.yaw.is_finite() { finite_clamp(input.yaw, -24.0, 24.0) * 0.55 * weight } else { 0.0 };
        let pitch = if input.pitch.is_finite() { finite_clamp(input.pitch, -16.0, 16.0) * 0.45 * weight } else { 0.0 };
        let roll = if input.roll.is_finite() { finite_clamp(input.roll, -18.0, 18.0) * 0.45 * weight } else { 0.0 };
        let left = if input.left_eye.is_finite() {
            finite_clamp((finite_clamp(input.left_eye, 0.0, 1.0) - 0.25) * 3.2, -0.75, 0.18) * weight
        } else {
            0.0
        };
        let right = if input.right_eye.is_finite() {
            finite_clamp((finite_clamp(input.right_eye, 0.0, 1.0) - 0.25) * 3.2, -0.75, 0.18) * weight
        } else {
            0.0
        };
        let mouth = if input.mouth.is_finite() {
            finite_clamp((finite_clamp(input.mouth, 0.0, 1.5) - 0.18) * 1.15, 0.0, 0.55) * weight
        } else {
            0.0
        };
        [yaw, pitch, roll, left, right, mouth]
    }
    fn update(&mut self, c: &Context, v: &mut Values, ids: &Ids) {
        let t = Self::bias(c.inputs.face_tracking, c.inputs.face_tracking_blend);
        let dt = c.dt;
        v.add(ids.angle_x, self.yaw.step(t[0], dt));
        v.add(ids.angle_y, self.pitch.step(t[1], dt));
        v.add(ids.angle_z, self.roll.step(t[2], dt));
        v.add(ids.eye_left_open, self.left.step(t[3], dt));
        v.add(ids.eye_right_open, self.right.step(t[4], dt));
        v.add(ids.mouth_open, self.mouth.step(t[5], dt));
    }
}

// --------------------------------------------------------------- petting ---

struct Petting {
    squash: Spring,
    tilt: Spring,
    sink: Spring,
    warmth: f32,
    hair_impulse: f32,
}

impl Petting {
    fn new() -> Self {
        Self { squash: spring(0.0, 2.8, 0.55), tilt: spring(0.0, 1.6, 0.85), sink: spring(0.0, 2.0, 0.75), warmth: 0.0, hair_impulse: 0.0 }
    }
    fn consume(&mut self) -> f32 {
        let v = self.hair_impulse;
        self.hair_impulse = 0.0;
        v
    }
    fn update(&mut self, c: &Context, v: &mut Values, ids: &Ids) {
        let dt = c.dt;
        let (squash, tilt, sink) = match c.inputs.petting {
            Some((p, vel)) if p[0].is_finite() && p[1].is_finite() && vel[0].is_finite() && vel[1].is_finite() => {
                let speed = (vel[0] * vel[0] + vel[1] * vel[1]).sqrt();
                self.warmth = smin(1.0, self.warmth + (0.6 + speed * 0.5) * dt);
                self.hair_impulse = clamp(vel[0] * 0.4, -1.5, 1.5);
                (
                    0.07 + 0.17 * smin(1.0, speed * 0.6),
                    clamp(p[0] * 8.0 + vel[0] * 0.9, -12.0, 12.0),
                    -0.3 * self.warmth,
                )
            }
            _ => {
                self.hair_impulse = 0.0;
                self.warmth = smax(0.0, self.warmth - dt * 0.7);
                (0.0, 0.0, -0.25 * self.warmth)
            }
        };
        v.add(ids.touch_squash, self.squash.step(squash, dt));
        let tilt_value = self.tilt.step(tilt, dt);
        v.add(ids.angle_z, tilt_value);
        v.add(ids.body_angle_z, tilt_value * 0.35);
        v.add(ids.body_y, self.sink.step(sink, dt));
        v.add(ids.eye_left_open, -0.35 * self.warmth);
        v.add(ids.eye_right_open, -0.35 * self.warmth);
        v.add(ids.eyebrow_y, 0.14 * self.warmth);
        v.add(ids.mouth_form, 0.4 * self.warmth);
    }
}

// ------------------------------------------------------------------- tug ---

struct Pull {
    grab: usize,
    grab_y: usize,
    pull: usize,
    x: usize,
    y: usize,
    grab_value: [f32; 2],
    spring: Spring2,
    forward: Spring,
}

struct Tug {
    pulls: Vec<Pull>,
    lean_spring: Spring,
}

const TUG_HELD: (f32, f32) = (6.0, 0.9);
const TUG_RELEASE: (f32, f32) = (3.2, 0.28);
const TUG_LEAN: f32 = 1.2;
const TUG_FULL_PULL: f32 = 1.2;

impl Tug {
    fn new() -> Self {
        Self { pulls: Vec::new(), lean_spring: spring(0.0, 1.4, 0.8) }
    }

    fn clamped(offset: [f32; 2]) -> [f32; 2] {
        let x = if offset[0].is_finite() { offset[0] } else { 0.0 };
        let y = if offset[1].is_finite() { offset[1] } else { 0.0 };
        [clamp(x, -1.0, 1.0), clamp(y, 0.0, 1.0)]
    }

    fn forward(offset: [f32; 2]) -> f32 {
        let length = v2len(offset);
        if length.is_finite() {
            smin(1.0, length / TUG_FULL_PULL)
        } else {
            0.0
        }
    }

    fn update(&mut self, c: &Context, v: &mut Values, ids: &Ids) {
        let dt = c.dt;
        let tug = c.inputs.tug;
        if let Some(tug) = tug {
            let value = [
                if tug.grab_value[0].is_finite() { clamp(tug.grab_value[0], 0.0, 1.0) } else { 0.0 },
                if tug.grab_value[1].is_finite() { clamp(tug.grab_value[1], 0.0, 1.0) } else { 0.0 },
            ];
            if let Some(index) = self.pulls.iter().position(|pull| pull.grab == tug.grab) {
                self.pulls[index].grab_value = value;
            } else {
                self.pulls.push(Pull {
                    grab: tug.grab,
                    grab_y: tug.grab_y,
                    pull: tug.pull,
                    x: tug.pull_x,
                    y: tug.pull_y,
                    grab_value: value,
                    spring: Spring2::new(TUG_HELD.0, TUG_HELD.1),
                    forward: spring(0.0, TUG_HELD.0, TUG_HELD.1),
                });
            }
        }
        let mut held_x = 0.0f32;
        let old = std::mem::take(&mut self.pulls);
        let mut kept = Vec::with_capacity(old.len());
        for mut pull in old {
            let target: [f32; 2];
            let forward: f32;
            let (frequency, damping): (f32, f32);
            if let Some(tug) = tug {
                if tug.grab == pull.grab {
                    target = Self::clamped(tug.offset);
                    forward = Self::forward(tug.offset);
                    held_x = target[0];
                    (frequency, damping) = TUG_HELD;
                } else {
                    target = [0.0, 0.0];
                    forward = 0.0;
                    (frequency, damping) = TUG_RELEASE;
                }
            } else {
                target = [0.0, 0.0];
                forward = 0.0;
                (frequency, damping) = TUG_RELEASE;
            }
            pull.spring.frequency = frequency;
            pull.spring.damping_ratio = damping;
            pull.forward.frequency = frequency;
            pull.forward.damping_ratio = damping;
            let value = pull.spring.step(target, dt);
            let out = pull.forward.step(forward, dt);
            v.set(pull.grab, pull.grab_value[0]);
            v.set(pull.grab_y, pull.grab_value[1]);
            v.add(pull.pull, smax(0.0, out));
            v.add(pull.x, value[0]);
            v.add(pull.y, value[1]);
            let settled = target == [0.0, 0.0]
                && forward == 0.0
                && v2len(value) < 0.002
                && v2len(pull.spring.velocity) < 0.01
                && out.abs() < 0.002
                && pull.forward.velocity.abs() < 0.01;
            if !settled {
                kept.push(pull);
            }
        }
        self.pulls = kept;
        v.add(ids.body_angle_z, self.lean_spring.step(held_x * TUG_LEAN, dt));
    }
}

// ---------------------------------------------------------------- sneeze ---

const INHALE: f32 = 0.6;
const BURST: f32 = 0.14;
const RECOVERY: f32 = 1.5;

struct Sneeze {
    rng: SeededRandom,
    average_interval: f64,
    next_at: f64,
    started_at: f64,
    manual: bool,
    burst_fired: bool,
    hair_impulse: f32,
}

impl Sneeze {
    fn new(seed: u64, average_interval: f64) -> Self {
        Self {
            rng: SeededRandom::new(seed, "sneeze"),
            average_interval: dmax(10.0, average_interval),
            next_at: f64::NAN,
            started_at: -f64::MAX,
            manual: false,
            burst_fired: false,
            hair_impulse: 0.0,
        }
    }
    fn total() -> f64 {
        (INHALE + BURST + RECOVERY) as f64
    }
    fn is_active(&self, time: f64) -> bool {
        time >= self.started_at && time - self.started_at < Self::total()
    }
    fn consume(&mut self) -> f32 {
        let v = self.hair_impulse;
        self.hair_impulse = 0.0;
        v
    }
    fn schedule_delay(&mut self) -> f64 {
        if !self.average_interval.is_finite() {
            return f64::MAX;
        }
        self.average_interval * self.rng.float(0.55, 1.45) as f64
    }
    fn start(&mut self, time: f64) {
        self.started_at = time;
        self.burst_fired = false;
        self.next_at = time + self.schedule_delay();
    }
    fn update(&mut self, c: &Context, v: &mut Values, ids: &Ids) {
        let time = c.time;
        let total = Self::total();
        let is_sneezing = time - self.started_at < total;
        if self.next_at.is_nan() {
            self.next_at = time + self.schedule_delay();
        }
        if !is_sneezing {
            if self.manual {
                self.start(time);
            } else if self.average_interval.is_finite() && time >= self.next_at {
                self.start(time);
            }
        }
        self.manual = false;
        let phase = (time - self.started_at) as f32;
        if !(phase >= 0.0 && phase < total as f32) {
            return;
        }
        if phase < INHALE {
            let p = smoothstep(0.0, 1.0, phase / INHALE);
            v.add(ids.angle_y, 7.0 * p);
            v.add(ids.eye_left_open, -0.85 * p);
            v.add(ids.eye_right_open, -0.85 * p);
            v.add(ids.mouth_open, 0.3 * p);
            v.add(ids.breath, 0.5 * p);
            v.add(ids.body_y, 0.06 * p);
        } else if phase < INHALE + BURST {
            let q = smoothstep(0.0, 1.0, (phase - INHALE) / BURST);
            if !self.burst_fired {
                self.burst_fired = true;
                let direction: f32 = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                self.hair_impulse = direction * self.rng.float(1.1, 1.6);
            }
            v.add(ids.angle_y, 7.0 - 19.0 * q);
            v.add(ids.eye_left_open, -1.0);
            v.add(ids.eye_right_open, -1.0);
            v.add(ids.mouth_open, 0.3 + 0.65 * q);
            v.add(ids.body_y, 0.06 - 0.3 * q);
            v.add(ids.body_angle_x, 1.2 * q);
        } else {
            let r = smoothstep(0.0, 1.0, (phase - INHALE - BURST) / RECOVERY);
            let lingering = 1.0 - r;
            v.add(ids.angle_y, -12.0 * lingering);
            v.add(ids.eye_left_open, -0.5 * lingering);
            v.add(ids.eye_right_open, -0.5 * lingering);
            v.add(ids.mouth_open, 0.2 * lingering);
            v.add(ids.body_y, -0.24 * lingering);
            v.add(ids.body_angle_x, 1.2 * lingering);
        }
    }
}

// --------------------------------------------------------- micro actions ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicroKind {
    Glance = 0,
    WeightShift = 1,
    Sigh = 2,
    Yawn = 3,
    Doze = 4,
}

struct Spec {
    rate_per_minute: f32,
    refractory: f64,
    minimum_boredom: f64,
    behaviors: &'static [Behavior],
}

fn spec(kind: MicroKind) -> Spec {
    use Behavior::*;
    match kind {
        MicroKind::Glance => Spec { rate_per_minute: 1.6, refractory: 6.0, minimum_boredom: 3.0, behaviors: &[Idle] },
        MicroKind::WeightShift => Spec { rate_per_minute: 2.2, refractory: 8.0, minimum_boredom: 0.0, behaviors: &[Idle, Listening] },
        MicroKind::Sigh => Spec { rate_per_minute: 0.4, refractory: 40.0, minimum_boredom: 20.0, behaviors: &[Idle, Thinking] },
        MicroKind::Yawn => Spec { rate_per_minute: 0.4, refractory: 60.0, minimum_boredom: 45.0, behaviors: &[Idle] },
        MicroKind::Doze => Spec { rate_per_minute: 0.5, refractory: 90.0, minimum_boredom: 90.0, behaviors: &[Idle] },
    }
}

#[derive(Clone, Copy)]
struct Active {
    kind: MicroKind,
    start: f64,
    duration: f64,
    direction: f32,
    amplitude: f32,
    wake_at: f64,
    droop_at_wake: f32,
    cancelled_at: Option<f64>,
    event_fired: bool,
}

struct MicroActions {
    rng: SeededRandom,
    personality: Personality,
    active: Option<Active>,
    next_check: f64,
    last_start: [Option<f64>; 5],
    history: Vec<(MicroKind, f64)>,
    pending: Option<MicroKind>,
}

fn doze_droop(elapsed: f64) -> f32 {
    smoothstep(0.0, 4.5, elapsed as f32)
}

impl MicroActions {
    fn new(seed: u64, personality: Personality) -> Self {
        Self {
            rng: SeededRandom::new(seed, "micro.actions"),
            personality: personality.sanitized(),
            active: None,
            next_check: f64::NAN,
            last_start: [None; 5],
            history: Vec::new(),
            pending: None,
        }
    }

    fn update(&mut self, c: &Context, v: &mut Values, cues: &mut Cues, ids: &Ids) {
        let time = c.time;
        let behavior = c.inputs.effective_behavior();
        if c.inputs.petting.is_some() || behavior != Behavior::Idle {
            cues.last_engagement = time;
        }
        let boredom = time - cues.last_engagement;
        if let Some(mut current) = self.active {
            if current.cancelled_at.is_none() && cues.last_engagement > current.start + 0.05 {
                if current.kind == MicroKind::Doze {
                    if time < current.wake_at {
                        current.droop_at_wake = doze_droop(time - current.start);
                        current.wake_at = time;
                        current.duration = time - current.start + 0.9;
                    }
                } else {
                    current.cancelled_at = Some(time);
                }
                self.active = Some(current);
            }
        }
        if let Some(current) = self.active {
            let end = current.cancelled_at.map(|t| t + 0.3).unwrap_or(current.start + current.duration);
            if time >= end {
                self.active = None;
            }
        }
        if self.active.is_none() && self.pending.is_some() {
            let kind = self.pending.take().unwrap();
            self.start(kind, time, cues);
        } else if self.active.is_none() && !cues.transient_busy {
            if self.next_check.is_nan() || time - self.next_check > 2.0 {
                self.next_check = time + 1.0;
            }
            if time >= self.next_check {
                self.next_check += 1.0;
                self.choose(time, behavior, boredom, cues);
            }
        }
        if let Some(current) = self.active {
            self.apply(current, time, v, cues, ids);
        }
    }

    fn choose(&mut self, time: f64, behavior: Behavior, boredom: f64, cues: &mut Cues) {
        for kind in [MicroKind::Doze, MicroKind::Yawn, MicroKind::Sigh, MicroKind::WeightShift, MicroKind::Glance] {
            let s = spec(kind);
            let last = self.last_start[kind as usize].unwrap_or(-f64::MAX);
            if !(s.behaviors.contains(&behavior) && boredom >= s.minimum_boredom && time - last >= s.refractory) {
                continue;
            }
            let eligibility = if s.minimum_boredom >= 10.0 {
                smoothstep(s.minimum_boredom as f32, (s.minimum_boredom * 2.0) as f32, boredom as f32)
            } else {
                1.0
            };
            let probability = s.rate_per_minute / 60.0 * self.personality.fidget_rate * smax(0.15, eligibility);
            if self.rng.chance(probability) {
                self.start(kind, time, cues);
                return;
            }
        }
    }

    fn start(&mut self, kind: MicroKind, time: f64, cues: &mut Cues) {
        self.last_start[kind as usize] = Some(time);
        self.history.push((kind, time));
        let direction = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
        let mut action = Active {
            kind,
            start: time,
            duration: 0.0,
            direction,
            amplitude: 1.0,
            wake_at: f64::MAX,
            droop_at_wake: 1.0,
            cancelled_at: None,
            event_fired: false,
        };
        match kind {
            MicroKind::Glance => {
                action.duration = self.rng.float(0.7, 1.4) as f64;
                let tx = action.direction * self.rng.float(0.5, 0.85);
                let ty = self.rng.float(-0.2, 0.35);
                cues.glance_requests.push(Glance { start: time, duration: action.duration, target: [tx, ty], residual_attention: 0.05 });
            }
            MicroKind::WeightShift => {
                action.duration = self.rng.float(4.0, 9.0) as f64;
                action.amplitude = self.rng.float(0.8, 1.6) * self.personality.idle_amplitude;
            }
            MicroKind::Sigh => action.duration = 2.4,
            MicroKind::Yawn => action.duration = 3.1,
            MicroKind::Doze => {
                action.wake_at = time + self.rng.float(4.5, 7.0) as f64;
                action.duration = action.wake_at - time + 0.9;
            }
        }
        self.active = Some(action);
    }

    fn apply(&mut self, action: Active, time: f64, v: &mut Values, cues: &mut Cues, ids: &Ids) {
        let elapsed = time - action.start;
        let fade = action.cancelled_at.map(|t| 1.0 - smoothstep(0.0, 0.3, (time - t) as f32)).unwrap_or(1.0);
        let d = action.direction;
        let a = action.amplitude * fade;
        match action.kind {
            MicroKind::Glance => {}
            MicroKind::WeightShift => {
                let anticipation = bump(elapsed, 0.35);
                let settle = plateau(elapsed - 0.25, 0.6, dmax(0.0, action.duration - 1.6), 0.7);
                v.add(ids.body_angle_x, (-0.35 * anticipation + 1.8 * settle) * d * a);
                v.add(ids.body_angle_z, 1.4 * settle * d * a);
                v.add(ids.angle_z, -2.6 * settle * d * a);
                v.add(ids.body_y, -0.03 * settle * a);
            }
            MicroKind::Sigh => {
                let inhale = plateau(elapsed, 0.9, 0.1, 1.3);
                let exhale = plateau(elapsed - 0.9, 0.5, 0.4, 0.6);
                v.add(ids.breath, 0.55 * inhale * a);
                v.add(ids.shoulder_y, (0.2 * inhale - 0.18 * exhale) * a);
                v.add(ids.angle_y, (1.5 * inhale - 3.0 * exhale) * a);
                v.add(ids.eye_left_open, -0.3 * exhale * a);
                v.add(ids.eye_right_open, -0.3 * exhale * a);
                v.add(ids.eyebrow_y, (0.18 * inhale - 0.2 * exhale) * a);
                v.add(ids.mouth_open, 0.08 * exhale * a);
            }
            MicroKind::Yawn => {
                let wide = plateau(elapsed, 1.2, 0.7, 1.0);
                v.add(ids.mouth_open, 0.85 * wide * a);
                v.add(ids.mouth_form, -0.3 * wide * a);
                v.add(ids.eye_left_open, -0.9 * wide * a);
                v.add(ids.eye_right_open, -0.9 * wide * a);
                v.add(ids.eyebrow_y, 0.35 * wide * a);
                v.add(ids.angle_y, 7.0 * wide * a);
                v.add(ids.breath, 0.6 * wide * a);
                v.add(ids.shoulder_y, 0.2 * wide * a);
                v.add(ids.body_y, 0.04 * wide * a);
                if !action.event_fired && elapsed >= 2.9 {
                    if let Some(active) = &mut self.active {
                        active.event_fired = true;
                    }
                    cues.blink_requests.push((action.start + 2.9, BlinkCue::Forced));
                }
            }
            MicroKind::Doze => {
                let droop;
                let mut jolt = 0f32;
                if time < action.wake_at {
                    droop = doze_droop(elapsed);
                } else {
                    let since_wake = time - action.wake_at;
                    droop = action.droop_at_wake * (1.0 - smoothstep(0.0, 0.25, since_wake as f32));
                    jolt = bump(since_wake, 0.6);
                    if !action.event_fired {
                        if let Some(active) = &mut self.active {
                            active.event_fired = true;
                        }
                        cues.hair_impulse += 1.0;
                        cues.blink_requests.push((action.wake_at + 0.3, BlinkCue::Forced));
                    }
                }
                v.add(ids.eye_left_open, -0.75 * droop + 0.15 * jolt);
                v.add(ids.eye_right_open, -0.75 * droop + 0.15 * jolt);
                v.add(ids.eyebrow_y, -0.2 * droop + 0.4 * jolt);
                v.add(ids.angle_y, -9.0 * smoothstep(0.2, 1.0, droop) + 4.0 * jolt);
                v.add(ids.angle_z, 8.5 * d * smoothstep(0.3, 1.0, droop));
                v.add(ids.body_y, -0.04 * droop + 0.05 * jolt);
            }
        }
    }
}

// ------------------------------------------------------------- hair sway ---

struct SwayState {
    channel: SwayChannel,
    position: f32,
    velocity: f32,
    noise: ValueNoise,
}

fn sway_gravity(output: &str) -> f32 {
    match output {
        "hairBackSway" => 0.065,
        "hairFrontSway" => 0.035,
        "neckwearSway" => 0.055,
        "objectsSway" => 0.05,
        "hemSway" => 0.045,
        "tailSway" => 0.035,
        "wingSway" => 0.015,
        _ => 0.0,
    }
}

// ------------------------------------------------------------ controller ---

pub struct Controller {
    ids: Ids,
    cues: Cues,
    breathing: Breathing,
    idle_sway: IdleSway,
    attitude: Attitude,
    lip_sync: LipSync,
    speech: SpeechGesture,
    blink: Blink,
    gaze: Gaze,
    face: FaceTrackingLayer,
    petting: Petting,
    tug: Tug,
    sneeze: Sneeze,
    micro: Option<MicroActions>,
    sway: Vec<SwayState>,
    values: Values,
    last_time: Option<f64>,
    last_head_angle: Option<f32>,
    energy: Envelope,
    energy_initialized: bool,
}

const MAX_DELTA_TIME: f32 = 1.0 / 15.0;

impl Controller {
    pub fn new(descriptors: Vec<Option<(f32, f32, f32)>>, ids: Ids, configuration: &Configuration) -> Self {
        let seed = configuration.seed;
        let personality = configuration.personality.sanitized();
        let sway = configuration
            .sway_channels
            .iter()
            .map(|ch| {
                let mut channel = ch.clone();
                channel.frequency = if ch.frequency.is_finite() { smin(smax(ch.frequency, 0.05), 12.0) } else { 1.0 };
                channel.damping_ratio = if ch.damping_ratio.is_finite() { smin(smax(ch.damping_ratio, 0.0), 2.0) } else { 0.3 };
                channel.head_drive = if ch.head_drive.is_finite() { smin(smax(ch.head_drive, -10.0), 10.0) } else { 0.0 };
                channel.breeze = if ch.breeze.is_finite() { smin(smax(ch.breeze, 0.0), 10.0) } else { 0.0 };
                SwayState {
                    noise: ValueNoise { seed: bitmix(seed ^ hash(&format!("sway.{}", channel.output_name))) },
                    channel,
                    position: 0.0,
                    velocity: 0.0,
                }
            })
            .collect();
        Self {
            ids,
            cues: Cues::new(),
            breathing: Breathing::new(seed),
            idle_sway: IdleSway::new(seed, personality, &ids),
            attitude: Attitude::new(seed, personality),
            lip_sync: LipSync::new(seed),
            speech: SpeechGesture::new(seed, personality),
            blink: Blink::new(seed, personality),
            gaze: Gaze::new(seed, personality, configuration.head_turn_gain),
            face: FaceTrackingLayer::new(),
            petting: Petting::new(),
            tug: Tug::new(),
            sneeze: Sneeze::new(seed, configuration.sneeze_interval),
            micro: configuration.micro_actions_enabled.then(|| MicroActions::new(seed, personality)),
            sway,
            values: Values::new(descriptors),
            last_time: None,
            last_head_angle: None,
            energy: Envelope { value: 0.5, attack: 0.6, release: 1.5 },
            energy_initialized: false,
        }
    }

    /// Appends an unregistered parameter (no descriptor) and returns its index.
    pub fn add_parameter(&mut self) -> usize {
        self.values.add_parameter(None)
    }

    pub fn request_sneeze(&mut self) {
        self.sneeze.manual = true;
    }

    pub fn request_micro_action(&mut self, kind: MicroKind) {
        if let Some(m) = &mut self.micro {
            m.pending = Some(kind);
        }
    }

    pub fn micro_action_history(&self) -> &[(MicroKind, f64)] {
        self.micro.as_ref().map(|m| &m.history[..]).unwrap_or(&[])
    }

    pub fn nod_count(&self) -> i64 {
        self.speech.nod_count
    }

    pub fn applied_behavior(&self) -> Behavior {
        self.attitude.applied
    }

    pub fn update(&mut self, time: f64, raw: Inputs) -> Vec<Option<f32>> {
        let raw_delta = (time - self.last_time.unwrap_or(time)) as f32;
        let dt = clamp(raw_delta, 0.0, MAX_DELTA_TIME);
        if self.last_time.is_none() {
            self.cues.last_engagement = time;
        }
        self.last_time = Some(time);

        let mut inputs = raw;
        let requested = if raw.energy.is_finite() { clamp(raw.energy, 0.0, 1.0) } else { 0.5 };
        if !self.energy_initialized {
            self.energy.value = requested;
            self.energy_initialized = true;
        }
        inputs.energy = self.energy.step(requested, dt);
        let c = Context { time, dt, inputs };
        let ids = self.ids;
        self.values.clear();
        self.cues.transient_busy = self.sneeze.is_active(time);

        let v = &mut self.values;
        let cues = &mut self.cues;
        self.breathing.update(&c, v, &ids);
        self.idle_sway.update(&c, v);
        self.attitude.update(&c, v, cues, &ids);
        self.lip_sync.update(&c, v, cues, &ids);
        self.speech.update(&c, v, cues, &ids);
        self.blink.update(&c, v, cues, &ids);
        self.gaze.update(&c, v, cues, &ids);
        self.face.update(&c, v, &ids);
        self.petting.update(&c, v, &ids);
        self.tug.update(&c, v, &ids);
        self.sneeze.update(&c, v, &ids);
        if let Some(m) = &mut self.micro {
            m.update(&c, v, cues, &ids);
        }

        if let Some(pitch) = c.inputs.head_pitch {
            if pitch.is_finite() {
                v.add(ids.angle_y, pitch);
            }
        }
        let interim = v.resolved();
        let head_angle = interim[ids.angle_z].unwrap_or(0.0) + 0.5 * interim[ids.angle_x].unwrap_or(0.0);
        let head_velocity = match self.last_head_angle {
            Some(last) if dt > 0.0 => (head_angle - last) / dt,
            _ => 0.0,
        };
        self.last_head_angle = Some(head_angle);

        let head_tilt = interim[ids.angle_z].unwrap_or(0.0) + interim[ids.body_angle_z].unwrap_or(0.0) * 0.35;
        let impulse = self.petting.consume() + self.sneeze.consume() + cues.consume_hair_impulse();
        // SwaySimulator.update
        let tilt = if head_tilt.is_finite() { clamp(head_tilt, -25.0, 25.0) } else { 0.0 };
        let t = time as f32;
        for state in &mut self.sway {
            let ch = &state.channel;
            let breeze = state.noise.fbm(t * 0.4, 2) * ch.breeze * 1.4;
            let drive = -head_velocity * 0.045 * ch.head_drive
                + breeze
                + impulse * 0.7
                + tilt * sway_gravity(&ch.output_name);
            sway_step(&mut state.position, &mut state.velocity, ch.frequency, ch.damping_ratio, drive, dt);
            v.add(ch.output, state.position);
        }
        v.resolved()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ids() -> Ids {
        Ids {
            angle_x: 0,
            angle_y: 1,
            angle_z: 2,
            eye_left_open: 3,
            eye_right_open: 4,
            eye_ball_x: 5,
            eye_ball_y: 6,
            mouth_open: 7,
            mouth_form: 8,
            body_angle_x: 9,
            body_angle_z: 10,
            body_y: 11,
            breath: 12,
            shoulder_y: 13,
            arm_left_sway: 14,
            arm_right_sway: 15,
            arm_left_angle: 16,
            arm_right_angle: 17,
            eyebrow_y: 18,
            touch_squash: 19,
        }
    }

    fn blank_inputs() -> Inputs {
        Inputs {
            pointer: None,
            is_speaking: false,
            lip_sync: None,
            petting: None,
            energy: 0.5,
            head_pitch: None,
            face_tracking: None,
            face_tracking_blend: 0.0,
            behavior: Behavior::Idle,
            hesitation: None,
            listener_voice_level: None,
            tug: None,
        }
    }

    #[test]
    fn tug_layer_grips_pulls_and_settles_for_unregistered_ids() {
        let config = Configuration {
            seed: 3,
            sway_channels: Vec::new(),
            sneeze_interval: 240.0,
            personality: Personality {
                hesitation: 0.35,
                responsiveness: 1.0,
                idle_amplitude: 1.0,
                blink_rate: 1.0,
                fidget_rate: 1.0,
                shyness: 0.4,
                expressiveness: 1.0,
            },
            micro_actions_enabled: false,
            head_turn_gain: 1.0,
        };
        let ids = test_ids();
        let mut controller = Controller::new(vec![None; 20], ids, &config);
        // Unregistered cloth ids, like RustMotion adds for ids absent from the table.
        let extra: Vec<usize> = (0..5).map(|_| controller.add_parameter()).collect();
        let make_tug = |grab_value: [f32; 2], offset: [f32; 2]| TugInput {
            grab: extra[0],
            grab_y: extra[1],
            pull: extra[2],
            pull_x: extra[3],
            pull_y: extra[4],
            grab_value,
            offset,
        };
        let mut frame = |time: f64, tug: Option<TugInput>| {
            let mut inputs = blank_inputs();
            inputs.tug = tug;
            controller.update(time, inputs)
        };
        let first = frame(0.0, Some(make_tug([0.25, 0.7], [0.8, -0.6])));
        assert_eq!(first[extra[0]], Some(0.25));
        assert_eq!(first[extra[1]], Some(0.7));
        assert_eq!(first[extra[3]], Some(0.0));
        let mut time = 0.0;
        let mut last = first;
        while time < 1.0 {
            time += 1.0 / 60.0;
            last = frame(time, Some(make_tug([0.25, 0.7], [0.8, -0.6])));
        }
        assert!((last[extra[2]].unwrap() - 1.0 / 1.2).abs() < 0.05);
        assert!((last[extra[3]].unwrap() - 0.8).abs() < 0.05);
        assert_eq!(last[extra[4]], Some(0.0));
        assert!(last[ids.body_angle_z].unwrap() > 0.5);
        // Releasing settles the pull out of the table-written set.
        while time < 5.0 {
            time += 1.0 / 60.0;
            last = frame(time, None);
        }
        assert_eq!(last[extra[0]], None);
        assert_eq!(last[extra[2]], None);
        assert_eq!(last[extra[3]], None);
        assert_eq!(last[extra[4]], None);
    }
}
