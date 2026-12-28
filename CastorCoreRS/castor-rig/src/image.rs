//! `Bitmap` and `FloatPlane` (ArilsRigPortable/Bitmap.swift) with the Swift
//! arithmetic: premultiplied RGBA8, values as byte / 255.

pub type V4 = [f32; 4];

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

/// Allocates a vector fallibly; an allocation failure becomes a panic caught
/// at the FFI boundary as CASTOR_INTERNAL_ERROR instead of aborting the
/// process. Every image-sized (and larger) buffer in castor-rig goes through
/// one of these helpers so `try_reserve` is used consistently.
#[inline]
pub fn alloc_filled<T: Clone>(len: usize, value: T) -> Vec<T> {
    let mut values = Vec::new();
    if values.try_reserve_exact(len).is_err() {
        panic!("castor-rig allocation failed");
    }
    values.resize(len, value);
    values
}

#[inline]
pub fn alloc_with_capacity<T>(capacity: usize) -> Vec<T> {
    let mut values = Vec::new();
    if values.try_reserve_exact(capacity).is_err() {
        panic!("castor-rig allocation failed");
    }
    values
}

#[inline]
pub fn alloc_copy<T: Clone>(source: &[T]) -> Vec<T> {
    let mut values = Vec::new();
    if values.try_reserve_exact(source.len()).is_err() {
        panic!("castor-rig allocation failed");
    }
    values.extend(source.iter().cloned());
    values
}

#[derive(Debug, PartialEq)]
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Clone for Bitmap {
    fn clone(&self) -> Self {
        Self { width: self.width, height: self.height, pixels: alloc_copy(&self.pixels) }
    }
}

impl Bitmap {
    pub fn empty(width: usize, height: usize) -> Self {
        let bytes = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
            .expect("bitmap size overflow");
        Self { width, height, pixels: alloc_filled(bytes, 0) }
    }

    pub fn new(width: usize, height: usize, pixels: Vec<u8>) -> Option<Self> {
        (pixels.len() == width.checked_mul(height)?.checked_mul(4)?).then_some(Self { width, height, pixels })
    }

    pub fn contains(&self, x: i64, y: i64) -> bool {
        x >= 0 && (x as usize) < self.width && y >= 0 && (y as usize) < self.height
    }

    /// Premultiplied RGBA in 0...1; out of bounds is transparent black.
    #[inline(always)]
    pub fn rgba(&self, x: i64, y: i64) -> V4 {
        if !self.contains(x, y) {
            return [0.0; 4];
        }
        let i = (y as usize * self.width + x as usize) * 4;
        [
            self.pixels[i] as f32 / 255.0,
            self.pixels[i + 1] as f32 / 255.0,
            self.pixels[i + 2] as f32 / 255.0,
            self.pixels[i + 3] as f32 / 255.0,
        ]
    }

    /// `Bitmap.downscaled`'s area average onto `new_width` x `new_height`
    /// (the caller picks the size, as Swift does from `maxDimension`).
    pub fn area_downscaled(&self, new_width: usize, new_height: usize) -> Bitmap {
        let mut result = Bitmap::empty(new_width, new_height);
        let (w, h) = (self.width, self.height);
        for y in 0..new_height {
            let sy0 = y * h / new_height;
            let sy1 = (sy0 + 1).max((y + 1) * h / new_height);
            for x in 0..new_width {
                let sx0 = x * w / new_width;
                let sx1 = (sx0 + 1).max((x + 1) * w / new_width);
                let mut sum = [0f32; 4];
                let mut count = 0f32;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let p = self.rgba(sx as i64, sy as i64);
                        for k in 0..4 {
                            sum[k] += p[k];
                        }
                        count += 1.0;
                    }
                }
                let d = smax(1.0, count);
                result.set_rgba(x as i64, y as i64, [sum[0] / d, sum[1] / d, sum[2] / d, sum[3] / d]);
            }
        }
        result
    }

    /// `setRGBA`: clamp to 0...1 and round to bytes.
    #[inline(always)]
    pub fn set_rgba(&mut self, x: i64, y: i64, v: V4) {
        if !self.contains(x, y) {
            return;
        }
        let i = (y as usize * self.width + x as usize) * 4;
        for k in 0..4 {
            let c = v[k].max(0.0).min(1.0);
            self.pixels[i + k] = (c * 255.0 + 0.5) as u8;
        }
    }

    #[inline(always)]
    pub fn alpha(&self, x: i64, y: i64) -> f32 {
        if !self.contains(x, y) {
            return 0.0;
        }
        self.pixels[(y as usize * self.width + x as usize) * 4 + 3] as f32 / 255.0
    }

    /// `scaleAlpha(x:y:by:)`: only shrinks; bytes truncate.
    #[inline(always)]
    pub fn scale_alpha(&mut self, x: i64, y: i64, factor: f32) {
        if !self.contains(x, y) || !(factor < 1.0) {
            return;
        }
        let f = smax(0.0, factor);
        let i = (y as usize * self.width + x as usize) * 4;
        for k in 0..4 {
            self.pixels[i + k] = (self.pixels[i + k] as f32 * f) as u8;
        }
    }

    /// `cropped(to:)` with CGRect bounds.
    pub fn cropped(&self, r: &Rect) -> Bitmap {
        crop_rgba(self.width, self.height, &self.pixels, r)
    }

    /// `Bitmap.luminance`: un-premultiplied luminance in 0...1 (0 when transparent).
    #[inline(always)]
    pub fn luminance(&self, x: i64, y: i64) -> f32 {
        let c = self.rgba(x, y);
        if !(c[3] > 0.001) {
            return 0.0;
        }
        (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]) / c[3]
    }

    /// `Bitmap.saturation`: un-premultiplied HSV saturation in 0...1.
    #[inline(always)]
    pub fn saturation(&self, x: i64, y: i64) -> f32 {
        let c = self.rgba(x, y);
        if !(c[3] > 0.001) {
            return 0.0;
        }
        let (r, g, b) = (c[0] / c[3], c[1] / c[3], c[2] / c[3]);
        let max_c = smax(smax(r, g), b);
        let min_c = smin(smin(r, g), b);
        if !(max_c > 0.001) {
            return 0.0;
        }
        (max_c - min_c) / max_c
    }

    /// Straight RGB when alpha passes `threshold`.
    #[inline(always)]
    pub fn straight_rgb(&self, x: i64, y: i64, threshold: f32) -> Option<[f32; 3]> {
        let p = self.rgba(x, y);
        if !(p[3] > threshold) {
            return None;
        }
        Some([p[0] / p[3], p[1] / p[3], p[2] / p[3]])
    }
}

fn crop_rgba(width: usize, height: usize, pixels: &[u8], r: &Rect) -> Bitmap {
    let min_x = 0i64.max(r.min_x() as i64);
    let min_y = 0i64.max(r.min_y() as i64);
    let max_x = (width as i64).min(r.max_x().ceil() as i64);
    let max_y = (height as i64).min(r.max_y().ceil() as i64);
    if !(max_x > min_x && max_y > min_y) {
        return Bitmap::empty(0, 0);
    }
    let (w, h) = ((max_x - min_x) as usize, (max_y - min_y) as usize);
    let mut out = Bitmap::empty(w, h);
    for y in 0..h {
        let src = ((min_y as usize + y) * width + min_x as usize) * 4;
        out.pixels[y * w * 4..(y + 1) * w * 4].copy_from_slice(&pixels[src..src + w * 4]);
    }
    out
}

/// Read-only view of a `Bitmap` owned by the caller. Used at the C ABI for
/// inputs that are only read during the call, so large images and masks are
/// not copied before extraction.
#[derive(Clone, Copy)]
pub struct BitmapRef<'a> {
    pub width: usize,
    pub height: usize,
    pub pixels: &'a [u8],
}

impl BitmapRef<'_> {
    #[inline(always)]
    pub fn contains(&self, x: i64, y: i64) -> bool {
        x >= 0 && (x as usize) < self.width && y >= 0 && (y as usize) < self.height
    }

    #[inline(always)]
    pub fn rgba(&self, x: i64, y: i64) -> V4 {
        if !self.contains(x, y) {
            return [0.0; 4];
        }
        let i = (y as usize * self.width + x as usize) * 4;
        [
            self.pixels[i] as f32 / 255.0,
            self.pixels[i + 1] as f32 / 255.0,
            self.pixels[i + 2] as f32 / 255.0,
            self.pixels[i + 3] as f32 / 255.0,
        ]
    }

    pub fn cropped(&self, r: &Rect) -> Bitmap {
        crop_rgba(self.width, self.height, self.pixels, r)
    }
}

/// Common read-only pixel access for an owned `Bitmap` and a borrowed
/// `BitmapRef`, so helpers such as `subject_blur` do not need an owned copy.
pub trait BitmapRead {
    fn width(&self) -> usize;
    fn height(&self) -> usize;
    fn pixels(&self) -> &[u8];

    #[inline(always)]
    fn rgba(&self, x: i64, y: i64) -> V4 {
        let (w, h) = (self.width(), self.height());
        if x < 0 || y < 0 || x as usize >= w || y as usize >= h {
            return [0.0; 4];
        }
        let pixels = self.pixels();
        let i = (y as usize * w + x as usize) * 4;
        [
            pixels[i] as f32 / 255.0,
            pixels[i + 1] as f32 / 255.0,
            pixels[i + 2] as f32 / 255.0,
            pixels[i + 3] as f32 / 255.0,
        ]
    }
}

impl BitmapRead for Bitmap {
    #[inline(always)]
    fn width(&self) -> usize { self.width }
    #[inline(always)]
    fn height(&self) -> usize { self.height }
    #[inline(always)]
    fn pixels(&self) -> &[u8] { &self.pixels }
}

impl BitmapRead for BitmapRef<'_> {
    #[inline(always)]
    fn width(&self) -> usize { self.width }
    #[inline(always)]
    fn height(&self) -> usize { self.height }
    #[inline(always)]
    fn pixels(&self) -> &[u8] { self.pixels }
}

#[derive(Debug, PartialEq)]
pub struct FloatPlane {
    pub width: usize,
    pub height: usize,
    pub values: Vec<f32>,
}

impl Clone for FloatPlane {
    fn clone(&self) -> Self {
        Self { width: self.width, height: self.height, values: alloc_copy(&self.values) }
    }
}

impl FloatPlane {
    pub fn filled(width: usize, height: usize, fill: f32) -> Self {
        let count = width.checked_mul(height).expect("plane size overflow");
        Self { width, height, values: alloc_filled(count, fill) }
    }

    #[inline(always)]
    pub fn get(&self, x: i64, y: i64) -> f32 {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return 0.0;
        }
        self.values[y as usize * self.width + x as usize]
    }

    #[inline(always)]
    pub fn set(&mut self, x: i64, y: i64, v: f32) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        self.values[y as usize * self.width + x as usize] = v;
    }

    /// `sample(u:v:)`: bilinear in normalized coordinates.
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        if self.width == 0 || self.height == 0 {
            return 0.0;
        }
        let w = self.width as i64;
        let h = self.height as i64;
        let x = smin(smax(u, 0.0), 1.0) * (w - 1) as f32;
        let y = smin(smax(v, 0.0), 1.0) * (h - 1) as f32;
        let x0 = x.floor() as i64;
        let y0 = y.floor() as i64;
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let top = self.get(x0, y0) + (self.get(x1, y0) - self.get(x0, y0)) * fx;
        let bottom_left = self.get(x0, y1);
        let bottom_right = self.get(x1, y1);
        let bottom = bottom_left + (bottom_right - bottom_left) * fx;
        top + (bottom - top) * fy
    }

    pub fn resized(&self, width: usize, height: usize) -> FloatPlane {
        if width == 0 || height == 0 {
            return FloatPlane::filled(0, 0, 0.0);
        }
        if self.width == width && self.height == height {
            return self.clone();
        }
        let mut result = FloatPlane::filled(width, height, 0.0);
        for y in 0..height {
            let v = if height > 1 { y as f32 / (height - 1) as f32 } else { 0.0 };
            for x in 0..width {
                let u = if width > 1 { x as f32 / (width - 1) as f32 } else { 0.0 };
                result.values[y * width + x] = self.sample(u, v);
            }
        }
        result
    }
}

/// Read-only view of a `FloatPlane` owned by the caller.
#[derive(Clone, Copy)]
pub struct FloatPlaneRef<'a> {
    pub width: usize,
    pub height: usize,
    pub values: &'a [f32],
}

impl FloatPlaneRef<'_> {
    #[inline(always)]
    pub fn get(&self, x: i64, y: i64) -> f32 {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return 0.0;
        }
        self.values[y as usize * self.width + x as usize]
    }

    /// `sample(u:v:)`: bilinear in normalized coordinates.
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        if self.width == 0 || self.height == 0 {
            return 0.0;
        }
        let w = self.width as i64;
        let h = self.height as i64;
        let x = smin(smax(u, 0.0), 1.0) * (w - 1) as f32;
        let y = smin(smax(v, 0.0), 1.0) * (h - 1) as f32;
        let x0 = x.floor() as i64;
        let y0 = y.floor() as i64;
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let top = self.get(x0, y0) + (self.get(x1, y0) - self.get(x0, y0)) * fx;
        let bottom_left = self.get(x0, y1);
        let bottom_right = self.get(x1, y1);
        let bottom = bottom_left + (bottom_right - bottom_left) * fx;
        top + (bottom - top) * fy
    }
}

#[inline(always)]
pub fn dmin(x: f64, y: f64) -> f64 {
    if y < x {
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

/// `CGRect` stored as origin and size (Double) with CoreGraphics' accessors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// CoreGraphics and swift-corelibs-foundation round the middle and the
/// intersection of a CGRect differently in the last bit. Follow the one that
/// Swift uses on this platform.
const APPLE_RECTS: bool = cfg!(target_vendor = "apple");

fn middle(apple: bool, start: f64, length: f64) -> f64 {
    if apple {
        start + length / 2.0
    } else {
        (start + (start + length)) * 0.5
    }
}

/// Length of `low..high`, the overlap of two spans given as (start, length).
fn overlap(apple: bool, low: f64, high: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let covers = |s: (f64, f64)| low == s.0 && high == s.0 + s.1;
    if !apple && covers(a) {
        a.1
    } else if !apple && covers(b) {
        b.1
    } else {
        high - low
    }
}

impl Rect {
    pub fn is_null(&self) -> bool {
        self.x.is_infinite() || self.y.is_infinite()
    }
    fn standardized(&self) -> Rect {
        let (x, w) = if self.w < 0.0 { (self.x + self.w, -self.w) } else { (self.x, self.w) };
        let (y, h) = if self.h < 0.0 { (self.y + self.h, -self.h) } else { (self.y, self.h) };
        Rect { x, y, w, h }
    }
    pub fn min_x(&self) -> f64 {
        self.standardized().x
    }
    pub fn min_y(&self) -> f64 {
        self.standardized().y
    }
    pub fn max_x(&self) -> f64 {
        let s = self.standardized();
        s.x + s.w
    }
    pub fn max_y(&self) -> f64 {
        let s = self.standardized();
        s.y + s.h
    }
    pub fn mid_x(&self) -> f64 {
        let s = self.standardized();
        middle(APPLE_RECTS, s.x, s.w)
    }
    pub fn mid_y(&self) -> f64 {
        let s = self.standardized();
        middle(APPLE_RECTS, s.y, s.h)
    }
    pub fn width(&self) -> f64 {
        self.w.abs()
    }
    pub fn height(&self) -> f64 {
        self.h.abs()
    }
    pub fn contains(&self, px: f64, py: f64) -> bool {
        if self.is_null() {
            return false;
        }
        px >= self.min_x() && px < self.max_x() && py >= self.min_y() && py < self.max_y()
    }
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_null() {
            return *other;
        }
        if other.is_null() {
            return *self;
        }
        let x0 = dmin(self.min_x(), other.min_x());
        let y0 = dmin(self.min_y(), other.min_y());
        let x1 = dmax(self.max_x(), other.max_x());
        let y1 = dmax(self.max_y(), other.max_y());
        Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }
    pub fn null() -> Rect {
        Rect { x: f64::INFINITY, y: f64::INFINITY, w: 0.0, h: 0.0 }
    }
    pub fn is_empty(&self) -> bool {
        self.is_null() || self.w == 0.0 || self.h == 0.0
    }
    pub fn intersection(&self, other: &Rect) -> Rect {
        if self.is_null() || other.is_null() {
            return Rect::null();
        }
        let x0 = dmax(self.min_x(), other.min_x());
        let y0 = dmax(self.min_y(), other.min_y());
        let x1 = dmin(self.max_x(), other.max_x());
        let y1 = dmin(self.max_y(), other.max_y());
        if x1 < x0 || y1 < y0 {
            return Rect::null();
        }
        let (a, b) = (self.standardized(), other.standardized());
        Rect {
            x: x0,
            y: y0,
            w: overlap(APPLE_RECTS, x0, x1, (a.x, a.w), (b.x, b.w)),
            h: overlap(APPLE_RECTS, y0, y1, (a.y, a.h), (b.y, b.h)),
        }
    }
    pub fn offset(&self, dx: f64, dy: f64) -> Rect {
        if self.is_null() {
            return *self;
        }
        Rect { x: self.x + dx, y: self.y + dy, w: self.w, h: self.h }
    }
    pub fn inset(&self, dx: f64, dy: f64) -> Rect {
        let s = self.standardized();
        let r = Rect { x: s.x + dx, y: s.y + dy, w: s.w - 2.0 * dx, h: s.h - 2.0 * dy };
        if r.w < 0.0 || r.h < 0.0 {
            return Rect { x: f64::INFINITY, y: f64::INFINITY, w: 0.0, h: 0.0 };
        }
        r
    }
}

#[cfg(test)]
mod rect_tests {
    use super::*;

    /// An eye box from the Windows check: Swift there keeps the box's own
    /// width, while CoreGraphics subtracts the edges and lands two bits lower.
    #[test]
    fn overlap_follows_each_foundation() {
        let (x, w) = (f64::from_bits(4637809175045326984), f64::from_bits(4631671372728152274));
        let image = (0.0, 1000.0);
        assert_eq!(overlap(false, x, x + w, (x, w), image), w);
        assert_eq!(overlap(false, x, x + w, image, (x, w)), w);
        assert_eq!(overlap(true, x, x + w, (x, w), image).to_bits(), 4631671372728152272);
        // A clipped span is the difference of its edges on both.
        for apple in [true, false] {
            assert_eq!(overlap(apple, 0.0, 7.5, (-2.0, 9.5), (0.0, 20.0)), 7.5);
        }
    }

    #[test]
    fn middle_follows_each_foundation() {
        let (x, w) = (0.1, 0.7);
        assert_eq!(middle(true, x, w), x + w / 2.0);
        assert_eq!(middle(false, x, w), (x + (x + w)) * 0.5);
    }
}
