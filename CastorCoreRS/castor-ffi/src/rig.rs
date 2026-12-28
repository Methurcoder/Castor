//! C ABI for `castor-rig` (character-creation image processing).

use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_rig::hole_filler::{fill_hole, FillError, Region, Settings};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK};

/// Caller-supplied size limits, matching the rasterizer's image limits.
/// 65,535 is the GIF/PNG dimension limit; 2^28 pixels is a 16,384 x 16,384
/// texture (1 GiB as RGBA8 or f32). Counts are generous bounds for real rigs
/// while keeping every read and allocation bounded and checked.
pub(crate) const MAX_RIG_DIMENSION: u32 = 65_535;
pub(crate) const MAX_RIG_PIXELS: usize = 1 << 28;
pub(crate) const MAX_RIG_PARTS: usize = 65_536;
pub(crate) const MAX_RIG_VERTICES: usize = 1 << 20;
pub(crate) const MAX_RIG_INDICES: usize = 1 << 22;
pub(crate) const MAX_RIG_COMPONENTS: usize = 1 << 22;
pub(crate) const MAX_RIG_ROWS: usize = 65_535;

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_ALLOCATION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test hook: make the next fallible input allocation in this module fail on
/// the calling thread, so the CASTOR_INTERNAL_ERROR paths can be exercised
/// without actually exhausting memory.
#[cfg(test)]
pub(crate) fn fail_next_allocation() {
    FAIL_NEXT_ALLOCATION.with(|flag| flag.set(true));
}

fn take_allocation_failure() -> bool {
    #[cfg(test)]
    {
        FAIL_NEXT_ALLOCATION.with(|flag| flag.replace(false))
    }
    #[cfg(not(test))]
    {
        false
    }
}

fn reserve_exact<T>(values: &mut Vec<T>, count: usize) -> Result<(), i32> {
    if take_allocation_failure() {
        return Err(CASTOR_INTERNAL_ERROR);
    }
    values.try_reserve_exact(count).map_err(|_| CASTOR_INTERNAL_ERROR)
}

fn checked_dimensions(width: u32, height: u32) -> Result<usize, i32> {
    if width > MAX_RIG_DIMENSION || height > MAX_RIG_DIMENSION {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(CASTOR_INVALID_ARGUMENT)?;
    if pixels > MAX_RIG_PIXELS {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(pixels)
}

/// Copies the caller's RGBA8 bitmap after checking its dimensions, byte length
/// (checked multiplication) and fallible allocation. `Ok` may be an empty
/// bitmap when either dimension is zero and `length` is zero.
unsafe fn bitmap(pixels: *const u8, length: usize, width: u32, height: u32) -> Result<Bitmap, i32> {
    let count = checked_dimensions(width, height)?;
    let bytes = count.checked_mul(4).ok_or(CASTOR_INVALID_ARGUMENT)?;
    if length != bytes {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    if count == 0 {
        return Ok(Bitmap { width: width as usize, height: height as usize, pixels: Vec::new() });
    }
    if pixels.is_null() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let mut values: Vec<u8> = Vec::new();
    reserve_exact(&mut values, bytes)?;
    values.extend_from_slice(slice::from_raw_parts(pixels, bytes));
    Ok(Bitmap { width: width as usize, height: height as usize, pixels: values })
}

/// Copies a mask/depth plane after checking dimensions, its exact element
/// length and fallible allocation.
unsafe fn plane(values: *const f32, length: usize, width: u32, height: u32) -> Result<FloatPlane, i32> {
    let count = checked_dimensions(width, height)?;
    if length != count {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    if count == 0 {
        return Ok(FloatPlane { width: width as usize, height: height as usize, values: Vec::new() });
    }
    if values.is_null() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let mut copied: Vec<f32> = Vec::new();
    reserve_exact(&mut copied, count)?;
    copied.extend_from_slice(slice::from_raw_parts(values, count));
    Ok(FloatPlane { width: width as usize, height: height as usize, values: copied })
}

/// Borrows the caller's RGBA8 bitmap for the duration of a call after the same
/// dimension, length and pointer checks as `bitmap()`. The bytes are neither
/// copied nor modified.
unsafe fn bitmap_ref<'a>(pixels: *const u8, length: usize, width: u32, height: u32) -> Result<BitmapRef<'a>, i32> {
    let count = checked_dimensions(width, height)?;
    let bytes = count.checked_mul(4).ok_or(CASTOR_INVALID_ARGUMENT)?;
    if length != bytes {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    if count == 0 {
        return Ok(BitmapRef { width: width as usize, height: height as usize, pixels: &[] });
    }
    if pixels.is_null() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(BitmapRef {
        width: width as usize,
        height: height as usize,
        pixels: slice::from_raw_parts(pixels, bytes),
    })
}

/// Borrows the caller's mask/depth plane for the duration of a call after the
/// same dimension, exact-length and pointer checks as `plane()`. The values
/// are neither copied nor modified.
unsafe fn plane_ref<'a>(values: *const f32, length: usize, width: u32, height: u32) -> Result<FloatPlaneRef<'a>, i32> {
    let count = checked_dimensions(width, height)?;
    if length != count {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    if count == 0 {
        return Ok(FloatPlaneRef { width: width as usize, height: height as usize, values: &[] });
    }
    if values.is_null() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(FloatPlaneRef {
        width: width as usize,
        height: height as usize,
        values: slice::from_raw_parts(values, count),
    })
}

fn check_f32_output(out: *mut f32, capacity: usize, needed: usize) -> Result<(), i32> {
    if capacity < needed || (needed > 0 && out.is_null()) {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(())
}

unsafe fn write_f32(out: *mut f32, values: &[f32]) {
    if !values.is_empty() {
        slice::from_raw_parts_mut(out, values.len()).copy_from_slice(values);
    }
}

fn rows_slice<'a>(rows: *const f32, row_count: usize) -> Result<Option<&'a [f32]>, i32> {
    if row_count > MAX_RIG_ROWS {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    if rows.is_null() {
        return if row_count == 0 { Ok(None) } else { Err(CASTOR_INVALID_ARGUMENT) };
    }
    Ok(Some(unsafe { slice::from_raw_parts(rows, row_count) }))
}

crate::castor_ffi! {
    /// Diffusion inpainting of `hole` inside the inclusive region of an RGBA8
    /// premultiplied bitmap. `hole` holds one byte per region pixel.
    fn castor_rig_fill_hole(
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
        if rgba.is_null() || hole.is_null() || working_max_dimension == 0 || working_max_dimension > MAX_RIG_DIMENSION {
            return CASTOR_INVALID_ARGUMENT;
        }
        if width == 0 || height == 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(pixels_count) = checked_dimensions(width, height).ok() else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let Some(byte_count) = pixels_count.checked_mul(4) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if rgba_length < byte_count {
            return CASTOR_INVALID_ARGUMENT;
        }
        if max_x <= min_x || max_y <= min_y {
            return CASTOR_OK;
        }
        if max_x >= width || max_y >= height {
            return CASTOR_INVALID_ARGUMENT;
        }
        let region_width = (max_x - min_x + 1) as usize;
        let region_height = (max_y - min_y + 1) as usize;
        let Some(mask_count) = region_width.checked_mul(region_height) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if hole_length < mask_count {
            return CASTOR_INVALID_ARGUMENT;
        }
        let pixels = slice::from_raw_parts_mut(rgba, byte_count);
        let mask = slice::from_raw_parts(hole, mask_count);
        let region = Region { min_x: min_x as usize, min_y: min_y as usize, max_x: max_x as usize, max_y: max_y as usize };
        let settings = Settings { working_max_dimension: working_max_dimension as usize, iterations: iterations as usize };
        match fill_hole(pixels, width as usize, height as usize, region, mask, settings) {
            Ok(()) => CASTOR_OK,
            Err(FillError::OutOfMemory) => CASTOR_INTERNAL_ERROR,
            Err(FillError::InvalidBitmap | FillError::InvalidRegion | FillError::InvalidMask) => CASTOR_INVALID_ARGUMENT,
        }
    }
}

use castor_rig::image::{Bitmap, BitmapRef, FloatPlane, FloatPlaneRef};
use castor_rig::subject_mask;

crate::castor_ffi! {
    /// Border-colour flood fill on a premultiplied RGBA8 bitmap. Writes
    /// width*height mask values and sets `out_found` to 0 when no plausible
    /// background was found (the mask is then untouched).
    fn castor_rig_border_background_mask(
        pixels: *const u8,
        pixel_length: usize,
        width: u32,
        height: u32,
        out_mask: *mut f32,
        mask_length: usize,
        out_found: *mut u8,
    ) -> i32 {
        let Ok(pixels_count) = checked_dimensions(width, height) else { return CASTOR_INVALID_ARGUMENT };
        if out_mask.is_null() || out_found.is_null() || mask_length < pixels_count {
            return CASTOR_INVALID_ARGUMENT;
        }
        let b = match bitmap(pixels, pixel_length, width, height) {
            Ok(b) => b,
            Err(status) => return status,
        };
        match subject_mask::border_background_mask(&b) {
            Some(mask) => {
                if mask.values.len() != pixels_count {
                    return CASTOR_INTERNAL_ERROR;
                }
                write_f32(out_mask, &mask.values);
                *out_found = 1;
            }
            None => *out_found = 0,
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Edge-aware upsampling of a mask to `full`'s size (all sizes non-zero).
    fn castor_rig_guided_upsample(
        source: *const f32,
        source_length: usize,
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
        if source_width == 0 || source_height == 0 || full_width == 0 || full_height == 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Ok(full_count) = checked_dimensions(full_width, full_height) else { return CASTOR_INVALID_ARGUMENT };
        if let Err(status) = check_f32_output(out_mask, mask_length, full_count) {
            return status;
        }
        let plane = match plane(source, source_length, source_width, source_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let low = match bitmap(low_pixels, low_length, low_width, low_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let full = match bitmap(full_pixels, full_length, full_width, full_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let result = subject_mask::guided_upsampled(&plane, &low, &full);
        if result.values.len() != full_count {
            return CASTOR_INTERNAL_ERROR;
        }
        write_f32(out_mask, &result.values);
        CASTOR_OK
    }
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

crate::castor_ffi! {
    /// SubjectMaskBoundaryRefinement.refine. `out_mask` receives width*height
    /// values (the refined mask when accepted, otherwise the input); `out_stats`
    /// receives removed fraction, edge alignment before and after, tolerance.
    fn castor_rig_refine_mask(
        mask: *const f32,
        mask_length: usize,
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
        let Ok(mask_count) = checked_dimensions(mask_width, mask_height) else { return CASTOR_INVALID_ARGUMENT };
        if options.is_null() || out_stats.is_null() || out_accepted.is_null()
            || out_length < mask_count || (mask_count > 0 && out_mask.is_null())
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mask = match plane(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let image = match bitmap(pixels, pixel_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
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
        let r = mask_refinement::refine(&mask, &image, options);
        if r.mask.values.len() != mask_count {
            return CASTOR_INTERNAL_ERROR;
        }
        write_f32(out_mask, &r.mask.values);
        let stats = slice::from_raw_parts_mut(out_stats, 4);
        stats.copy_from_slice(&[r.removed_fraction, r.edge_alignment_before, r.edge_alignment_after, r.tolerance]);
        *out_accepted = r.accepted as u8;
        CASTOR_OK
    }
}

use castor_rig::mask_fusion::{self, FusionOptions};

/// Mirrors `CastorFusionOptions` in castor_rig.h.
#[repr(C)]
pub struct CastorFusionOptions {
    pub margin_fraction: f32,
    pub minimum_agreement: f32,
    pub probability_floor: f32,
    pub probability_ceiling: f32,
    pub maximum_addition_half_thickness: f32,
}

fn fusion_options(o: &CastorFusionOptions) -> FusionOptions {
    FusionOptions {
        margin_fraction: o.margin_fraction,
        minimum_agreement: o.minimum_agreement,
        probability_floor: o.probability_floor,
        probability_ceiling: o.probability_ceiling,
        maximum_addition_half_thickness: o.maximum_addition_half_thickness,
    }
}

crate::castor_ffi! {
    /// SubjectMaskFusion.fuse; `out_found` 0 = nil.
    fn castor_rig_fuse_masks(
        vision: *const f32,
        vision_length: usize,
        vision_width: u32,
        vision_height: u32,
        model: *const f32,
        model_length: usize,
        model_width: u32,
        model_height: u32,
        options: *const CastorFusionOptions,
        out_mask: *mut f32,
        out_length: usize,
        out_agreement: *mut f32,
        out_found: *mut u8,
    ) -> i32 {
        let Ok(vision_count) = checked_dimensions(vision_width, vision_height) else { return CASTOR_INVALID_ARGUMENT };
        if options.is_null() || out_agreement.is_null() || out_found.is_null()
            || out_length < vision_count || (vision_count > 0 && out_mask.is_null())
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let v = match plane(vision, vision_length, vision_width, vision_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let m = match plane(model, model_length, model_width, model_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        match mask_fusion::fuse(&v, &m, &fusion_options(&*options)) {
            Some((mask, agreement)) => {
                if mask.values.len() != vision_count {
                    return CASTOR_INTERNAL_ERROR;
                }
                write_f32(out_mask, &mask.values);
                *out_agreement = agreement;
                *out_found = 1;
            }
            None => *out_found = 0,
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// SubjectMaskFusion.modelOnly; `out_found` 0 = nil.
    fn castor_rig_model_only_mask(
        model: *const f32,
        model_length: usize,
        width: u32,
        height: u32,
        options: *const CastorFusionOptions,
        out_mask: *mut f32,
        out_length: usize,
        out_found: *mut u8,
    ) -> i32 {
        let Ok(count) = checked_dimensions(width, height) else { return CASTOR_INVALID_ARGUMENT };
        if options.is_null() || out_found.is_null() || out_length < count || (count > 0 && out_mask.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let m = match plane(model, model_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        match mask_fusion::model_only(&m, &fusion_options(&*options)) {
            Some(mask) => {
                if mask.values.len() != count {
                    return CASTOR_INTERNAL_ERROR;
                }
                write_f32(out_mask, &mask.values);
                *out_found = 1;
            }
            None => *out_found = 0,
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// SubjectCandidates components: writes up to `capacity` entries of
    /// (id, pixel count, min x, min y, max x, max y) and returns the total count
    /// through `out_count`.
    fn castor_rig_subject_components(
        mask: *const f32,
        mask_length: usize,
        width: u32,
        height: u32,
        out_components: *mut u64,
        capacity: usize,
        out_count: *mut usize,
    ) -> i32 {
        if out_count.is_null() || (out_components.is_null() && capacity > 0) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let m = match plane(mask, mask_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let (components, _) = mask_fusion::detect(&m);
        if components.len() > MAX_RIG_COMPONENTS {
            return CASTOR_INVALID_ARGUMENT;
        }
        let written = components.len().min(capacity);
        if written > 0 {
            let Some(layout_count) = written.checked_mul(6) else { return CASTOR_INVALID_ARGUMENT };
            let out = slice::from_raw_parts_mut(out_components, layout_count);
            for (k, c) in components.iter().take(written).enumerate() {
                out[k * 6..k * 6 + 6].copy_from_slice(&[c.id as u64, c.pixel_count as u64, c.min_x as u64, c.min_y as u64, c.max_x as u64, c.max_y as u64]);
            }
        }
        *out_count = components.len();
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// SubjectCandidates.mask(in:selecting:); `out_found` 0 = nil.
    fn castor_rig_select_subject(
        mask: *const f32,
        mask_length: usize,
        width: u32,
        height: u32,
        candidate: u64,
        out_mask: *mut f32,
        out_length: usize,
        out_found: *mut u8,
    ) -> i32 {
        let Ok(count) = checked_dimensions(width, height) else { return CASTOR_INVALID_ARGUMENT };
        if out_found.is_null() || out_length < count || (count > 0 && out_mask.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let m = match plane(mask, mask_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let selected = usize::try_from(candidate).ok().and_then(|c| mask_fusion::select(&m, c));
        match selected {
            Some(result) => {
                if result.values.len() != count {
                    return CASTOR_INTERNAL_ERROR;
                }
                write_f32(out_mask, &result.values);
                *out_found = 1;
            }
            None => *out_found = 0,
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// SubjectCandidates.extractionMask(_:supportedBy:); writes extraction-size values.
    fn castor_rig_supported_extraction_mask(
        extraction: *const f32,
        extraction_length: usize,
        extraction_width: u32,
        extraction_height: u32,
        selected: *const f32,
        selected_length: usize,
        selected_width: u32,
        selected_height: u32,
        out_mask: *mut f32,
        out_length: usize,
    ) -> i32 {
        let Ok(count) = checked_dimensions(extraction_width, extraction_height) else { return CASTOR_INVALID_ARGUMENT };
        if out_length < count || (count > 0 && out_mask.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let e = match plane(extraction, extraction_length, extraction_width, extraction_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let s = match plane(selected, selected_length, selected_width, selected_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let result = mask_fusion::extraction_mask(&e, &s);
        if result.values.len() != count {
            return CASTOR_INTERNAL_ERROR;
        }
        write_f32(out_mask, &result.values);
        CASTOR_OK
    }
}

use castor_rig::depth::{self, Plan, Ribbon};
use castor_rig::image::Rect;

/// Head, left eye, right eye and mouth rects as x, y, width, height (Double).
unsafe fn read_plan(rects: *const f64) -> Option<Plan> {
    if rects.is_null() {
        return None;
    }
    let r = slice::from_raw_parts(rects, 16);
    let rect = |k: usize| Rect { x: r[k * 4], y: r[k * 4 + 1], w: r[k * 4 + 2], h: r[k * 4 + 3] };
    Some(Plan { head: rect(0), eye_left: rect(1), eye_right: rect(2), mouth: rect(3) })
}

crate::castor_ffi! {
    /// Depth estimation. `strategy` 0 = row ellipse (SilhouetteDepthEstimator),
    /// 1 = face-aware ribbon (needs plan and source). `rows` may be null for no
    /// side thickness. Writes mask-size depths.
    fn castor_rig_estimate_depth(
        strategy: i32,
        mask: *const f32,
        mask_length: usize,
        width: u32,
        height: u32,
        rows: *const f32,
        row_count: usize,
        default_thickness: f32,
        boundary_ribbon_pixels: f32,
        plan_rects: *const f64,
        pixels: *const u8,
        pixel_length: usize,
        source_width: u32,
        source_height: u32,
        out_depth: *mut f32,
        out_length: usize,
    ) -> i32 {
        if strategy != 0 && strategy != 1 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Ok(count) = checked_dimensions(width, height) else { return CASTOR_INVALID_ARGUMENT };
        if out_length < count || (count > 0 && out_depth.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let thickness = match rows_slice(rows, row_count) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let m = match plane(mask, mask_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let result = match strategy {
            0 => depth::silhouette(&m, thickness, default_thickness),
            1 => {
                let (Some(plan), Some(source)) = (read_plan(plan_rects), match bitmap(pixels, pixel_length, source_width, source_height) {
                    Ok(v) => Some(v),
                    Err(status) => return status,
                }) else {
                    return CASTOR_INVALID_ARGUMENT;
                };
                depth::face_aware(&Ribbon { default_thickness, boundary_ribbon_pixels }, &m, thickness, &plan, &source)
            }
            _ => return CASTOR_INVALID_ARGUMENT,
        };
        if result.values.len() != count {
            return CASTOR_INTERNAL_ERROR;
        }
        write_f32(out_depth, &result.values);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// FaceAwareRibbonDepthEstimator.diagnostics: writes boundary depth,
    /// fringe-face separation and fringe coverage into `out_values`.
    fn castor_rig_depth_diagnostics(
        depth_values: *const f32,
        depth_length: usize,
        depth_width: u32,
        depth_height: u32,
        mask: *const f32,
        mask_length: usize,
        width: u32,
        height: u32,
        rows: *const f32,
        row_count: usize,
        default_thickness: f32,
        boundary_ribbon_pixels: f32,
        includes_fringe_relief: u8,
        plan_rects: *const f64,
        pixels: *const u8,
        pixel_length: usize,
        source_width: u32,
        source_height: u32,
        out_values: *mut f32,
    ) -> i32 {
        if out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let thickness = match rows_slice(rows, row_count) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let d = match plane(depth_values, depth_length, depth_width, depth_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let m = match plane(mask, mask_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let Some(plan) = read_plan(plan_rects) else { return CASTOR_INVALID_ARGUMENT };
        let source = match bitmap(pixels, pixel_length, source_width, source_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let (a, b, c) = depth::diagnostics(&Ribbon { default_thickness, boundary_ribbon_pixels }, &d, &m, &plan, &source, thickness, includes_fringe_relief != 0);
        let out = slice::from_raw_parts_mut(out_values, 3);
        out.copy_from_slice(&[a, b, c]);
        CASTOR_OK
    }
}

use castor_rig::layers::{self, Envelope, LayerPlan};

/// Mirrors `CastorLayerPlan` in castor_rig.h. Rects are x, y, width, height.
#[repr(C)]
pub struct CastorLayerPlan {
    pub image_width: u32,
    pub image_height: u32,
    pub subject: [f64; 4],
    pub head: [f64; 4],
    pub eye_left: [f64; 4],
    pub eye_right: [f64; 4],
    pub mouth: [f64; 4],
    pub collar_height: f64,
    pub eye_left_landmarks: *const f64,
    pub eye_left_landmark_count: usize,
    pub eye_right_landmarks: *const f64,
    pub eye_right_landmark_count: usize,
    pub horizontal_opaque_depth: f32,
    pub vertical_opaque_depth: f32,
    pub horizontal_extent: f32,
    pub vertical_extent: f32,
    pub eye_left_hidden: u8,
    pub eye_right_hidden: u8,
}

unsafe fn landmark_points(ptr: *const f64, count: usize) -> Result<Vec<(f64, f64)>, i32> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if ptr.is_null() || count > MAX_RIG_VERTICES {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let Some(value_count) = count.checked_mul(2) else {
        return Err(CASTOR_INVALID_ARGUMENT);
    };
    let mut points = Vec::new();
    reserve_exact(&mut points, count)?;
    for chunk in slice::from_raw_parts(ptr, value_count).chunks(2) {
        points.push((chunk[0], chunk[1]));
    }
    Ok(points)
}

pub const LAYER_COUNT: usize = 11;

unsafe fn layer_plan(p: &CastorLayerPlan) -> Result<(LayerPlan, Envelope), i32> {
    let rect = |r: [f64; 4]| Rect { x: r[0], y: r[1], w: r[2], h: r[3] };
    let _ = checked_dimensions(p.image_width, p.image_height)?;
    let mut rects = [rect(p.subject), rect(p.head), rect(p.eye_left), rect(p.eye_right), rect(p.mouth)];
    for r in rects.iter_mut() {
        if !r.x.is_finite() || !r.y.is_finite() || !r.w.is_finite() || !r.h.is_finite() {
            return Err(CASTOR_INVALID_ARGUMENT);
        }
    }
    if !p.collar_height.is_finite()
        || !p.horizontal_opaque_depth.is_finite()
        || !p.vertical_opaque_depth.is_finite()
        || !p.horizontal_extent.is_finite()
        || !p.vertical_extent.is_finite()
    {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let eye_left_landmarks = landmark_points(p.eye_left_landmarks, p.eye_left_landmark_count)?;
    let eye_right_landmarks = landmark_points(p.eye_right_landmarks, p.eye_right_landmark_count)?;
    Ok((
        LayerPlan {
            image_width: p.image_width as usize,
            image_height: p.image_height as usize,
            subject: rects[0],
            head: rects[1],
            eye_left: rects[2],
            eye_right: rects[3],
            mouth: rects[4],
            collar_height: p.collar_height,
            eye_left_landmarks,
            eye_right_landmarks,
            eye_left_hidden: p.eye_left_hidden != 0,
            eye_right_hidden: p.eye_right_hidden != 0,
        },
        Envelope {
            horizontal_opaque_depth: p.horizontal_opaque_depth,
            vertical_opaque_depth: p.vertical_opaque_depth,
            horizontal_extent: p.horizontal_extent,
            vertical_extent: p.vertical_extent,
        },
    ))
}

/// Extracted layers: body, neck seam, head, left eye, right eye, mouth,
/// mouth cavity, then optional left/right pupil white and iris layers.
pub struct CastorLayers {
    layers: [Bitmap; 7],
    left_pupil: Option<layers::ExtractedPupil>,
    right_pupil: Option<layers::ExtractedPupil>,
    poisoned: AtomicBool,
}

impl FfiHandle for CastorLayers {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

crate::castor_ffi! {
    /// LayerFactory.extract. `inpainted` may be null. The caller reads the
    /// layers with `castor_rig_layers_get` and releases them with
    /// `castor_rig_layers_destroy`.
    fn castor_rig_extract_layers(
        pixels: *const u8,
        pixel_length: usize,
        width: u32,
        height: u32,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        plan: *const CastorLayerPlan,
        sharpen_mask_edges: u8,
        inpainted: *const u8,
        inpainted_length: usize,
        inpainted_width: u32,
        inpainted_height: u32,
        out_layers: *mut *mut CastorLayers,
    ) -> i32 {
        if out_layers.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let source = match bitmap_ref(pixels, pixel_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let m = match plane_ref(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        if plan.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let (plan, envelope) = match layer_plan(&*plan) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let inpainted = if inpainted.is_null() {
            None
        } else {
            match bitmap_ref(inpainted, inpainted_length, inpainted_width, inpainted_height) {
                Ok(b) => Some(b),
                Err(status) => return status,
            }
        };
        let e = layers::extract(&source, &m, &plan, sharpen_mask_edges != 0, inpainted.as_ref(), &envelope);
        let layers::Extracted {
            body, neck_seam, head, eye_left, eye_right, mouth, mouth_cavity, eye_left_pupil, eye_right_pupil,
        } = e;
        *out_layers = Box::into_raw(Box::new(CastorLayers {
            layers: [body, neck_seam, head, eye_left, eye_right, mouth, mouth_cavity],
            left_pupil: eye_left_pupil,
            right_pupil: eye_right_pupil,
            poisoned: AtomicBool::new(false),
        }));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Layer `index` (0...10): size, a borrowed pointer to its RGBA8 bytes and
    /// `out_present` (1 = bitmap exists, including zero-sized; 0 = absent
    /// pupil layer, with width/height 0 and pixels null).
    fn castor_rig_layers_get(
        layers: *const CastorLayers,
        index: usize,
        out_width: *mut u32,
        out_height: *mut u32,
        out_pixels: *mut *const u8,
        out_present: *mut u8,
    ) handle(layers) -> i32 {
        if layers.is_null() || index >= LAYER_COUNT || out_width.is_null() || out_height.is_null()
            || out_pixels.is_null() || out_present.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let layers = &*layers;
        let found: Option<&Bitmap> = match index {
            0..=6 => Some(&layers.layers[index]),
            7 => layers.left_pupil.as_ref().map(|p| &p.white),
            8 => layers.left_pupil.as_ref().map(|p| &p.iris),
            9 => layers.right_pupil.as_ref().map(|p| &p.white),
            10 => layers.right_pupil.as_ref().map(|p| &p.iris),
            _ => None,
        };
        match found {
            Some(b) => {
                *out_width = b.width as u32;
                *out_height = b.height as u32;
                *out_pixels = b.pixels.as_ptr();
                *out_present = 1;
            }
            None => {
                *out_width = 0;
                *out_height = 0;
                *out_pixels = std::ptr::null();
                *out_present = 0;
            }
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Pupil travel for side 0 (left) or 1 (right): `out_present` is 1 when a
    /// split exists and `out_travel` receives x, y in source pixels.
    fn castor_rig_layers_pupil_travel(
        layers: *const CastorLayers,
        right: u8,
        out_present: *mut u8,
        out_travel: *mut f32,
    ) handle(layers) -> i32 {
        if layers.is_null() || right > 1 || out_present.is_null() || out_travel.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let pupil = if right == 0 { &(*layers).left_pupil } else { &(*layers).right_pupil };
        match pupil {
            Some(p) => {
                *out_present = 1;
                let out = slice::from_raw_parts_mut(out_travel, 2);
                out.copy_from_slice(&p.travel);
            }
            None => *out_present = 0,
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_rig_layers_destroy(layers: *mut CastorLayers) -> () {
        if !layers.is_null() {
            drop(Box::from_raw(layers));
        }
    }
}

crate::castor_ffi! {
    /// LayerFactory.occlusionRepairMask: writes width*height*4 bytes; `out_found`
    /// is 0 when nothing needs repair.
    fn castor_rig_occlusion_repair_mask(
        pixels: *const u8,
        pixel_length: usize,
        width: u32,
        height: u32,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        plan: *const CastorLayerPlan,
        sharpen_mask_edges: u8,
        out_pixels: *mut u8,
        out_length: usize,
        out_found: *mut u8,
    ) -> i32 {
        let Ok(pixel_count) = checked_dimensions(width, height) else { return CASTOR_INVALID_ARGUMENT };
        let Some(byte_count) = pixel_count.checked_mul(4) else { return CASTOR_INVALID_ARGUMENT };
        if out_found.is_null() || out_length < byte_count || (byte_count > 0 && out_pixels.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let source = match bitmap_ref(pixels, pixel_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let m = match plane_ref(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        if plan.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let (plan, envelope) = match layer_plan(&*plan) {
            Ok(v) => v,
            Err(status) => return status,
        };
        match layers::occlusion_repair_mask(&source, &m, &plan, sharpen_mask_edges != 0, &envelope) {
            Some(b) => {
                if b.pixels.len() != byte_count {
                    return CASTOR_INTERNAL_ERROR;
                }
                if byte_count > 0 {
                    slice::from_raw_parts_mut(out_pixels, byte_count).copy_from_slice(&b.pixels);
                }
                *out_found = 1;
            }
            None => *out_found = 0,
        }
        CASTOR_OK
    }
}

use castor_rig::integrity::{self, IntegrityPart};

/// Mirrors `CastorIntegrityPart` in castor_rig.h; arrays are x, y pairs.
#[repr(C)]
pub struct CastorIntegrityPart {
    pub uvs: *const f32,
    pub uv_count: usize,
    pub indices: *const u32,
    pub index_count: usize,
    pub opacity: f32,
    pub evaluated: *const f32,
    pub evaluated_count: usize,
    pub reference: *const f32,
    pub reference_count: usize,
    pub alpha: *const f32,
    pub alpha_width: u32,
    pub alpha_height: u32,
    pub unknown: *const f32,
    pub unknown_width: u32,
    pub unknown_height: u32,
}

unsafe fn pairs_required<'a>(p: *const f32, n: usize) -> Result<&'a [[f32; 2]], i32> {
    if n > MAX_RIG_VERTICES {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    if n == 0 {
        return Ok(&[]);
    }
    if p.is_null() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(slice::from_raw_parts(p as *const [f32; 2], n))
}

unsafe fn pairs_optional<'a>(p: *const f32, n: usize) -> Result<Option<&'a [[f32; 2]]>, i32> {
    if n > MAX_RIG_VERTICES {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    if p.is_null() {
        return if n == 0 { Ok(None) } else { Err(CASTOR_INVALID_ARGUMENT) };
    }
    Ok(Some(if n == 0 { &[] } else { slice::from_raw_parts(p as *const [f32; 2], n) }))
}

unsafe fn optional_plane(values: *const f32, width: u32, height: u32) -> Result<Option<FloatPlane>, i32> {
    if values.is_null() {
        return if width == 0 && height == 0 { Ok(None) } else { Err(CASTOR_INVALID_ARGUMENT) };
    }
    let count = checked_dimensions(width, height)?;
    Ok(Some(plane(values, count, width, height)?))
}

fn integrity_canvas_pixels(width: i64, height: i64, resolution: i64) -> Result<usize, i32> {
    if width <= 0 || height <= 0 || resolution <= 0
        || width > MAX_RIG_DIMENSION as i64 || height > MAX_RIG_DIMENSION as i64
        || resolution > MAX_RIG_DIMENSION as i64
    {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let (w, h) = if width >= height {
        (resolution, 1i64.max((height as f32 / width as f32 * resolution as f32).round() as i64))
    } else {
        (1i64.max((width as f32 / height as f32 * resolution as f32).round() as i64), resolution)
    };
    let pixels = (w as usize).checked_mul(h as usize).ok_or(CASTOR_INVALID_ARGUMENT)?;
    if pixels > MAX_RIG_PIXELS {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(pixels)
}

crate::castor_ffi! {
    /// RigIntegrityMetrics.measure (2D): parts in draw order. Writes inversion
    /// count and hole / ghost / unknown-exposure areas.
    fn castor_rig_integrity(
        parts: *const CastorIntegrityPart,
        part_count: usize,
        image_width: i64,
        image_height: i64,
        raster_resolution: i64,
        out_inversions: *mut i64,
        out_areas: *mut f32,
    ) -> i32 {
        if (parts.is_null() && part_count > 0) || out_inversions.is_null() || out_areas.is_null()
            || part_count > MAX_RIG_PARTS
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(status) = integrity_canvas_pixels(image_width, image_height, raster_resolution) {
            return status;
        }
        let raw: &[CastorIntegrityPart] = if part_count == 0 { &[] } else { slice::from_raw_parts(parts, part_count) };
        for p in raw {
            if p.uv_count > MAX_RIG_VERTICES || p.index_count > MAX_RIG_INDICES
                || p.evaluated_count > MAX_RIG_VERTICES || p.reference_count > MAX_RIG_VERTICES
            {
                return CASTOR_INVALID_ARGUMENT;
            }
            if p.index_count > 0 && p.indices.is_null() {
                return CASTOR_INVALID_ARGUMENT;
            }
            if let Err(status) = pairs_required(p.uvs, p.uv_count) {
                return status;
            }
            if let Err(status) = pairs_optional(p.evaluated, p.evaluated_count) {
                return status;
            }
            if let Err(status) = pairs_optional(p.reference, p.reference_count) {
                return status;
            }
        }
        let mut planes: Vec<(Option<FloatPlane>, Option<FloatPlane>)> = Vec::new();
        if let Err(status) = reserve_exact(&mut planes, raw.len()) {
            return status;
        }
        for p in raw {
            let a = match optional_plane(p.alpha, p.alpha_width, p.alpha_height) {
                Ok(v) => v,
                Err(status) => return status,
            };
            let u = match optional_plane(p.unknown, p.unknown_width, p.unknown_height) {
                Ok(v) => v,
                Err(status) => return status,
            };
            planes.push((a, u));
        }
        let mut list: Vec<IntegrityPart> = Vec::new();
        if let Err(status) = reserve_exact(&mut list, raw.len()) {
            return status;
        }
        for (p, (a, u)) in raw.iter().zip(&planes) {
            let uvs = match pairs_required(p.uvs, p.uv_count) {
                Ok(v) => v,
                Err(status) => return status,
            };
            let indices: &[u32] = if p.index_count == 0 { &[] } else { slice::from_raw_parts(p.indices, p.index_count) };
            let evaluated = match pairs_optional(p.evaluated, p.evaluated_count) {
                Ok(v) => v,
                Err(status) => return status,
            };
            let reference = match pairs_optional(p.reference, p.reference_count) {
                Ok(v) => v,
                Err(status) => return status,
            };
            list.push(IntegrityPart {
                uvs,
                indices,
                opacity: p.opacity,
                evaluated,
                reference,
                alpha: a.as_ref(),
                unknown: u.as_ref(),
            });
        }
        let r = integrity::measure(&list, image_width, image_height, raster_resolution);
        *out_inversions = r.mesh_inversion_count;
        let areas = slice::from_raw_parts_mut(out_areas, 3);
        areas.copy_from_slice(&[r.hole_area, r.ghost_area, r.unknown_exposure]);
        CASTOR_OK
    }
}

use castor_rig::plan as part_plan;

crate::castor_ffi! {
    /// PartPlanner.plan. `layout_rects`: head, left eye, right eye, mouth (16
    /// doubles); `layout_hidden` bit 0 left eye, bit 1 right eye. Writes
    /// subject, head, left eye, right eye, mouth rects and collar height
    /// (21 doubles) plus `out_hidden` (same bit layout).
    fn castor_rig_part_plan(
        layout_rects: *const f64,
        layout_hidden: u8,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        image_width: i64,
        image_height: i64,
        out_values: *mut f64,
        out_length: usize,
        out_hidden: *mut u8,
    ) -> i32 {
        if out_values.is_null() || out_hidden.is_null() || out_length < 21 {
            return CASTOR_INVALID_ARGUMENT;
        }
        if image_width <= 0 || image_height <= 0
            || image_width > MAX_RIG_DIMENSION as i64 || image_height > MAX_RIG_DIMENSION as i64
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(p) = read_plan(layout_rects) else { return CASTOR_INVALID_ARGUMENT };
        for rect in [p.head, p.eye_left, p.eye_right, p.mouth] {
            if !rect.x.is_finite() || !rect.y.is_finite() || !rect.w.is_finite() || !rect.h.is_finite() {
                return CASTOR_INVALID_ARGUMENT;
            }
        }
        let m = match plane(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let layout = part_plan::Layout {
            head: p.head,
            eye_left: p.eye_left,
            eye_right: p.eye_right,
            mouth: p.mouth,
            hidden: layout_hidden & 3,
        };
        let result = part_plan::part_plan(&layout, &m, image_width, image_height);
        let out = slice::from_raw_parts_mut(out_values, 21);
        for (k, rect) in [result.subject, result.head, result.eye_left, result.eye_right, result.mouth].iter().enumerate() {
            out[k * 4..k * 4 + 4].copy_from_slice(&[rect.x, rect.y, rect.w, rect.h]);
        }
        out[20] = result.collar_height;
        *out_hidden = result.hidden;
        CASTOR_OK
    }
}

fn mouth_keyform_offsets(
    vertices: *const f32,
    vertex_count: usize,
    out_offsets: *mut f32,
    out_length: usize,
    cavity: bool,
) -> i32 {
    if vertex_count > MAX_RIG_VERTICES || out_offsets.is_null() {
        return CASTOR_INVALID_ARGUMENT;
    }
    if vertices.is_null() && vertex_count > 0 {
        return CASTOR_INVALID_ARGUMENT;
    }
    let Some(output_floats) = vertex_count.checked_mul(8) else { return CASTOR_INVALID_ARGUMENT };
    if out_length < output_floats {
        return CASTOR_INVALID_ARGUMENT;
    }
    let v: &[[f32; 2]] = if vertex_count == 0 { &[] } else { unsafe { slice::from_raw_parts(vertices as *const [f32; 2], vertex_count) } };
    if v.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
        return CASTOR_INVALID_ARGUMENT;
    }
    let keys = if cavity {
        part_plan::mouth_cavity_keyforms(v)
    } else {
        part_plan::mouth_warp_keyforms(v)
    };
    if keys.len() != 4 || keys.iter().any(|key| key.len() != vertex_count) {
        return CASTOR_INTERNAL_ERROR;
    }
    let out = if output_floats == 0 { &mut [][..] } else { unsafe { slice::from_raw_parts_mut(out_offsets, output_floats) } };
    for (k, key) in keys.iter().enumerate() {
        for (i, o) in key.iter().enumerate() {
            let index = (k * vertex_count + i) * 2;
            out[index] = o[0];
            out[index + 1] = o[1];
        }
    }
    CASTOR_OK
}

crate::castor_ffi! {
    /// LayerFactory.mouthWarpKeyforms: writes 4 * vertex_count x, y offsets.
    fn castor_rig_mouth_warp_keyforms(
        vertices: *const f32,
        vertex_count: usize,
        out_offsets: *mut f32,
        out_length: usize,
    ) -> i32 {
        mouth_keyform_offsets(vertices, vertex_count, out_offsets, out_length, false)
    }
}

crate::castor_ffi! {
    /// LayerFactory.mouthCavityKeyforms: writes 4 * vertex_count x, y offsets.
    fn castor_rig_mouth_cavity_keyforms(
        vertices: *const f32,
        vertex_count: usize,
        out_offsets: *mut f32,
        out_length: usize,
    ) -> i32 {
        mouth_keyform_offsets(vertices, vertex_count, out_offsets, out_length, true)
    }
}

crate::castor_ffi! {
    /// LayerFactory.mouthCavityRect: mouth rect (x, y, width, height) in, cavity
    /// rect (x, y, width, height) out.
    fn castor_rig_mouth_cavity_rect(mouth_rect: *const f64, out_rect: *mut f64) -> i32 {
        if mouth_rect.is_null() || out_rect.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let r = slice::from_raw_parts(mouth_rect, 4);
        if r.iter().any(|v| !v.is_finite()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let rect = part_plan::mouth_cavity_rect(&Rect { x: r[0], y: r[1], w: r[2], h: r[3] });
        slice::from_raw_parts_mut(out_rect, 4).copy_from_slice(&[rect.x, rect.y, rect.w, rect.h]);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// makeDepthRig's per-vertex depth: `cap` <= 0 or non-finite = uncapped.
    fn castor_rig_sampled_depths(
        vertices: *const f32,
        vertex_count: usize,
        image_width: i64,
        image_height: i64,
        depth: *const f32,
        depth_length: usize,
        depth_width: u32,
        depth_height: u32,
        scale: f32,
        cap: f32,
        has_cap: u8,
        out_depths: *mut f32,
        out_length: usize,
    ) -> i32 {
        if vertex_count > MAX_RIG_VERTICES || out_length < vertex_count
            || (vertex_count > 0 && (vertices.is_null() || out_depths.is_null()))
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let d = match plane(depth, depth_length, depth_width, depth_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let v: &[[f32; 2]] = if vertex_count == 0 { &[] } else { slice::from_raw_parts(vertices as *const [f32; 2], vertex_count) };
        let values = part_plan::sampled_depths(v, image_width, image_height, &d, scale, (has_cap != 0).then_some(cap));
        if values.len() != vertex_count {
            return CASTOR_INTERNAL_ERROR;
        }
        if vertex_count > 0 {
            slice::from_raw_parts_mut(out_depths, vertex_count).copy_from_slice(&values);
        }
        CASTOR_OK
    }
}

use castor_rig::face;

crate::castor_ffi! {
    /// AnimeFaceEstimator.estimateLayout at analysis resolution: writes head,
    /// left eye, right eye and mouth rects (16 doubles) and the confidence;
    /// `out_found` is 0 for nil.
    fn castor_rig_estimate_face(
        pixels: *const u8,
        pixel_length: usize,
        width: u32,
        height: u32,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        out_rects: *mut f64,
        out_confidence: *mut f32,
        out_found: *mut u8,
    ) -> i32 {
        if out_rects.is_null() || out_confidence.is_null() || out_found.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let b = match bitmap(pixels, pixel_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let m = match plane(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        match face::estimate_layout(&b, &m) {
            Some(l) => {
                let out = slice::from_raw_parts_mut(out_rects, 16);
                for (k, r) in [l.head, l.eye_left, l.eye_right, l.mouth].iter().enumerate() {
                    out[k * 4..k * 4 + 4].copy_from_slice(&[r.x, r.y, r.w, r.h]);
                }
                *out_confidence = l.confidence;
                *out_found = 1;
            }
            None => *out_found = 0,
        }
        CASTOR_OK
    }
}

use castor_rig::mascot;

crate::castor_ffi! {
    /// MascotFaceEstimator.layout at analysis resolution. Writes the head,
    /// left eye, right eye and mouth rects (16 doubles, original pixels),
    /// confidence, both six-point lid landmark sets (12 doubles each) and
    /// `out_found` (0 = nil).
    fn castor_rig_mascot_layout(
        pixels: *const u8,
        pixel_length: usize,
        width: u32,
        height: u32,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        scale_x: f64,
        scale_y: f64,
        has_scale_y: u8,
        image_width: i64,
        image_height: i64,
        out_rects: *mut f64,
        out_confidence: *mut f32,
        out_left_landmarks: *mut f64,
        out_right_landmarks: *mut f64,
        out_found: *mut u8,
    ) -> i32 {
        if out_rects.is_null()
            || out_confidence.is_null()
            || out_left_landmarks.is_null()
            || out_right_landmarks.is_null()
            || out_found.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        if !scale_x.is_finite() || (has_scale_y != 0 && !scale_y.is_finite()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        if image_width < 0 || image_height < 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let bitmap = match bitmap(pixels, pixel_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let plane = match plane(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let scale_y = if has_scale_y != 0 { Some(scale_y) } else { None };
        match mascot::layout(&bitmap, &plane, scale_x, scale_y, image_width, image_height) {
            Some(l) => {
                let out = slice::from_raw_parts_mut(out_rects, 16);
                for (k, r) in [l.head, l.eye_left, l.eye_right, l.mouth].iter().enumerate() {
                    out[k * 4..k * 4 + 4].copy_from_slice(&[r.x, r.y, r.w, r.h]);
                }
                *out_confidence = l.confidence;
                for (side, points) in [l.eye_left_landmarks, l.eye_right_landmarks].iter().enumerate() {
                    let out = if side == 0 {
                        slice::from_raw_parts_mut(out_left_landmarks, 12)
                    } else {
                        slice::from_raw_parts_mut(out_right_landmarks, 12)
                    };
                    for (i, p) in points.iter().enumerate() {
                        out[i * 2] = p.0;
                        out[i * 2 + 1] = p.1;
                    }
                }
                *out_found = 1;
            }
            None => *out_found = 0,
        }
        CASTOR_OK
    }
}

use castor_rig::review;

unsafe fn read_rects(rects: *const f64) -> [Rect; 4] {
    let v = slice::from_raw_parts(rects, 16);
    let r = |k: usize| Rect { x: v[k * 4], y: v[k * 4 + 1], w: v[k * 4 + 2], h: v[k * 4 + 3] };
    [r(0), r(1), r(2), r(3)]
}

crate::castor_ffi! {
    /// QualityPairInspector's pixel pass: 64-bin histogram and masked-pixel count.
    fn castor_rig_quality_metrics(
        pixels: *const u8,
        pixel_length: usize,
        width: u32,
        height: u32,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        out_histogram: *mut f32,
        out_masked_count: *mut f32,
    ) -> i32 {
        if out_histogram.is_null() || out_masked_count.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let b = match bitmap(pixels, pixel_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let m = match plane(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let r = review::quality_metrics(&b, &m);
        slice::from_raw_parts_mut(out_histogram, review::HISTOGRAM_BINS).copy_from_slice(&r.histogram);
        *out_masked_count = r.masked_pixel_count;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// FaceLayoutReviewer.review: issue bits in declaration order and confidence.
    fn castor_rig_review_face_layout(
        rects: *const f64,
        confidence: f32,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        image_width: i64,
        image_height: i64,
        out_issues: *mut u32,
        out_confidence: *mut f32,
    ) -> i32 {
        if rects.is_null() || out_issues.is_null() || out_confidence.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let m = match plane(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let (issues, c) = review::review(&read_rects(rects), confidence, &m, image_width, image_height);
        *out_issues = issues;
        *out_confidence = c;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// AnimeLandmarkLayout.layout for the chosen detection: `bbox` 4 doubles,
    /// `points` 28 (x, y, score) triples. Writes 16 rect doubles, confidence,
    /// `out_found` and `out_hidden` (bit 0 left eye, bit 1 right eye).
    fn castor_rig_landmark_layout(
        width: f64,
        height: f64,
        bbox: *const f64,
        points: *const f64,
        out_rects: *mut f64,
        out_confidence: *mut f32,
        out_found: *mut u8,
        out_hidden: *mut u8,
    ) -> i32 {
        if bbox.is_null() || points.is_null() || out_rects.is_null() || out_confidence.is_null()
            || out_found.is_null() || out_hidden.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let b = slice::from_raw_parts(bbox, 4);
        let Some(point_count) = review::LANDMARK_COUNT.checked_mul(3) else { return CASTOR_INTERNAL_ERROR };
        let mut p: Vec<[f64; 3]> = Vec::new();
        if reserve_exact(&mut p, review::LANDMARK_COUNT).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for c in slice::from_raw_parts(points, point_count).chunks(3) {
            // Non-finite scores are rejected so the Swift wrapper falls back to
            // the reference implementation instead of guessing its NaN order.
            if !c[2].is_finite() {
                return CASTOR_INVALID_ARGUMENT;
            }
            p.push([c[0], c[1], c[2]]);
        }
        match review::landmark_layout(width, height, [b[0], b[1], b[2], b[3]], &p) {
            Some(l) => {
                let out = slice::from_raw_parts_mut(out_rects, 16);
                for (k, r) in l.rects.iter().enumerate() {
                    out[k * 4..k * 4 + 4].copy_from_slice(&[r.x, r.y, r.w, r.h]);
                }
                *out_confidence = l.confidence;
                *out_found = 1;
                *out_hidden = (l.eye_left_hidden as u8) | ((l.eye_right_hidden as u8) << 1);
            }
            None => *out_found = 0,
        }
        CASTOR_OK
    }
}

use castor_rig::matte;

unsafe fn read_head_rect(r: *const f64) -> Result<Rect, i32> {
    if r.is_null() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let v = slice::from_raw_parts(r, 4);
    if v.iter().any(|x| !x.is_finite()) {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let rect = Rect { x: v[0], y: v[1], w: v[2], h: v[3] };
    if !rect.x.is_finite() || !rect.y.is_finite() || !rect.w.is_finite() || !rect.h.is_finite() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(rect)
}

crate::castor_ffi! {
    /// MatteCleanup.apply: cleans an estimated cut-out on a background.
    /// `head_rect` is x, y, width, height (4 doubles). Writes width*height*4
    /// source bytes and the cleaned mask (which can be either the input mask
    /// or a source-sized plane) into `out_mask` with capacity
    /// `out_mask_capacity`.
    fn castor_rig_matte_cleanup(
        source: *const u8,
        source_length: usize,
        width: u32,
        height: u32,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        head_rect: *const f64,
        out_pixels: *mut u8,
        out_pixels_length: usize,
        out_mask: *mut f32,
        out_mask_capacity: usize,
        out_mask_width: *mut u32,
        out_mask_height: *mut u32,
    ) -> i32 {
        let Ok(count) = checked_dimensions(width, height) else { return CASTOR_INVALID_ARGUMENT };
        let Some(needed_pixels) = count.checked_mul(4) else { return CASTOR_INVALID_ARGUMENT };
        let Ok(mask_count) = checked_dimensions(mask_width, mask_height) else { return CASTOR_INVALID_ARGUMENT };
        let capacity = count.max(mask_count);
        if out_mask_width.is_null() || out_mask_height.is_null()
            || out_pixels_length != needed_pixels
            || (needed_pixels > 0 && out_pixels.is_null())
            || out_mask_capacity < capacity
            || (capacity > 0 && out_mask.is_null())
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let head = match read_head_rect(head_rect) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let source_bitmap = match bitmap(source, source_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let mask_plane = match plane(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let (result_source, result_mask) = matte::apply(&source_bitmap, &mask_plane, &head);
        let result_mask_count = match result_mask.width.checked_mul(result_mask.height) {
            Some(v) if v <= capacity => v,
            _ => return CASTOR_INTERNAL_ERROR,
        };
        if result_source.width != width as usize || result_source.height != height as usize
            || result_source.pixels.len() != needed_pixels
            || result_mask.values.len() != result_mask_count
        {
            return CASTOR_INTERNAL_ERROR;
        }
        if needed_pixels > 0 {
            slice::from_raw_parts_mut(out_pixels, needed_pixels).copy_from_slice(&result_source.pixels);
        }
        if result_mask_count > 0 {
            slice::from_raw_parts_mut(out_mask, result_mask_count).copy_from_slice(&result_mask.values);
        }
        *out_mask_width = result_mask.width as u32;
        *out_mask_height = result_mask.height as u32;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// RigLayerBuilder.sourceBakingCleanedMask: bakes the decoded mask (with
    /// its edge sharpening) into premultiplied source pixels. If the mask
    /// dimensions differ from the source, copies the source unchanged.
    fn castor_rig_source_bake_cleaned_mask(
        pixels: *const u8,
        pixel_length: usize,
        width: u32,
        height: u32,
        mask: *const f32,
        mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        out_pixels: *mut u8,
        out_length: usize,
    ) -> i32 {
        let Ok(count) = checked_dimensions(width, height) else { return CASTOR_INVALID_ARGUMENT };
        let Some(needed) = count.checked_mul(4) else { return CASTOR_INVALID_ARGUMENT };
        if out_length != needed || (needed > 0 && out_pixels.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let source = match bitmap(pixels, pixel_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let mask_plane = match plane(mask, mask_length, mask_width, mask_height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let baked = matte::source_baking_cleaned_mask(&source, &mask_plane);
        if baked.width != width as usize || baked.height != height as usize || baked.pixels.len() != needed {
            return CASTOR_INTERNAL_ERROR;
        }
        if needed > 0 {
            slice::from_raw_parts_mut(out_pixels, needed).copy_from_slice(&baked.pixels);
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Bitmap.downscaled's area average into a caller-sized `out_pixels`
    /// (`new_width * new_height * 4` bytes).
    fn castor_rig_area_downscale(
        pixels: *const u8,
        pixel_length: usize,
        width: u32,
        height: u32,
        new_width: u32,
        new_height: u32,
        out_pixels: *mut u8,
        out_length: usize,
    ) -> i32 {
        if new_width == 0 || new_height == 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Ok(new_count) = checked_dimensions(new_width, new_height) else { return CASTOR_INVALID_ARGUMENT };
        let Some(needed) = new_count.checked_mul(4) else { return CASTOR_INVALID_ARGUMENT };
        if out_length != needed || (needed > 0 && out_pixels.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let b = match bitmap(pixels, pixel_length, width, height) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let r = b.area_downscaled(new_width as usize, new_height as usize);
        if r.pixels.len() != needed {
            return CASTOR_INTERNAL_ERROR;
        }
        if needed > 0 {
            slice::from_raw_parts_mut(out_pixels, needed).copy_from_slice(&r.pixels);
        }
        CASTOR_OK
    }
}

use castor_rig::following_hair::{self, HairResult, KeyOp, ParamSpec};
use castor_player::{BlobError, Rig};

const MAX_HAIR_BLOB_BYTES: usize = 256 * 1024 * 1024;

/// Mirrors `CastorFollowingHairParam` in castor_rig.h.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CastorFollowingHairParam {
    pub index: u32,
    pub minimum: f32,
    pub maximum: f32,
    pub default_value: f32,
    pub has_descriptor: u8,
    pub pad: [u8; 3],
}

/// Mirrors `CastorFollowingHairInput` in castor_rig.h. `params` order:
/// angleX, angleY, angleZ, touchSquash.
#[repr(C)]
pub struct CastorFollowingHairInput {
    pub image_width: u32,
    pub image_height: u32,
    pub neck_index: i32,
    pub has_side_hair: u8,
    pub has_head_layer: u8,
    pub has_body_layer: u8,
    pub pad: [u8; 5],
    pub params: [CastorFollowingHairParam; 4],
}

/// Result of FollowingHair.apply (owned by the caller until destroy).
pub struct CastorFollowingHair {
    result: HairResult,
    poisoned: AtomicBool,
}

impl FfiHandle for CastorFollowingHair {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

crate::castor_ffi! {
    /// FollowingHair.apply. `rig_blob` is the CRIG version-2 blob written by
    /// Swift's `RustDeformation`. Head/body layer pointers are optional (flags
    /// in `input`). On success `out_result` receives an owned handle; a nil
    /// result ("nothing changed") is success with changed = 0.
    fn castor_rig_following_hair(
        rig_blob: *const u8,
        rig_blob_length: usize,
        input: *const CastorFollowingHairInput,
        head_pixels: *const u8,
        head_length: usize,
        head_width: u32,
        head_height: u32,
        body_pixels: *const u8,
        body_length: usize,
        body_width: u32,
        body_height: u32,
        out_result: *mut *mut CastorFollowingHair,
    ) -> i32 {
        if out_result.is_null() || input.is_null() || rig_blob.is_null()
            || rig_blob_length == 0 || rig_blob_length > MAX_HAIR_BLOB_BYTES
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let input = &*input;
        if checked_dimensions(input.image_width, input.image_height).is_err() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if input.neck_index < -1 {
            return CASTOR_INVALID_ARGUMENT;
        }
        for p in &input.params {
            if p.has_descriptor != 0
                && (!p.minimum.is_finite() || !p.maximum.is_finite() || !p.default_value.is_finite())
            {
                return CASTOR_INVALID_ARGUMENT;
            }
        }
        let rig = match Rig::from_blob(slice::from_raw_parts(rig_blob, rig_blob_length)) {
            Ok(rig) => rig,
            Err(BlobError::OutOfMemory) => return CASTOR_INTERNAL_ERROR,
            Err(BlobError::Invalid) => return CASTOR_INVALID_ARGUMENT,
        };
        if input.neck_index >= 0 && input.neck_index as usize >= rig.parts.len() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut specs: [ParamSpec; 4] = [ParamSpec { descriptor: None, index: None }; 4];
        for (i, p) in input.params.iter().enumerate() {
            let index = if p.index == u32::MAX {
                None
            } else if p.index as usize >= rig.defaults.len() {
                return CASTOR_INVALID_ARGUMENT;
            } else {
                Some(p.index as usize)
            };
            specs[i] = ParamSpec {
                descriptor: (p.has_descriptor != 0).then_some((p.minimum, p.maximum, p.default_value)),
                index,
            };
        }
        let head_layer = if input.has_head_layer != 0 {
            match bitmap(head_pixels, head_length, head_width, head_height) {
                Ok(v) => Some(v),
                Err(status) => return status,
            }
        } else {
            None
        };
        let body_layer = if input.has_body_layer != 0 {
            match bitmap(body_pixels, body_length, body_width, body_height) {
                Ok(v) => Some(v),
                Err(status) => return status,
            }
        } else {
            None
        };
        let neck_index = if input.neck_index >= 0 { Some(input.neck_index as usize) } else { None };
        let result = following_hair::apply(
            &rig,
            input.image_width as usize,
            input.image_height as usize,
            input.has_side_hair != 0,
            neck_index,
            head_layer.as_ref(),
            body_layer.as_ref(),
            &specs,
        );
        *out_result = Box::into_raw(Box::new(CastorFollowingHair {
            result,
            poisoned: AtomicBool::new(false),
        }));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// 1 when FollowingHair.apply changed the rig/layers, else 0.
    fn castor_rig_following_hair_changed(result: *const CastorFollowingHair) handle(result) fallback 0 => i32 {
        if result.is_null() {
            return 0;
        }
        (*result).result.changed as i32
    }
}

crate::castor_ffi! {
    /// 1 when a side hair layer was added, else 0.
    fn castor_rig_following_hair_has_side(result: *const CastorFollowingHair) handle(result) fallback 0 => i32 {
        if result.is_null() {
            return 0;
        }
        (*result).result.has_side as i32
    }
}

crate::castor_ffi! {
    /// Side hair rect (x, y, width, height) as 4 doubles; valid when has_side.
    fn castor_rig_following_hair_side_rect(
        result: *const CastorFollowingHair,
        out_rect: *mut f64,
    ) handle(result) -> i32 {
        if result.is_null() || out_rect.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(rect) = (*result).result.side_rect else {
            return CASTOR_INVALID_STATE;
        };
        slice::from_raw_parts_mut(out_rect, 4).copy_from_slice(&[rect.x, rect.y, rect.w, rect.h]);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Layer `which` (0 side, 1 body): size, borrowed RGBA8 bytes and
    /// `out_present` (1 = exists, including zero-sized; 0 = absent).
    fn castor_rig_following_hair_layer(
        result: *const CastorFollowingHair,
        which: u8,
        out_width: *mut u32,
        out_height: *mut u32,
        out_pixels: *mut *const u8,
        out_present: *mut u8,
    ) handle(result) -> i32 {
        if result.is_null() || out_width.is_null() || out_height.is_null()
            || out_pixels.is_null() || out_present.is_null() || which > 1
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let layer = if which == 0 {
            (*result).result.side_layer.as_ref()
        } else {
            (*result).result.body_layer.as_ref()
        };
        match layer {
            Some(bitmap) => {
                *out_width = bitmap.width as u32;
                *out_height = bitmap.height as u32;
                *out_pixels = bitmap.pixels.as_ptr();
                *out_present = 1;
            }
            None => {
                *out_width = 0;
                *out_height = 0;
                *out_pixels = std::ptr::null();
                *out_present = 0;
            }
        }
        CASTOR_OK
    }
}

unsafe fn key_op<'a>(result: &'a CastorFollowingHair, role: u8, op: u8) -> Result<Option<&'a KeyOp>, i32> {
    let keys = match role {
        0 => &result.result.side_keys,
        1 => &result.result.body_keys,
        2 => &result.result.neck_keys,
        _ => return Err(CASTOR_INVALID_ARGUMENT),
    };
    if op > 1 {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(keys.as_ref().map(|ops| &ops[op as usize]))
}

crate::castor_ffi! {
    /// Keyform op `op` (0 = angleX/angleZ, 1 = angleY/touchSquash) for `role`
    /// (0 side, 1 body, 2 neckSeam). `out_values` points to borrowed floats:
    /// per key x, y, then `vertex_count` pairs of offsets.
    fn castor_rig_following_hair_keyforms(
        result: *const CastorFollowingHair,
        role: u8,
        op: u8,
        out_present: *mut u8,
        out_key_count: *mut u32,
        out_vertex_count: *mut u32,
        out_values: *mut *const f32,
    ) handle(result) -> i32 {
        if result.is_null() || out_present.is_null() || out_key_count.is_null()
            || out_vertex_count.is_null() || out_values.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let op_ref = match key_op(&*result, role, op) {
            Ok(v) => v,
            Err(status) => return status,
        };
        match op_ref {
            Some(keys) => {
                let Ok(key_count) = u32::try_from(keys.key_count) else { return CASTOR_INTERNAL_ERROR };
                let Ok(vertex_count) = u32::try_from(keys.vertex_count) else { return CASTOR_INTERNAL_ERROR };
                *out_present = 1;
                *out_key_count = key_count;
                *out_vertex_count = vertex_count;
                *out_values = if keys.values.is_empty() { std::ptr::null() } else { keys.values.as_ptr() };
            }
            None => {
                *out_present = 0;
                *out_key_count = 0;
                *out_vertex_count = 0;
                *out_values = std::ptr::null();
            }
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_rig_following_hair_destroy(result: *mut CastorFollowingHair) -> () {
        if !result.is_null() {
            drop(Box::from_raw(result));
        }
    }
}

use castor_rig::pose_sweep::{self, PosePart, PosePlane, MAX_POSE_SAMPLES};

const MAX_POSE_BLOB_BYTES: usize = 256 * 1024 * 1024;
const MAX_POSE_PLANES: usize = 1 << 17;
const MAX_POSE_TOTAL_VERTICES: usize = 1 << 20;

/// Mirrors `CastorPoseSweepPart` in castor_rig.h.
#[repr(C)]
pub struct CastorPoseSweepPart {
    pub part_index: u32,
    pub opacity: f32,
    pub uvs: *const f32,
    pub uv_count: usize,
    pub indices: *const u32,
    pub index_count: usize,
}

/// Mirrors `CastorPoseSweepPlane` in castor_rig.h.
#[repr(C)]
pub struct CastorPoseSweepPlane {
    pub part_index: u32,
    pub kind: u8,
    pub pad: [u8; 3],
    pub width: u32,
    pub height: u32,
    pub values: *const f32,
    pub length: usize,
}

unsafe fn read_float_array(ptr: *const f32, count: usize, limit: usize, require_finite: bool) -> Result<Vec<f32>, i32> {
    if count > limit || (count > 0 && ptr.is_null()) {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    let mut values: Vec<f32> = Vec::new();
    if reserve_exact(&mut values, count).is_err() {
        return Err(CASTOR_INTERNAL_ERROR);
    }
    if count > 0 {
        values.extend_from_slice(slice::from_raw_parts(ptr, count));
    }
    if require_finite && values.iter().any(|v| !v.is_finite()) {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(values)
}

crate::castor_ffi! {
    /// PoseSweepValidator.validate (whole loop): evaluates the rig at each
    /// yaw x pitch sample, measures integrity against the draw-order parts and
    /// coverage planes, and returns limits, per-sample metrics and
    /// dispositions (0 accepted, 1 requires review, 2 rejected). Output arrays
    /// hold `yaw_count * pitch_count` entries (areas: 3 floats each).
    fn castor_rig_pose_sweep(
        rig_blob: *const u8,
        rig_blob_length: usize,
        angle_x_index: i32,
        angle_y_index: i32,
        image_width: i64,
        image_height: i64,
        yaws: *const f32,
        yaw_count: usize,
        pitches: *const f32,
        pitch_count: usize,
        maximum_mesh_inversion_count: i64,
        maximum_hole_area: f32,
        maximum_ghost_area: f32,
        maximum_unknown_exposure: f32,
        raster_resolution: i64,
        parts: *const CastorPoseSweepPart,
        part_count: usize,
        planes: *const CastorPoseSweepPlane,
        plane_count: usize,
        out_accepted_limits: *mut f32,
        out_safety_limits: *mut f32,
        out_inversions: *mut i64,
        out_nonfinite: *mut i64,
        out_areas: *mut f32,
        out_dispositions: *mut u8,
    ) -> i32 {
        if rig_blob.is_null() || rig_blob_length == 0 || rig_blob_length > MAX_POSE_BLOB_BYTES
            || out_accepted_limits.is_null() || out_safety_limits.is_null()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        if integrity_canvas_pixels(image_width, image_height, raster_resolution).is_err() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if yaw_count > MAX_POSE_SAMPLES || pitch_count > MAX_POSE_SAMPLES {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(sample_count) = yaw_count.checked_mul(pitch_count) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if sample_count > MAX_POSE_SAMPLES {
            return CASTOR_INVALID_ARGUMENT;
        }
        if sample_count > 0
            && (out_inversions.is_null() || out_nonfinite.is_null()
                || out_areas.is_null() || out_dispositions.is_null())
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let yaws_value = match read_float_array(yaws, yaw_count, MAX_POSE_SAMPLES, true) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let pitches_value = match read_float_array(pitches, pitch_count, MAX_POSE_SAMPLES, true) {
            Ok(v) => v,
            Err(status) => return status,
        };
        let rig = match Rig::from_blob(slice::from_raw_parts(rig_blob, rig_blob_length)) {
            Ok(rig) => rig,
            Err(BlobError::OutOfMemory) => return CASTOR_INTERNAL_ERROR,
            Err(BlobError::Invalid) => return CASTOR_INVALID_ARGUMENT,
        };
        let rig_part_count = rig.parts.len();
        let parameter_count = rig.defaults.len();
        if part_count != rig_part_count || plane_count > MAX_POSE_PLANES {
            return CASTOR_INVALID_ARGUMENT;
        }
        if part_count > 0 && parts.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if plane_count > 0 && planes.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let angle_x = if angle_x_index == -1 {
            None
        } else if angle_x_index >= 0 && (angle_x_index as usize) < parameter_count {
            Some(angle_x_index as usize)
        } else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let angle_y = if angle_y_index == -1 {
            None
        } else if angle_y_index >= 0 && (angle_y_index as usize) < parameter_count {
            Some(angle_y_index as usize)
        } else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let mut total_vertices = 0usize;
        for part in &rig.parts {
            let Some(next) = total_vertices.checked_add(part.mesh.vertices.len()) else {
                return CASTOR_INVALID_ARGUMENT;
            };
            total_vertices = next;
            if total_vertices > MAX_POSE_TOTAL_VERTICES {
                return CASTOR_INVALID_ARGUMENT;
            }
        }
        let raw_parts: &[CastorPoseSweepPart] =
            if part_count == 0 { &[] } else { slice::from_raw_parts(parts, part_count) };
        let mut owned_parts: Vec<PosePart> = Vec::new();
        if reserve_exact(&mut owned_parts, raw_parts.len()).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for p in raw_parts {
            let part_index = p.part_index as usize;
            if part_index >= rig_part_count
                || p.uv_count > MAX_RIG_VERTICES
                || p.index_count > MAX_RIG_INDICES
            {
                return CASTOR_INVALID_ARGUMENT;
            }
            if (p.uv_count > 0 && p.uvs.is_null()) || (p.index_count > 0 && p.indices.is_null()) {
                return CASTOR_INVALID_ARGUMENT;
            }
            let mut uvs: Vec<[f32; 2]> = Vec::new();
            if reserve_exact(&mut uvs, p.uv_count).is_err() {
                return CASTOR_INTERNAL_ERROR;
            }
            if p.uv_count > 0 {
                uvs.extend_from_slice(slice::from_raw_parts(p.uvs as *const [f32; 2], p.uv_count));
            }
            let mut indices: Vec<u32> = Vec::new();
            if reserve_exact(&mut indices, p.index_count).is_err() {
                return CASTOR_INTERNAL_ERROR;
            }
            if p.index_count > 0 {
                indices.extend_from_slice(slice::from_raw_parts(p.indices, p.index_count));
            }
            owned_parts.push(PosePart { part_index, opacity: p.opacity, uvs, indices });
        }
        let raw_planes: &[CastorPoseSweepPlane] =
            if plane_count == 0 { &[] } else { slice::from_raw_parts(planes, plane_count) };
        let mut owned_planes: Vec<PosePlane> = Vec::new();
        if reserve_exact(&mut owned_planes, raw_planes.len()).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        // Use fallible allocations for the plane tables too.
        let mut seen_alpha: Vec<bool> = Vec::new();
        if reserve_exact(&mut seen_alpha, rig_part_count).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        seen_alpha.resize(rig_part_count, false);
        let mut seen_unknown: Vec<bool> = Vec::new();
        if reserve_exact(&mut seen_unknown, rig_part_count).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        seen_unknown.resize(rig_part_count, false);
        for p in raw_planes {
            let part_index = p.part_index as usize;
            if part_index >= rig_part_count || p.kind > 1 || p.length != 0 && p.values.is_null() {
                return CASTOR_INVALID_ARGUMENT;
            }
            let Ok(count) = checked_dimensions(p.width, p.height) else { return CASTOR_INVALID_ARGUMENT };
            if p.length != count || (count > 0 && p.values.is_null()) {
                return CASTOR_INVALID_ARGUMENT;
            }
            let seen = if p.kind == 0 { &mut seen_alpha[part_index] } else { &mut seen_unknown[part_index] };
            if *seen {
                return CASTOR_INVALID_ARGUMENT;
            }
            *seen = true;
            let mut values: Vec<f32> = Vec::new();
            if reserve_exact(&mut values, count).is_err() {
                return CASTOR_INTERNAL_ERROR;
            }
            if count > 0 {
                values.extend_from_slice(slice::from_raw_parts(p.values, count));
            }
            owned_planes.push(PosePlane {
                part_index,
                kind: p.kind,
                plane: FloatPlane { width: p.width as usize, height: p.height as usize, values },
            });
        }
        let result = pose_sweep::validate(
            rig,
            image_width,
            image_height,
            angle_x,
            angle_y,
            &yaws_value,
            &pitches_value,
            maximum_mesh_inversion_count,
            maximum_hole_area,
            maximum_ghost_area,
            maximum_unknown_exposure,
            raster_resolution,
            &owned_parts,
            &owned_planes,
        );
        if result.inversions.len() != sample_count
            || result.nonfinite.len() != sample_count
            || result.areas.len() != sample_count
            || result.dispositions.len() != sample_count
        {
            return CASTOR_INTERNAL_ERROR;
        }
        slice::from_raw_parts_mut(out_accepted_limits, 4).copy_from_slice(&result.accepted_limits);
        slice::from_raw_parts_mut(out_safety_limits, 4).copy_from_slice(&result.safety_limits);
        if sample_count > 0 {
            slice::from_raw_parts_mut(out_inversions, sample_count).copy_from_slice(&result.inversions);
            slice::from_raw_parts_mut(out_nonfinite, sample_count).copy_from_slice(&result.nonfinite);
            let areas_out = slice::from_raw_parts_mut(out_areas, sample_count * 3);
            for (i, a) in result.areas.iter().enumerate() {
                areas_out[i * 3..i * 3 + 3].copy_from_slice(a);
            }
            slice::from_raw_parts_mut(out_dispositions, sample_count).copy_from_slice(&result.dispositions);
        }
        CASTOR_OK
    }
}
