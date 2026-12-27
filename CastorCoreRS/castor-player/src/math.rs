//! Float helpers that reproduce the Swift arithmetic bit for bit.
//!
//! * `smin`/`smax` follow Swift's `min(x, y)` / `max(x, y)`.
//! * Matrix-vector products follow the platform's Swift: Apple's `simd`
//!   (fused multiply-add per column, seen in the generated arm64 code) or
//!   ArilsCore's `PortableSIMD` elsewhere (plain multiply then add).
//! * `SWIFT_PI` is Swift's `Float.pi`, rounded toward zero.

pub const SWIFT_PI: f32 = f32::from_bits(0x4049_0FDA);

/// `cos` and `sin` as two separate libm calls. LLVM otherwise merges a cos
/// and a sin of the same angle into one `sincos` call, whose results differ
/// from `cosf`/`sinf` in the last bit for about 1-2% of inputs. Swift on
/// Windows and unoptimized Swift call them separately.
#[inline(always)]
pub fn cos(x: f32) -> f32 {
    std::hint::black_box(x).cos()
}

#[inline(always)]
pub fn sin(x: f32) -> f32 {
    std::hint::black_box(x).sin()
}

/// Whether Swift is running the unoptimized (Debug) math that calls `sin` and
/// `cos` separately. Defaults to this Rust build's own configuration; the
/// static library is always compiled in Release, so a Debug Swift caller sets
/// it through `castor_core_set_swift_debug_math(1)` before evaluating rigs.
pub static DEBUG_MATH: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(cfg!(debug_assertions));

/// Paired sine and cosine as Swift computes it in the active configuration:
/// optimized Swift on Apple fuses a `cos(x)`/`sin(x)` pair into
/// `__sincosf_stret`, while Debug Swift calls them separately. `(sin, cos)`.
#[inline(always)]
pub fn sincos(x: f32) -> (f32, f32) {
    #[cfg(target_vendor = "apple")]
    if !DEBUG_MATH.load(std::sync::atomic::Ordering::Relaxed) {
        // Apple's libm entry point LLVM calls for a fused sin/cos pair
        // (`__sincosf_stret`, whose Mach-O symbol has the usual leading `_`).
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
    (sin(x), cos(x))
}

/// `exp` as Swift's `Foundation.exp(Float)` (a separate `expf` call).
#[inline(always)]
pub fn exp(x: f32) -> f32 {
    std::hint::black_box(x).exp()
}

#[inline(always)]
pub fn smin(x: f32, y: f32) -> f32 {
    if y < x {
        y
    } else {
        x
    }
}

#[inline(always)]
pub fn smax(x: f32, y: f32) -> f32 {
    if y >= x {
        y
    } else {
        x
    }
}

#[inline(always)]
pub fn smin_f64(x: f64, y: f64) -> f64 {
    if y < x {
        y
    } else {
        x
    }
}

#[inline(always)]
pub fn smax_f64(x: f64, y: f64) -> f64 {
    if y >= x {
        y
    } else {
        x
    }
}

/// `Interpolation.clamp(value, lower...upper)`.
#[inline(always)]
pub fn clamp(value: f32, lower: f32, upper: f32) -> f32 {
    smin(smax(value, lower), upper)
}

/// `Interpolation.smoothstep`.
#[inline(always)]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if !(edge1 > edge0) {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub type V2 = [f32; 2];
pub type V3 = [f32; 3];

#[inline(always)]
pub fn add2(a: V2, b: V2) -> V2 {
    [a[0] + b[0], a[1] + b[1]]
}
#[inline(always)]
pub fn sub2(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}
#[inline(always)]
pub fn mul2(a: V2, s: f32) -> V2 {
    [a[0] * s, a[1] * s]
}
#[inline(always)]
pub fn add3(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline(always)]
pub fn sub3(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline(always)]
pub fn mul3(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// `simd_distance_squared` for two-component vectors: `dx*dx + dy*dy`.
#[inline(always)]
pub fn distance_squared2(a: V2, b: V2) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

/// Column-major 3x3 matrix, like `simd_float3x3`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3 {
    pub c: [V3; 3],
}

impl Mat3 {
    pub const IDENTITY: Mat3 = Mat3 { c: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };

    pub fn from_columns(c0: V3, c1: V3, c2: V3) -> Mat3 {
        Mat3 { c: [c0, c1, c2] }
    }

    /// `m * v`.
    #[inline(always)]
    pub fn mul_vec(&self, v: V3) -> V3 {
        let mut r = [0f32; 3];
        for k in 0..3 {
            r[k] = column_dot(self.c[0][k], self.c[1][k], self.c[2][k], v);
        }
        r
    }

    /// `a * b`.
    #[inline(always)]
    pub fn mul(&self, b: &Mat3) -> Mat3 {
        Mat3 { c: [self.mul_vec(b.c[0]), self.mul_vec(b.c[1]), self.mul_vec(b.c[2])] }
    }
}

/// One row of `c0 * v.x + c1 * v.y + c2 * v.z`.
#[cfg(target_vendor = "apple")]
#[inline(always)]
fn column_dot(a: f32, b: f32, c: f32, v: V3) -> f32 {
    // fmul, fmla, fmla — Apple simd's matrix product.
    let r = a * v[0];
    let r = b.mul_add(v[1], r);
    c.mul_add(v[2], r)
}

#[cfg(not(target_vendor = "apple"))]
#[inline(always)]
fn column_dot(a: f32, b: f32, c: f32, v: V3) -> f32 {
    // ArilsCore PortableSIMD: m.columns.0 * v.x + m.columns.1 * v.y + m.columns.2 * v.z
    a * v[0] + b * v[1] + c * v[2]
}

pub fn translation(t: V2) -> Mat3 {
    Mat3::from_columns([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [t[0], t[1], 1.0])
}

pub fn rotation(radians: f32) -> Mat3 {
    let (s, c) = sincos(radians);
    Mat3::from_columns([c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0])
}

pub fn scale(factors: V2) -> Mat3 {
    Mat3::from_columns([factors[0], 0.0, 0.0], [0.0, factors[1], 0.0], [0.0, 0.0, 1.0])
}

/// `translation(pivot) * transform * translation(-pivot)`.
pub fn about_pivot(pivot: V2, transform: &Mat3) -> Mat3 {
    translation(pivot).mul(transform).mul(&translation([-pivot[0], -pivot[1]]))
}

pub fn apply(m: &Mat3, p: V2) -> V2 {
    let t = m.mul_vec([p[0], p[1], 1.0]);
    [t[0], t[1]]
}

/// `CGRect` as stored (origin and size in `Double`), with CoreGraphics'
/// standardized accessors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn min_x(&self) -> f64 {
        smin_f64(self.x, self.x + self.w)
    }
    pub fn max_x(&self) -> f64 {
        smax_f64(self.x, self.x + self.w)
    }
    pub fn min_y(&self) -> f64 {
        smin_f64(self.y, self.y + self.h)
    }
    pub fn max_y(&self) -> f64 {
        smax_f64(self.y, self.y + self.h)
    }
    pub fn width(&self) -> f64 {
        self.w.abs()
    }
    pub fn height(&self) -> f64 {
        self.h.abs()
    }
}
