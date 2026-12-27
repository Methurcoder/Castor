//! ArilsCore pieces the motion layers use: BitMix, SeededRandom, ValueNoise1D,
//! AttackReleaseEnvelope, Interpolation and ParameterValues. Every operation
//! keeps the Swift order; `cos`/`sin` are separate libm calls (see `trig`).

pub const SWIFT_PI: f32 = f32::from_bits(0x4049_0FDA);

/// Swift's `min(x, y)`: `y < x ? y : x`.
#[inline(always)]
pub fn smin(x: f32, y: f32) -> f32 {
    if y < x {
        y
    } else {
        x
    }
}

/// Swift's `max(x, y)`: `y >= x ? y : x`.
#[inline(always)]
pub fn smax(x: f32, y: f32) -> f32 {
    if y >= x {
        y
    } else {
        x
    }
}

#[inline(always)]
pub fn dmax(x: f64, y: f64) -> f64 {
    if y >= x {
        y
    } else {
        x
    }
}

#[inline(always)]
pub fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    smin(smax(v, lo), hi)
}

#[inline(always)]
pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if !(e1 > e0) {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Whether Swift is running the unoptimized (Debug) math that calls `sin` and
/// `cos` separately. Defaults to this Rust build's configuration; the Release
/// static library is used by Debug Swift callers after they set it through
/// `castor_core_set_swift_debug_math(1)`.
pub static DEBUG_MATH: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(cfg!(debug_assertions));

/// Paired sine and cosine as Swift computes it in the active configuration:
/// optimized Swift on Apple fuses a `cos(x)`/`sin(x)` pair into
/// `__sincosf_stret`, while Debug Swift calls them separately. `(sin, cos)`.
#[inline(always)]
pub fn sincos(x: f32) -> (f32, f32) {
    #[cfg(target_vendor = "apple")]
    if !DEBUG_MATH.load(std::sync::atomic::Ordering::Relaxed) {
        #[repr(C)]
        struct Float2 {
            sin: f32,
            cos: f32,
        }
        extern "C" {
            fn __sincosf_stret(x: f32) -> Float2;
        }
        // SAFETY: plain C call with a float argument and two-float result.
        let r = unsafe { __sincosf_stret(x) };
        return (r.sin, r.cos);
    }
    (trig::sin(x), trig::cos(x))
}

/// Separate libm calls: LLVM would otherwise merge a cos and sin of one
/// angle into `sincos`, which differs in the last bit for some inputs.
pub mod trig {
    #[inline(always)]
    pub fn cos(x: f32) -> f32 {
        std::hint::black_box(x).cos()
    }
    #[inline(always)]
    pub fn sin(x: f32) -> f32 {
        std::hint::black_box(x).sin()
    }
    #[inline(always)]
    pub fn sin64(x: f64) -> f64 {
        std::hint::black_box(x).sin()
    }
}

pub fn bitmix(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub fn unit_from_hash(value: u64) -> f32 {
    (bitmix(value) >> 40) as f32 * (1.0 / (1u32 << 24) as f32)
}

/// FNV-1a over UTF-8 bytes (`BitMix.hash`).
pub fn hash(s: &str) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

#[derive(Clone, Debug)]
pub struct SeededRandom {
    state: u64,
}

impl SeededRandom {
    pub fn new(seed: u64, stream: &str) -> Self {
        Self { state: bitmix(seed ^ hash(stream)) }
    }
    pub fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        bitmix(self.state)
    }
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 * (1.0 / (1u32 << 24) as f32)
    }
    pub fn float(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
    /// `normal()`: Box–Muller.
    pub fn normal(&mut self) -> f32 {
        let u1 = smax(self.unit(), 1e-7);
        let u2 = self.unit();
        (-2.0 * u1.ln()).sqrt() * trig::cos(2.0 * SWIFT_PI * u2)
    }
    pub fn log_normal(&mut self, median: f32, sigma: f32) -> f32 {
        median * (sigma * self.normal()).exp()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ValueNoise {
    pub seed: u64,
}

impl ValueNoise {
    pub fn named(seed: u64, name: &str) -> Self {
        Self { seed: bitmix(seed ^ hash(name)) }
    }
    fn lattice(&self, index: i64) -> f32 {
        unit_from_hash(self.seed ^ index as u64) * 2.0 - 1.0
    }
    pub fn value(&self, t: f32) -> f32 {
        let floor_t = t.floor();
        let i = floor_t as i64;
        let f = t - floor_t;
        let a = self.lattice(i);
        let b = self.lattice(i.wrapping_add(1));
        let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        a + (b - a) * u
    }
    pub fn fbm(&self, t: f32, octaves: i64) -> f32 {
        let (mut amplitude, mut frequency, mut sum, mut norm) = (1f32, 1f32, 0f32, 0f32);
        for octave in 0..octaves.max(1) {
            let shifted = ValueNoise { seed: self.seed.wrapping_add((octave as u64).wrapping_mul(0x9E37)) };
            sum += shifted.value(t * frequency) * amplitude;
            norm += amplitude;
            amplitude *= 0.5;
            frequency *= 2.0;
        }
        if norm > 0.0 {
            sum / norm
        } else {
            0.0
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Envelope {
    pub value: f32,
    pub attack: f32,
    pub release: f32,
}

impl Envelope {
    pub fn step(&mut self, target: f32, dt: f32) -> f32 {
        if !(dt > 0.0) {
            return self.value;
        }
        let tau = if target > self.value { self.attack } else { self.release };
        if !(tau > 0.0) {
            self.value = target;
            return self.value;
        }
        let coefficient = 1.0 - (-dt / tau).exp();
        self.value += (target - self.value) * coefficient;
        self.value
    }
}

/// `ParameterValues` over a fixed parameter table. Index `i` is one id.
#[derive(Clone, Debug)]
pub struct Values {
    /// (minimum, maximum, default) for ids that have a descriptor.
    pub descriptors: Vec<Option<(f32, f32, f32)>>,
    additions: Vec<Option<f32>>,
    overrides: Vec<Option<f32>>,
}

impl Values {
    pub fn new(descriptors: Vec<Option<(f32, f32, f32)>>) -> Self {
        let n = descriptors.len();
        Self { descriptors, additions: vec![None; n], overrides: vec![None; n] }
    }
    pub fn clear(&mut self) {
        self.additions.iter_mut().for_each(|v| *v = None);
        self.overrides.iter_mut().for_each(|v| *v = None);
    }
    /// Appends a parameter table entry (unregistered when descriptor is None).
    pub fn add_parameter(&mut self, descriptor: Option<(f32, f32, f32)>) -> usize {
        self.descriptors.push(descriptor);
        self.additions.push(None);
        self.overrides.push(None);
        self.descriptors.len() - 1
    }
    pub fn add(&mut self, id: usize, delta: f32) {
        if !delta.is_finite() {
            return;
        }
        let accumulated = self.additions[id].unwrap_or(0.0) + delta;
        if !accumulated.is_finite() {
            return;
        }
        self.additions[id] = Some(accumulated);
    }
    pub fn set(&mut self, id: usize, value: f32) {
        if !value.is_finite() {
            return;
        }
        self.overrides[id] = Some(value);
    }
    /// `resolved()`: Some(value) for every id Swift's dictionary would contain.
    pub fn resolved(&self) -> Vec<Option<f32>> {
        (0..self.descriptors.len())
            .map(|id| {
                let additions = self.additions[id];
                if let Some((lo, hi, default)) = self.descriptors[id] {
                    let base = self.overrides[id].unwrap_or(default);
                    let combined = base + additions.unwrap_or(0.0);
                    Some(smin(smax(if combined.is_finite() { combined } else { default }, lo), hi))
                } else if let Some(value) = self.overrides[id] {
                    let combined = value + additions.unwrap_or(0.0);
                    Some(if combined.is_finite() { combined } else { value })
                } else {
                    additions
                }
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spring2 {
    pub value: [f32; 2],
    pub velocity: [f32; 2],
    pub frequency: f32,
    pub damping_ratio: f32,
}

impl Spring2 {
    pub fn new(frequency: f32, damping_ratio: f32) -> Self {
        Self { value: [0.0; 2], velocity: [0.0; 2], frequency, damping_ratio }
    }
    pub fn step(&mut self, target: [f32; 2], dt: f32) -> [f32; 2] {
        crate::spring2_step(&mut self.value, &mut self.velocity, self.frequency, self.damping_ratio, target, dt);
        self.value
    }
    pub fn snap(&mut self, v: [f32; 2]) {
        self.value = v;
        self.velocity = [0.0; 2];
    }
}
