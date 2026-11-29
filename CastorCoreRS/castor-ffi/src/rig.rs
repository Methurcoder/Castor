//! C ABI for `castor-rig` (character-creation image processing).

use std::slice;

use castor_rig::hole_filler::{fill_hole, FillError, Region, Settings};

use crate::{CASTOR_INVALID_ARGUMENT, CASTOR_OK};

/// Diffusion inpainting of `hole` inside the inclusive region of an RGBA8
/// premultiplied bitmap. `hole` holds one byte per region pixel.
#[no_mangle]
pub unsafe extern "C" fn castor_rig_fill_hole(
    rgba: *mut u8,
    rgba_length: usize,
    width: u32,
    height: u32,
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    hole: *const u8,
    hole_length: usize,
    working_max_dimension: u32,
    iterations: u32,
) -> i32 {
    if rgba.is_null() || hole.is_null() || working_max_dimension == 0 {
        return CASTOR_INVALID_ARGUMENT;
    }
    let pixels = slice::from_raw_parts_mut(rgba, rgba_length);
    let mask = slice::from_raw_parts(hole, hole_length);
    let region = Region { min_x: min_x as usize, min_y: min_y as usize, max_x: max_x as usize, max_y: max_y as usize };
    let settings = Settings { working_max_dimension: working_max_dimension as usize, iterations: iterations as usize };
    match fill_hole(pixels, width as usize, height as usize, region, mask, settings) {
        Ok(()) => CASTOR_OK,
        Err(FillError::InvalidBitmap | FillError::InvalidRegion | FillError::InvalidMask) => CASTOR_INVALID_ARGUMENT,
    }
}

use castor_rig::image::{Bitmap, FloatPlane};
use castor_rig::subject_mask;

unsafe fn bitmap(pixels: *const u8, length: usize, width: u32, height: u32) -> Option<Bitmap> {
    if pixels.is_null() {
        return None;
    }
    Bitmap::new(width as usize, height as usize, slice::from_raw_parts(pixels, length).to_vec())
}

/// Border-colour flood fill on a premultiplied RGBA8 bitmap. Writes
/// width*height mask values and sets `out_found` to 0 when no plausible
/// background was found (the mask is then untouched).
#[no_mangle]
pub unsafe extern "C" fn castor_rig_border_background_mask(
    pixels: *const u8,
    pixel_length: usize,
    width: u32,
    height: u32,
    out_mask: *mut f32,
    mask_length: usize,
    out_found: *mut u8,
) -> i32 {
    let Some(b) = bitmap(pixels, pixel_length, width, height) else { return CASTOR_INVALID_ARGUMENT };
    if out_mask.is_null() || out_found.is_null() || mask_length < b.width * b.height {
        return CASTOR_INVALID_ARGUMENT;
    }
    match subject_mask::border_background_mask(&b) {
        Some(mask) => {
            slice::from_raw_parts_mut(out_mask, mask.values.len()).copy_from_slice(&mask.values);
            *out_found = 1;
        }
        None => *out_found = 0,
    }
    CASTOR_OK
}

/// Edge-aware upsampling of a mask to `full`'s size (all sizes non-zero).
#[no_mangle]
pub unsafe extern "C" fn castor_rig_guided_upsample(
    source: *const f32,
    source_width: u32,
    source_height: u32,
    low_pixels: *const u8,
    low_length: usize,
    low_width: u32,
    low_height: u32,
    full_pixels: *const u8,
    full_length: usize,
    full_width: u32,
    full_height: u32,
    out_mask: *mut f32,
    mask_length: usize,
) -> i32 {
    let (sw, sh) = (source_width as usize, source_height as usize);
    let (Some(low), Some(full)) = (bitmap(low_pixels, low_length, low_width, low_height), bitmap(full_pixels, full_length, full_width, full_height)) else {
        return CASTOR_INVALID_ARGUMENT;
    };
    if source.is_null() || out_mask.is_null() || sw == 0 || sh == 0 || full.width == 0 || full.height == 0
        || mask_length < full.width * full.height
    {
        return CASTOR_INVALID_ARGUMENT;
    }
    let plane = FloatPlane { width: sw, height: sh, values: slice::from_raw_parts(source, sw * sh).to_vec() };
    let result = subject_mask::guided_upsampled(&plane, &low, &full);
    if result.values.len() != full.width * full.height {
        return CASTOR_INVALID_ARGUMENT;
    }
    slice::from_raw_parts_mut(out_mask, result.values.len()).copy_from_slice(&result.values);
    CASTOR_OK
}

use castor_rig::mask_refinement::{self, Options as RefineOptions};

/// Mirrors `CastorRefineOptions` in castor_rig.h.
#[repr(C)]
pub struct CastorRefineOptions {
    pub band_fraction: f32,
    pub color_tolerance: f32,
    pub noise_scale: f32,
    pub minimum_color_tolerance: f32,
    pub edge_barrier: f32,
    pub minimum_region_edge_support: f32,
    pub pocket_color_share: f32,
    pub pocket_edge_support: f32,
    pub maximum_removed_fraction: f32,
    pub edge_alignment_slack: f32,
}

/// SubjectMaskBoundaryRefinement.refine. `out_mask` receives width*height
/// values (the refined mask when accepted, otherwise the input); `out_stats`
/// receives removed fraction, edge alignment before and after, tolerance.
#[no_mangle]
pub unsafe extern "C" fn castor_rig_refine_mask(
    mask: *const f32,
    mask_width: u32,
    mask_height: u32,
    pixels: *const u8,
    pixel_length: usize,
    width: u32,
    height: u32,
    options: *const CastorRefineOptions,
    out_mask: *mut f32,
    out_length: usize,
    out_stats: *mut f32,
    out_accepted: *mut u8,
) -> i32 {
    let Some(image) = bitmap(pixels, pixel_length, width, height) else { return CASTOR_INVALID_ARGUMENT };
    let (mw, mh) = (mask_width as usize, mask_height as usize);
    if mask.is_null() || options.is_null() || out_mask.is_null() || out_stats.is_null() || out_accepted.is_null()
        || out_length < mw * mh
    {
        return CASTOR_INVALID_ARGUMENT;
    }
    let o = &*options;
    let options = RefineOptions {
        band_fraction: o.band_fraction,
        color_tolerance: o.color_tolerance,
        noise_scale: o.noise_scale,
        minimum_color_tolerance: o.minimum_color_tolerance,
        edge_barrier: o.edge_barrier,
        minimum_region_edge_support: o.minimum_region_edge_support,
        pocket_color_share: o.pocket_color_share,
        pocket_edge_support: o.pocket_edge_support,
        maximum_removed_fraction: o.maximum_removed_fraction,
        edge_alignment_slack: o.edge_alignment_slack,
    };
    let plane = FloatPlane { width: mw, height: mh, values: slice::from_raw_parts(mask, mw * mh).to_vec() };
    let r = mask_refinement::refine(&plane, &image, options);
    slice::from_raw_parts_mut(out_mask, mw * mh).copy_from_slice(&r.mask.values);
    let stats = slice::from_raw_parts_mut(out_stats, 4);
    stats.copy_from_slice(&[r.removed_fraction, r.edge_alignment_before, r.edge_alignment_after, r.tolerance]);
    *out_accepted = r.accepted as u8;
    CASTOR_OK
}
