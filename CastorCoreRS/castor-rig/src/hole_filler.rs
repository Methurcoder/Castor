//! Diffusion inpainting: a port of `HoleFiller.fillHole` (HoleFiller.swift).
//!
//! Fills hole pixels by Jacobi relaxation of the premultiplied colour field
//! on a grid of at most `working_max_dimension` cells per side, then samples
//! the solution bilinearly back into the hole pixels only.

type V4 = [f32; 4];

#[inline(always)]
fn add(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline(always)]
fn mul(a: V4, s: f32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

#[inline(always)]
fn div(a: V4, s: f32) -> V4 {
    [a[0] / s, a[1] / s, a[2] / s, a[3] / s]
}

/// Swift's `min(x, y)` / `max(x, y)`.
#[inline(always)]
fn smin(x: f32, y: f32) -> f32 {
    if y < x { y } else { x }
}
#[inline(always)]
fn smax(x: f32, y: f32) -> f32 {
    if y >= x { y } else { x }
}

/// `simd_clamp` to 0...1 (no NaN reaches it: inputs are bytes / 255).
#[inline(always)]
fn clamp01(v: f32) -> f32 {
    v.max(0.0).min(1.0)
}

/// Inclusive pixel bounds of the region, already clamped to the bitmap.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub min_x: usize,
    pub min_y: usize,
    pub max_x: usize,
    pub max_y: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub working_max_dimension: usize,
    pub iterations: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FillError {
    InvalidBitmap,
    InvalidRegion,
    InvalidMask,
    OutOfMemory,
}

/// `rgba` is premultiplied RGBA8, `width * height * 4` bytes. `hole` holds one
/// byte per region pixel (row-major, non-zero = synthesize). Returns Ok when
/// the region was valid even if nothing was filled (no known pixels).
pub fn fill_hole(
    rgba: &mut [u8],
    width: usize,
    height: usize,
    region: Region,
    hole: &[u8],
    settings: Settings,
) -> Result<(), FillError> {
    let Some(bitmap_bytes) = width.checked_mul(height).and_then(|pixels| pixels.checked_mul(4)) else {
        return Err(FillError::InvalidBitmap);
    };
    if width == 0 || height == 0 || rgba.len() < bitmap_bytes {
        return Err(FillError::InvalidBitmap);
    }
    let Region { min_x, min_y, max_x, max_y } = region;
    if max_x <= min_x || max_y <= min_y {
        return Ok(()); // Swift: `guard maxX > minX, maxY > minY else { return }`
    }
    if max_x >= width || max_y >= height {
        return Err(FillError::InvalidRegion);
    }
    let region_width = max_x - min_x + 1;
    let region_height = max_y - min_y + 1;
    let Some(region_pixels) = region_width.checked_mul(region_height) else {
        return Err(FillError::InvalidMask);
    };
    if hole.len() < region_pixels {
        return Err(FillError::InvalidMask);
    }
    let is_hole_pixel = |x: usize, y: usize| hole[y * region_width + x] != 0;
    let read = |rgba: &[u8], x: usize, y: usize| -> V4 {
        let i = (y * width + x) * 4;
        [
            rgba[i] as f32 / 255.0,
            rgba[i + 1] as f32 / 255.0,
            rgba[i + 2] as f32 / 255.0,
            rgba[i + 3] as f32 / 255.0,
        ]
    };

    let longest = region_width.max(region_height);
    let scale = if longest > settings.working_max_dimension {
        settings.working_max_dimension as f32 / longest as f32
    } else {
        1.0
    };
    let grid_width = 2usize.max((region_width as f32 * scale) as usize);
    let grid_height = 2usize.max((region_height as f32 * scale) as usize);
    let Some(grid_pixels) = grid_width.checked_mul(grid_height) else {
        return Err(FillError::OutOfMemory);
    };

    let mut colors: Vec<V4> = Vec::new();
    colors.try_reserve_exact(grid_pixels).map_err(|_| FillError::OutOfMemory)?;
    colors.resize(grid_pixels, [0.0; 4]);
    let mut is_hole: Vec<bool> = Vec::new();
    is_hole.try_reserve_exact(grid_pixels).map_err(|_| FillError::OutOfMemory)?;
    is_hole.resize(grid_pixels, false);
    let mut known_sum: V4 = [0.0; 4];
    let mut known_count: f32 = 0.0;

    for gy in 0..grid_height {
        let y0 = gy * region_height / grid_height;
        let y1 = (y0 + 1).max((gy + 1) * region_height / grid_height);
        for gx in 0..grid_width {
            let x0 = gx * region_width / grid_width;
            let x1 = (x0 + 1).max((gx + 1) * region_width / grid_width);
            let mut sum: V4 = [0.0; 4];
            let mut hole_count = 0usize;
            let mut total = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    // Swift reads out-of-bounds as transparent; cells never
                    // leave the clamped region, but keep the same guard.
                    let px = min_x + x;
                    let py = min_y + y;
                    if px < width && py < height {
                        sum = add(sum, read(rgba, px, py));
                    }
                    if x < region_width && y < region_height && is_hole_pixel(x, y) {
                        hole_count += 1;
                    }
                    total += 1;
                }
            }
            let index = gy * grid_width + gx;
            let average = div(sum, 1usize.max(total) as f32);
            if hole_count * 2 >= total {
                is_hole[index] = true;
            } else {
                colors[index] = average;
                if average[3] > 0.5 {
                    known_sum = add(known_sum, average);
                    known_count += 1.0;
                }
            }
        }
    }
    if !(known_count > 0.0) {
        return Ok(());
    }

    let seed = div(known_sum, known_count);
    for (index, color) in colors.iter_mut().enumerate() {
        if is_hole[index] {
            *color = seed;
        }
    }

    let mut next: Vec<V4> = Vec::new();
    next.try_reserve_exact(grid_pixels).map_err(|_| FillError::OutOfMemory)?;
    next.extend_from_slice(&colors);
    for _ in 0..settings.iterations {
        for gy in 0..grid_height {
            for gx in 0..grid_width {
                let index = gy * grid_width + gx;
                if !is_hole[index] {
                    continue;
                }
                let mut sum: V4 = [0.0; 4];
                let mut count: f32 = 0.0;
                if gx > 0 {
                    sum = add(sum, colors[index - 1]);
                    count += 1.0;
                }
                if gx < grid_width - 1 {
                    sum = add(sum, colors[index + 1]);
                    count += 1.0;
                }
                if gy > 0 {
                    sum = add(sum, colors[index - grid_width]);
                    count += 1.0;
                }
                if gy < grid_height - 1 {
                    sum = add(sum, colors[index + grid_width]);
                    count += 1.0;
                }
                if count > 0.0 {
                    next[index] = div(sum, count);
                }
            }
        }
        std::mem::swap(&mut colors, &mut next);
    }

    let solved = |x: f32, y: f32| -> V4 {
        let gx = smin(smax(x, 0.0), (grid_width - 1) as f32);
        let gy = smin(smax(y, 0.0), (grid_height - 1) as f32);
        let x0 = gx as usize;
        let y0 = gy as usize;
        let x1 = (x0 + 1).min(grid_width - 1);
        let y1 = (y0 + 1).min(grid_height - 1);
        let fx = gx - x0 as f32;
        let fy = gy - y0 as f32;
        let top = add(mul(colors[y0 * grid_width + x0], 1.0 - fx), mul(colors[y0 * grid_width + x1], fx));
        let bottom = add(mul(colors[y1 * grid_width + x0], 1.0 - fx), mul(colors[y1 * grid_width + x1], fx));
        add(mul(top, 1.0 - fy), mul(bottom, fy))
    };

    let inverse_scale_x = grid_width as f32 / region_width as f32;
    let inverse_scale_y = grid_height as f32 / region_height as f32;
    for y in 0..region_height {
        for x in 0..region_width {
            if !is_hole_pixel(x, y) {
                continue;
            }
            let c = solved(
                (x as f32 + 0.5) * inverse_scale_x - 0.5,
                (y as f32 + 0.5) * inverse_scale_y - 0.5,
            );
            // Bitmap.setRGBA: clamp (twice, as Swift does) and round.
            let i = ((min_y + y) * width + (min_x + x)) * 4;
            for k in 0..4 {
                let v = clamp01(clamp01(c[k]));
                rgba[i + k] = (v * 255.0 + 0.5) as u8;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: Settings = Settings { working_max_dimension: 128, iterations: 170 };

    #[test]
    fn fills_a_hole_with_the_surrounding_colour() {
        let (w, h) = (20usize, 16usize);
        let mut rgba = vec![0u8; w * h * 4];
        for i in 0..w * h {
            rgba[i * 4..i * 4 + 4].copy_from_slice(&[200, 120, 80, 255]);
        }
        let region = Region { min_x: 2, min_y: 2, max_x: 17, max_y: 13 };
        let (rw, rh) = (16, 12);
        let mut hole = vec![0u8; rw * rh];
        for y in 4..8 {
            for x in 5..10 {
                hole[y * rw + x] = 1;
                let i = ((2 + y) * w + 2 + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[0, 0, 0, 0]);
            }
        }
        fill_hole(&mut rgba, w, h, region, &hole, SETTINGS).unwrap();
        let i = ((2 + 5) * w + 2 + 7) * 4;
        assert_eq!(&rgba[i..i + 4], &[200, 120, 80, 255]);
    }

    #[test]
    fn leaves_the_bitmap_when_nothing_is_known() {
        let mut rgba = vec![0u8; 8 * 8 * 4];
        let hole = vec![1u8; 8 * 8];
        fill_hole(&mut rgba, 8, 8, Region { min_x: 0, min_y: 0, max_x: 7, max_y: 7 }, &hole, SETTINGS).unwrap();
        assert!(rgba.iter().all(|&b| b == 0));
    }

    #[test]
    fn rejects_bad_sizes() {
        let mut rgba = vec![0u8; 4 * 4 * 4];
        let r = Region { min_x: 0, min_y: 0, max_x: 3, max_y: 3 };
        assert_eq!(fill_hole(&mut rgba, 4, 4, r, &[0u8; 3], SETTINGS), Err(FillError::InvalidMask));
        let far = Region { min_x: 0, min_y: 0, max_x: 9, max_y: 3 };
        assert_eq!(fill_hole(&mut rgba, 4, 4, far, &[0u8; 64], SETTINGS), Err(FillError::InvalidRegion));
    }
}
