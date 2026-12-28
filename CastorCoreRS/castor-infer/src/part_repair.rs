//! Hidden-region repair from the parts, ported from `PartBacking.swift`
//! (14d2755): `straightRGBA` and `repaired`.
//!
//! Both kernels read caller-owned pixels and write directly into caller-owned
//! output buffers, so large source images and part layers are never copied.
//! Every dimension, length and arithmetic step is checked before writing;
//! non-finite subject-mask values are rejected without touching the output.

use castor_rig::image::{smax, smin};

use crate::limits::{self, LimitError};
use crate::part::PartMapping;

/// Maximum part layers passed to `repaired` (`drawOrder` entries).
pub const MAX_LAYERS: usize = limits::MAX_PARTS;

fn nonempty_pixels(width: usize, height: usize) -> Result<usize, LimitError> {
    if width == 0 || height == 0 {
        return Err(LimitError::InvalidArgument);
    }
    limits::check_image_dimensions(width, height)
}

fn straight_pixel(v: u32, a: u32) -> u8 {
    if a == 0 {
        0
    } else {
        let q = (v * 255 + a / 2) / a;
        if q > 255 {
            255
        } else {
            q as u8
        }
    }
}

/// `PartDecomposer.straightRGBA`: straight RGBA of a premultiplied bitmap,
/// multiplied by the subject mask when it has the same size.
pub fn straight_rgba_into(
    source: &[u8],
    width: usize,
    height: usize,
    subject_mask: Option<(&[f32], usize, usize)>,
    out: &mut [u8],
) -> Result<(), LimitError> {
    let pixels = nonempty_pixels(width, height)?;
    let bytes = limits::checked_mul(pixels, 4)?;
    if source.len() != bytes || out.len() != bytes {
        return Err(LimitError::InvalidArgument);
    }
    let use_mask = match subject_mask {
        Some((values, mask_width, mask_height)) => {
            if mask_width == width && mask_height == height {
                if values.len() != pixels {
                    return Err(LimitError::InvalidArgument);
                }
                // Swift's UInt8(Float(a) * m) would trap on NaN; reject it
                // instead of crashing or silently substituting a number.
                if values.iter().any(|value| !value.is_finite()) {
                    return Err(LimitError::InvalidArgument);
                }
                true
            } else {
                false
            }
        }
        None => false,
    };
    let mask_values = subject_mask.map(|(values, _, _)| values);
    for i in 0..pixels {
        let o = i * 4;
        let a = source[o + 3] as u32;
        for c in 0..3 {
            let v = source[o + c] as u32;
            out[o + c] = straight_pixel(v, a);
        }
        let m = if use_mask {
            let value = mask_values.map(|values| values[i]).unwrap_or(1.0);
            smin(smax(value, 0.0), 1.0)
        } else {
            1.0
        };
        let alpha = (a as f32 * m).round();
        // a is 0...255 and m is clamped to 0...1, so alpha is in 0...255.
        out[o + 3] = if alpha <= 0.0 {
            0
        } else if alpha >= 255.0 {
            255
        } else {
            alpha as u8
        };
    }
    Ok(())
}

#[inline]
fn sample(layer: &[u8], width: usize, height: usize, x: f64, y: f64) -> (f32, f32, f32, f32) {
    let x0 = x.floor() as i64;
    let y0 = y.floor() as i64;
    let fx = (x - x0 as f64) as f32;
    let fy = (y - y0 as f64) as f32;
    let mut r = 0.0f32;
    let mut g = 0.0f32;
    let mut b = 0.0f32;
    let mut a = 0.0f32;
    let max_y = height as i64 - 1;
    let max_x = width as i64 - 1;
    for (dy, wy) in [(0i64, 1.0f32 - fy), (1i64, fy)] {
        let yy = (y0 + dy).max(0).min(max_y) as usize;
        for (dx, wx) in [(0i64, 1.0f32 - fx), (1i64, fx)] {
            let xx = (x0 + dx).max(0).min(max_x) as usize;
            let w = wx * wy;
            if !(w > 0.0) {
                continue;
            }
            let i = (yy * width + xx) * 4;
            let pa = layer[i + 3] as f32 / 255.0 * w;
            r += layer[i] as f32 / 255.0 * pa;
            g += layer[i + 1] as f32 / 255.0 * pa;
            b += layer[i + 2] as f32 / 255.0 * pa;
            a += pa;
        }
    }
    (r, g, b, a)
}

/// `PartDecomposer.repaired`: opaque source colour everywhere except masked
/// pixels covered by the backing layers (`layers` are already resolved from
/// `backing` in `compactMap` order).
pub fn repaired_into(
    source: &[u8],
    width: usize,
    height: usize,
    repair_mask: &[u8],
    canvas_width: usize,
    canvas_height: usize,
    mapping: &PartMapping,
    layers: &[&[u8]],
    out: &mut [u8],
) -> Result<(), LimitError> {
    let pixels = nonempty_pixels(width, height)?;
    let bytes = limits::checked_mul(pixels, 4)?;
    if source.len() != bytes || repair_mask.len() != bytes || out.len() != bytes {
        return Err(LimitError::InvalidArgument);
    }
    let canvas_pixels = nonempty_pixels(canvas_width, canvas_height)?;
    let canvas_bytes = limits::checked_mul(canvas_pixels, 4)?;
    if layers.len() > MAX_LAYERS {
        return Err(LimitError::InvalidArgument);
    }
    for layer in layers {
        if layer.len() != canvas_bytes {
            return Err(LimitError::InvalidArgument);
        }
    }
    if mapping.padded_width <= 0 || mapping.padded_height <= 0 {
        return Err(LimitError::InvalidArgument);
    }
    // The canvas mapping arithmetic is monotonic in x and y, so checking both
    // ends before the loop keeps every checked add/sub out of the pixel loop
    // and guarantees no failure after output writing starts.
    for value in [0i64, width as i64 - 1] {
        if value.checked_sub(mapping.crop_x).and_then(|v| v.checked_add(mapping.pad_x)).is_none() {
            return Err(LimitError::InvalidArgument);
        }
    }
    for value in [0i64, height as i64 - 1] {
        if value.checked_sub(mapping.crop_y).and_then(|v| v.checked_add(mapping.pad_y)).is_none() {
            return Err(LimitError::InvalidArgument);
        }
    }
    let canvas_width_f = canvas_width as f64;
    let canvas_height_f = canvas_height as f64;
    let padded_width_f = mapping.padded_width as f64;
    let padded_height_f = mapping.padded_height as f64;
    for y in 0..height {
        let source_y = y as i64;
        for x in 0..width {
            let i = (y * width + x) * 4;
            let a = source[i + 3] as u32;
            for c in 0..3 {
                let v = source[i + c] as u32;
                out[i + c] = straight_pixel(v, a);
            }
            out[i + 3] = 255;
            if repair_mask[i] < 128 {
                continue;
            }
            let source_x = x as i64;
            let dx = source_x - mapping.crop_x + mapping.pad_x;
            let dy = source_y - mapping.crop_y + mapping.pad_y;
            let px = dx as f64 + 0.5;
            let py = dy as f64 + 0.5;
            let cx = px * canvas_width_f / padded_width_f - 0.5;
            let cy = py * canvas_height_f / padded_height_f - 0.5;
            if !(cx > -1.0 && cy > -1.0 && cx < canvas_width_f && cy < canvas_height_f) {
                continue;
            }
            let mut color = [0.0f32; 3];
            let mut alpha = 0.0f32;
            for layer in layers {
                let (r, g, b, la) = sample(layer, canvas_width, canvas_height, cx, cy);
                let inv = 1.0 - la;
                color[0] = r + color[0] * inv;
                color[1] = g + color[1] * inv;
                color[2] = b + color[2] * inv;
                alpha = la + alpha * inv;
            }
            if !(alpha > 0.5) {
                continue;
            }
            out[i] = smin(smax(color[0] / alpha * 255.0 + 0.5, 0.0), 255.0) as u8;
            out[i + 1] = smin(smax(color[1] / alpha * 255.0 + 0.5, 0.0), 255.0) as u8;
            out[i + 2] = smin(smax(color[2] / alpha * 255.0 + 0.5, 0.0), 255.0) as u8;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_mapping() -> PartMapping {
        PartMapping {
            source_width: 4,
            source_height: 4,
            crop_x: 0,
            crop_y: 0,
            pad_x: 0,
            pad_y: 0,
            padded_width: 8,
            padded_height: 8,
            canvas_width: 8,
            canvas_height: 8,
        }
    }

    #[test]
    fn straight_rgba_matches_swift_reference_values() {
        let mut source = vec![0u8; 4 * 4 * 4];
        let pixels: [[u8; 4]; 16] = [
            [200, 100, 50, 128], [255, 255, 255, 255], [10, 20, 30, 3], [0, 0, 0, 0],
            [128, 64, 32, 64], [250, 0, 0, 250], [1, 2, 3, 1], [90, 180, 240, 200],
            [7, 9, 11, 13], [255, 254, 253, 252], [0, 255, 128, 127], [64, 32, 16, 8],
            [33, 66, 99, 132], [17, 34, 51, 68], [5, 10, 15, 20], [1, 1, 1, 1],
        ];
        for (i, p) in pixels.iter().enumerate() {
            source[i * 4..i * 4 + 4].copy_from_slice(p);
        }
        let mut out = vec![0u8; source.len()];
        straight_rgba_into(&source, 4, 4, None, &mut out).unwrap();
        // Golden bytes from the Swift `straightRGBA` (14d2755).
        assert_eq!(
            out,
            vec![
                0xff, 0xc7, 0x64, 0x80, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x03, 0x00, 0x00,
                0x00, 0x00, 0xff, 0xff, 0x80, 0x40, 0xff, 0x00, 0x00, 0xfa, 0xff, 0xff, 0xff, 0x01,
                0x73, 0xe6, 0xff, 0xc8, 0x89, 0xb1, 0xd8, 0x0d, 0xff, 0xff, 0xff, 0xfc, 0x00, 0xff,
                0xff, 0x7f, 0xff, 0xff, 0xff, 0x08, 0x40, 0x80, 0xbf, 0x84, 0x40, 0x80, 0xbf, 0x44,
                0x40, 0x80, 0xbf, 0x14, 0xff, 0xff, 0xff, 0x01,
            ]
        );
        // Mask of another size is ignored, as in Swift.
        let mask = vec![0.0f32; 9];
        let mut mismatched = vec![0u8; source.len()];
        straight_rgba_into(&source, 4, 4, Some((&mask, 3, 3)), &mut mismatched).unwrap();
        assert_eq!(mismatched, out);
        // Matching mask multiplies alpha; colour channels are untouched.
        let mask: Vec<f32> = (0..16).map(|i| (i as f32 - 2.0) / 10.0).collect();
        let mut masked = vec![0u8; source.len()];
        straight_rgba_into(&source, 4, 4, Some((&mask, 4, 4)), &mut masked).unwrap();
        assert_eq!(
            masked,
            vec![
                0xff, 0xc7, 0x64, 0x00, 0xff, 0xff, 0xff, 0x00, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00,
                0x00, 0x00, 0xff, 0xff, 0x80, 0x0d, 0xff, 0x00, 0x00, 0x4b, 0xff, 0xff, 0xff, 0x00,
                0x73, 0xe6, 0xff, 0x64, 0x89, 0xb1, 0xd8, 0x08, 0xff, 0xff, 0xff, 0xb0, 0x00, 0xff,
                0xff, 0x66, 0xff, 0xff, 0xff, 0x07, 0x40, 0x80, 0xbf, 0x84, 0x40, 0x80, 0xbf, 0x44,
                0x40, 0x80, 0xbf, 0x14, 0xff, 0xff, 0xff, 0x01,
            ]
        );
    }

    #[test]
    fn straight_rgba_rejects_bad_inputs_and_nonfinite_masks_without_writing() {
        let source = vec![128u8; 4 * 4 * 4];
        let mut out = vec![7u8; source.len()];
        assert_eq!(straight_rgba_into(&source, 0, 4, None, &mut out), Err(LimitError::InvalidArgument));
        assert_eq!(straight_rgba_into(&source, 4, 4, None, &mut out[..source.len() - 1]), Err(LimitError::InvalidArgument));
        let mut bad_mask = vec![0.5f32; 16];
        bad_mask[5] = f32::NAN;
        assert_eq!(
            straight_rgba_into(&source, 4, 4, Some((&bad_mask, 4, 4)), &mut out),
            Err(LimitError::InvalidArgument)
        );
        assert!(out.iter().all(|&b| b == 7));
        bad_mask[5] = f32::INFINITY;
        assert_eq!(
            straight_rgba_into(&source, 4, 4, Some((&bad_mask, 4, 4)), &mut out),
            Err(LimitError::InvalidArgument)
        );
        assert_eq!(
            straight_rgba_into(&source, 4, 4, Some((&bad_mask[..15], 4, 4)), &mut out),
            Err(LimitError::InvalidArgument)
        );
        assert!(out.iter().all(|&b| b == 7));
    }

    #[test]
    fn repaired_blends_backing_layers_and_keeps_unmasked_source() {
        let width = 4usize;
        let height = 4usize;
        let mut source = vec![0u8; width * height * 4];
        for i in 0..(width * height) {
            source[i * 4] = 100;
            source[i * 4 + 1] = 150;
            source[i * 4 + 2] = 200;
            source[i * 4 + 3] = 128;
        }
        let mut repair_mask = vec![0u8; width * height * 4];
        for i in 0..(width * height) {
            repair_mask[i * 4] = if i % 2 == 0 { 255 } else { 127 };
        }
        // 8x8 canvas layer: opaque red on the left half, transparent green on
        // the right, with a soft diagonal alpha.
        let mut layer = vec![0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let i = (y * 8 + x) * 4;
                if x < 4 {
                    layer[i] = 200;
                    layer[i + 1] = 100;
                    layer[i + 2] = 50;
                    layer[i + 3] = 200;
                } else {
                    layer[i] = 20;
                    layer[i + 1] = 220;
                    layer[i + 2] = 120;
                    layer[i + 3] = ((x + y) * 10) as u8;
                }
            }
        }
        let layers: [&[u8]; 2] = [&layer, &layer];
        let mut out = vec![0u8; source.len()];
        repaired_into(
            &source, width, height, &repair_mask, 8, 8, &sample_mapping(), &layers, &mut out,
        )
        .unwrap();
        // Golden bytes from Swift `repaired` (14d2755): masked pixels take the
        // backing layers, unmasked pixels stay the opaque straight source.
        // Every source pixel is [100, 150, 200, 128] -> [199, 255, 255, 255].
        for i in 0..(width * height) {
            let o = i * 4;
            let expected = if i % 2 == 0 {
                [0xc8, 0x64, 0x32, 0xff]
            } else {
                [0xc7, 0xff, 0xff, 0xff]
            };
            assert_eq!(&out[o..o + 4], &expected, "pixel {i}");
        }
        // No backing layers leaves every masked pixel at the opaque source colour.
        let mut no_layers = vec![0u8; source.len()];
        repaired_into(
            &source, width, height, &repair_mask, 8, 8, &sample_mapping(), &[], &mut no_layers,
        )
        .unwrap();
        for i in 0..(width * height) {
            assert_eq!(&no_layers[i * 4..i * 4 + 4], &[0xc7, 0xff, 0xff, 0xff]);
        }
        // Wrong layer size, output length and mapping are rejected before writing.
        let mut sentinel = vec![9u8; source.len()];
        assert_eq!(
            repaired_into(
                &source, width, height, &repair_mask, 8, 8, &sample_mapping(),
                &[&layer[..layer.len() - 1]], &mut sentinel,
            ),
            Err(LimitError::InvalidArgument)
        );
        let mut bad_mapping = sample_mapping();
        bad_mapping.padded_width = 0;
        assert_eq!(
            repaired_into(
                &source, width, height, &repair_mask, 8, 8, &bad_mapping, &layers, &mut sentinel,
            ),
            Err(LimitError::InvalidArgument)
        );
        assert_eq!(
            repaired_into(
                &source, 0, height, &repair_mask, 8, 8, &sample_mapping(), &layers, &mut sentinel,
            ),
            Err(LimitError::InvalidArgument)
        );
        let too_many: Vec<&[u8]> = (0..=MAX_LAYERS).map(|_| layer.as_slice()).collect();
        assert_eq!(
            repaired_into(
                &source, width, height, &repair_mask, 8, 8, &sample_mapping(), &too_many, &mut sentinel,
            ),
            Err(LimitError::InvalidArgument)
        );
        assert!(sentinel.iter().all(|&b| b == 9));
    }
}
