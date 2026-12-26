//! CPU rasterizer for the desktop pet.
//!
//! A port of `PetTexture` (`PixelBuffers.swift`) and the drawing half of
//! `PetPlayer` (`PetPlayer.swift`) in `CastorDesktop/Sources/PetRuntime`.
//! Every floating-point operation keeps the Swift order, and `min`/`max`
//! follow Swift's definitions, so both backends write the same bytes.

/// Swift's `min(x, y)`: `y < x ? y : x`.
#[inline(always)]
fn smin(x: f32, y: f32) -> f32 {
    if y < x {
        y
    } else {
        x
    }
}

/// Swift's `max(x, y)`: `y >= x ? y : x`.
#[inline(always)]
fn smax(x: f32, y: f32) -> f32 {
    if y >= x {
        y
    } else {
        x
    }
}

/// Swift's variadic `min(x, y, z)`.
#[inline(always)]
fn smin3(x: f32, y: f32, z: f32) -> f32 {
    smin(smin(x, y), z)
}

#[inline(always)]
fn smax3(x: f32, y: f32, z: f32) -> f32 {
    smax(smax(x, y), z)
}

type V4 = [f32; 4];

#[inline(always)]
fn mul4(a: V4, s: f32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

#[inline(always)]
fn add4(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// A part texture: premultiplied RGBA floats, row-major, top-down.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    width: usize,
    height: usize,
    pixels: Vec<f32>,
}

impl Texture {
    /// `pixels` holds 4 premultiplied floats per pixel.
    pub fn new(width: usize, height: usize, pixels: Vec<f32>) -> Option<Self> {
        if width == 0 || height == 0 || pixels.len() / 4 / height < width {
            return None;
        }
        Some(Self { width, height, pixels })
    }

    /// Straight-alpha RGBA bytes (as decoded from a PNG), premultiplied the
    /// way `PetTexture(png:)` does.
    pub fn from_rgba8(width: usize, height: usize, rgba: &[u8]) -> Option<Self> {
        let count = width.checked_mul(height)?;
        if rgba.len() < count.checked_mul(4)? {
            return None;
        }
        let mut pixels = vec![0f32; count * 4];
        for i in 0..count {
            let a = rgba[i * 4 + 3] as f32 / 255.0;
            pixels[i * 4] = rgba[i * 4] as f32 / 255.0 * a;
            pixels[i * 4 + 1] = rgba[i * 4 + 1] as f32 / 255.0 * a;
            pixels[i * 4 + 2] = rgba[i * 4 + 2] as f32 / 255.0 * a;
            pixels[i * 4 + 3] = a;
        }
        Self::new(width, height, pixels)
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn pixels(&self) -> &[f32] {
        &self.pixels
    }

    /// Box-filtered reduction by an integer factor (no mipmaps on the CPU path).
    pub fn reduced(&self, factor: usize) -> Texture {
        if factor <= 1 || self.width < factor || self.height < factor {
            return self.clone();
        }
        let w = self.width / factor;
        let h = self.height / factor;
        let mut out = vec![0f32; w * h * 4];
        let norm = 1.0 / (factor * factor) as f32;
        for y in 0..h {
            for x in 0..w {
                let mut sum: V4 = [0.0; 4];
                for dy in 0..factor {
                    let row = (y * factor + dy) * self.width;
                    for dx in 0..factor {
                        let i = (row + x * factor + dx) * 4;
                        sum = add4(sum, [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]);
                    }
                }
                let o = (y * w + x) * 4;
                out[o] = sum[0] * norm;
                out[o + 1] = sum[1] * norm;
                out[o + 2] = sum[2] * norm;
                out[o + 3] = sum[3] * norm;
            }
        }
        Texture { width: w, height: h, pixels: out }
    }

    #[inline(always)]
    fn at(&self, px: usize, py: i64) -> V4 {
        if py < 0 || py >= self.height as i64 {
            return [0.0; 4];
        }
        let i = (py as usize * self.width + px) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]
    }

    /// Bilinear sample matching Metal: x clamps to edge, y clamps to transparent zero.
    #[inline(always)]
    pub fn sample(&self, x: f32, y: f32) -> V4 {
        if !x.is_finite() || !y.is_finite() || !(y > -1.0) || !(y < self.height as f32) {
            return [0.0; 4];
        }
        let fx = smin(smax(x, 0.0), (self.width - 1) as f32);
        let x0 = (fx as usize).min(self.width - 1);
        let y0 = y.floor() as i64;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = y0 + 1;
        let tx = fx - x0 as f32;
        let ty = y - y0 as f32;
        let top = add4(mul4(self.at(x0, y0), 1.0 - tx), mul4(self.at(x1, y0), tx));
        let bottom = add4(mul4(self.at(x0, y1), 1.0 - tx), mul4(self.at(x1, y1), tx));
        add4(mul4(top, 1.0 - ty), mul4(bottom, ty))
    }
}

/// One textured mesh, already projected to canvas pixels.
pub struct PartDraw<'a> {
    pub texture: &'a Texture,
    pub opacity: f32,
    /// Canvas x, y and depth z for each vertex.
    pub screen: &'a [[f32; 3]],
    /// Texture coordinates in 0...1 for each vertex.
    pub uvs: &'a [[f32; 2]],
    pub indices: &'a [u32],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Flat,
    Opaque,
    Feather,
}

/// Alpha thresholds shared with the Metal renderer (`RenderProjectionContract`).
#[derive(Clone, Copy, Debug)]
pub struct Thresholds {
    pub opaque_alpha: f32,
    pub minimum_visible_alpha: f32,
}

/// Owns the float accumulation and depth buffers between frames.
#[derive(Default)]
pub struct Rasterizer {
    accumulation: Vec<f32>,
    depth: Vec<f32>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RenderError {
    InvalidCanvas,
}

#[inline(always)]
fn edge(a: [f32; 3], b: [f32; 3], p: [f32; 3]) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

/// Top-left fill rule: a shared mesh edge belongs to one triangle only.
#[inline(always)]
fn covered(e: f32, a: [f32; 3], b: [f32; 3]) -> bool {
    e > 1e-6 || (e.abs() <= 1e-6 && (b[1] < a[1] || (b[1] == a[1] && b[0] > a[0])))
}

impl Rasterizer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Draws `parts` in order into `bgra` (premultiplied BGRA, top-down).
    /// `use_depth` selects the opaque + feather passes; otherwise one
    /// painter-order pass. `view_opacity` must already be clamped to 0...1.
    pub fn render(
        &mut self,
        width: usize,
        height: usize,
        parts: &[PartDraw],
        use_depth: bool,
        view_opacity: f32,
        thresholds: Thresholds,
        bgra: &mut [u8],
    ) -> Result<(), RenderError> {
        let pixels = width.checked_mul(height).ok_or(RenderError::InvalidCanvas)?;
        if width == 0 || height == 0 || bgra.len() < pixels * 4 {
            return Err(RenderError::InvalidCanvas);
        }
        self.accumulation.clear();
        self.accumulation.resize(pixels * 4, 0.0);
        self.depth.clear();
        self.depth.resize(pixels, 1.0);

        let passes: &[Pass] = if use_depth { &[Pass::Opaque, Pass::Feather] } else { &[Pass::Flat] };
        for &pass in passes {
            for part in parts {
                self.rasterize(part, width, height, pass, thresholds);
            }
        }

        let opacity = view_opacity;
        for i in 0..pixels {
            let a = smin(1.0, smax(0.0, self.accumulation[i * 4 + 3] * opacity));
            bgra[i * 4] = (smin(1.0, smax(0.0, self.accumulation[i * 4 + 2] * opacity)) * 255.0 + 0.5) as u8;
            bgra[i * 4 + 1] = (smin(1.0, smax(0.0, self.accumulation[i * 4 + 1] * opacity)) * 255.0 + 0.5) as u8;
            bgra[i * 4 + 2] = (smin(1.0, smax(0.0, self.accumulation[i * 4] * opacity)) * 255.0 + 0.5) as u8;
            bgra[i * 4 + 3] = (a * 255.0 + 0.5) as u8;
        }
        Ok(())
    }

    fn rasterize(&mut self, part: &PartDraw, width: usize, height: usize, pass: Pass, thresholds: Thresholds) {
        let texture = part.texture;
        let tw = texture.width as f32;
        let th = texture.height as f32;
        let screen = part.screen;
        let uvs = part.uvs;
        let indices = part.indices;
        let mut t = 0usize;
        while t + 2 < indices.len() {
            let i0 = indices[t] as usize;
            let mut i1 = indices[t + 1] as usize;
            let mut i2 = indices[t + 2] as usize;
            t += 3;
            if ![i0, i1, i2].iter().all(|&i| i < screen.len() && i < uvs.len()) {
                continue;
            }
            let p0 = screen[i0];
            let mut p1 = screen[i1];
            let mut p2 = screen[i2];
            let mut area = edge(p0, p1, p2);
            let finite = [p0, p1, p2].iter().all(|p| p.iter().all(|v| v.is_finite()));
            if !finite || !(area.abs() > 1e-6) {
                continue;
            }
            if area < 0.0 {
                std::mem::swap(&mut i1, &mut i2);
                std::mem::swap(&mut p1, &mut p2);
                area = -area;
            }
            let min_x = smax(0.0, smin(width as f32, smin3(p0[0], p1[0], p2[0]).floor())) as i64;
            let max_x = smax(-1.0, smin((width - 1) as f32, smax3(p0[0], p1[0], p2[0]).ceil())) as i64;
            let min_y = smax(0.0, smin(height as f32, smin3(p0[1], p1[1], p2[1]).floor())) as i64;
            let max_y = smax(-1.0, smin((height - 1) as f32, smax3(p0[1], p1[1], p2[1]).ceil())) as i64;
            if min_x > max_x || min_y > max_y {
                continue;
            }
            let uv0 = [uvs[i0][0] * tw, uvs[i0][1] * th];
            let uv1 = [uvs[i1][0] * tw, uvs[i1][1] * th];
            let uv2 = [uvs[i2][0] * tw, uvs[i2][1] * th];
            for y in min_y..=max_y {
                for x in min_x..=max_x {
                    let point = [x as f32 + 0.5, y as f32 + 0.5, 0.0];
                    let e0 = edge(p1, p2, point);
                    let e1 = edge(p2, p0, point);
                    let e2 = edge(p0, p1, point);
                    if !(covered(e0, p1, p2) && covered(e1, p2, p0) && covered(e2, p0, p1)) {
                        continue;
                    }
                    let w0 = e0 / area;
                    let w1 = e1 / area;
                    let w2 = e2 / area;
                    let u = uv0[0] * w0 + uv1[0] * w1 + uv2[0] * w2;
                    let v = uv0[1] * w0 + uv1[1] * w1 + uv2[1] * w2;
                    let color = mul4(texture.sample(u - 0.5, v - 0.5), part.opacity);
                    match pass {
                        Pass::Flat => {
                            if !(color[3] > 0.0) {
                                continue;
                            }
                        }
                        Pass::Opaque => {
                            if !(color[3] >= thresholds.opaque_alpha) {
                                continue;
                            }
                        }
                        Pass::Feather => {
                            if !(color[3] > thresholds.minimum_visible_alpha && color[3] < thresholds.opaque_alpha) {
                                continue;
                            }
                        }
                    }
                    let index = y as usize * width + x as usize;
                    if pass != Pass::Flat {
                        let depth = p0[2] * w0 + p1[2] * w1 + p2[2] * w2;
                        if !(depth <= self.depth[index]) {
                            continue;
                        }
                        if pass == Pass::Opaque {
                            self.depth[index] = depth;
                        }
                    }
                    let o = index * 4;
                    let keep = 1.0 - color[3];
                    let acc = &mut self.accumulation[o..o + 4];
                    acc[0] = color[0] + acc[0] * keep;
                    acc[1] = color[1] + acc[1] * keep;
                    acc[2] = color[2] + acc[2] * keep;
                    acc[3] = color[3] + acc[3] * keep;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(w: usize, h: usize) -> Texture {
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                rgba[i] = (x * 255 / w.max(1)) as u8;
                rgba[i + 1] = (y * 255 / h.max(1)) as u8;
                rgba[i + 2] = if (x / 4 + y / 4) % 2 == 0 { 220 } else { 40 };
                rgba[i + 3] = if x < 2 || y < 2 { 60 } else { 255 };
            }
        }
        Texture::from_rgba8(w, h, &rgba).unwrap()
    }

    const T: Thresholds = Thresholds { opaque_alpha: 0.5, minimum_visible_alpha: 0.001 };

    #[test]
    fn quad_covers_its_rectangle_without_double_drawing_the_diagonal() {
        let texture = Texture::from_rgba8(8, 8, &[[255u8, 0, 0, 128]; 64].concat()).unwrap();
        let screen = [[2.0, 2.0, 0.0], [10.0, 2.0, 0.0], [10.0, 10.0, 0.0], [2.0, 10.0, 0.0]];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let indices = [0u32, 1, 2, 0, 2, 3];
        let part = PartDraw { texture: &texture, opacity: 1.0, screen: &screen, uvs: &uvs, indices: &indices };
        let mut out = vec![0u8; 12 * 12 * 4];
        Rasterizer::new().render(12, 12, &[part], false, 1.0, T, &mut out).unwrap();
        let alphas: Vec<u8> = (0..144).map(|i| out[i * 4 + 3]).filter(|&a| a > 0).collect();
        // 8 x 8 pixel centres, each drawn once: the shared diagonal is not
        // blended twice (that would raise its alpha above 128).
        assert_eq!(alphas.len(), 64);
        assert!(alphas.iter().all(|&a| a == 128));
    }

    #[test]
    fn reduce_and_sample_are_bounded() {
        let texture = checker(16, 12);
        let reduced = texture.reduced(2);
        assert_eq!((reduced.width(), reduced.height()), (8, 6));
        assert_eq!(texture.sample(0.0, -2.0), [0.0; 4]);
        assert_eq!(texture.sample(f32::NAN, 1.0), [0.0; 4]);
        let s = texture.sample(100.0, 5.5);
        assert!(s.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn rejects_small_canvas_buffer() {
        let mut out = vec![0u8; 3];
        assert_eq!(Rasterizer::new().render(2, 2, &[], false, 1.0, T, &mut out), Err(RenderError::InvalidCanvas));
    }

    #[test]
    fn invalid_indices_and_non_finite_vertices_are_skipped() {
        let texture = checker(4, 4);
        let screen = [[0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], [4.0, 4.0, 0.0]];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]];
        let indices = [0u32, 1, 2, 0, 2, 9];
        let part = PartDraw { texture: &texture, opacity: 1.0, screen: &screen, uvs: &uvs, indices: &indices };
        let mut out = vec![7u8; 8 * 8 * 4];
        Rasterizer::new().render(8, 8, &[part], true, 1.0, T, &mut out).unwrap();
        assert!(out.iter().all(|&b| b == 0));
    }
}
