//! C ABI for `castor-rig` (character-creation image processing).

use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_rig::hole_filler::{fill_hole, FillError, Region, Settings};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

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
}

use castor_rig::image::{Bitmap, FloatPlane};
use castor_rig::subject_mask;

unsafe fn bitmap(pixels: *const u8, length: usize, width: u32, height: u32) -> Option<Bitmap> {
    if pixels.is_null() {
        return None;
    }
    Bitmap::new(width as usize, height as usize, slice::from_raw_parts(pixels, length).to_vec())
}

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
}

crate::castor_ffi! {
    /// Edge-aware upsampling of a mask to `full`'s size (all sizes non-zero).
    fn castor_rig_guided_upsample(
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
        if r.mask.values.len() != mw * mh {
            return CASTOR_INTERNAL_ERROR;
        }
        slice::from_raw_parts_mut(out_mask, mw * mh).copy_from_slice(&r.mask.values);
        let stats = slice::from_raw_parts_mut(out_stats, 4);
        stats.copy_from_slice(&[r.removed_fraction, r.edge_alignment_before, r.edge_alignment_after, r.tolerance]);
        *out_accepted = r.accepted as u8;
        CASTOR_OK
    }
}

use castor_rig::mask_fusion::{self, FusionOptions};

unsafe fn plane(values: *const f32, width: u32, height: u32) -> Option<FloatPlane> {
    let (w, h) = (width as usize, height as usize);
    if values.is_null() && w * h > 0 {
        return None;
    }
    let v = if w * h == 0 { Vec::new() } else { slice::from_raw_parts(values, w * h).to_vec() };
    Some(FloatPlane { width: w, height: h, values: v })
}

unsafe fn write(out: *mut f32, capacity: usize, values: &[f32]) -> bool {
    if out.is_null() || capacity < values.len() {
        return false;
    }
    slice::from_raw_parts_mut(out, values.len()).copy_from_slice(values);
    true
}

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
        vision_width: u32,
        vision_height: u32,
        model: *const f32,
        model_width: u32,
        model_height: u32,
        options: *const CastorFusionOptions,
        out_mask: *mut f32,
        out_length: usize,
        out_agreement: *mut f32,
        out_found: *mut u8,
    ) -> i32 {
        let (Some(v), Some(m)) = (plane(vision, vision_width, vision_height), plane(model, model_width, model_height)) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if options.is_null() || out_agreement.is_null() || out_found.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        match mask_fusion::fuse(&v, &m, &fusion_options(&*options)) {
            Some((mask, agreement)) => {
                if !write(out_mask, out_length, &mask.values) {
                    return CASTOR_INVALID_ARGUMENT;
                }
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
        width: u32,
        height: u32,
        options: *const CastorFusionOptions,
        out_mask: *mut f32,
        out_length: usize,
        out_found: *mut u8,
    ) -> i32 {
        let Some(m) = plane(model, width, height) else { return CASTOR_INVALID_ARGUMENT };
        if options.is_null() || out_found.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        match mask_fusion::model_only(&m, &fusion_options(&*options)) {
            Some(mask) => {
                if !write(out_mask, out_length, &mask.values) {
                    return CASTOR_INVALID_ARGUMENT;
                }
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
        width: u32,
        height: u32,
        out_components: *mut u64,
        capacity: usize,
        out_count: *mut usize,
    ) -> i32 {
        let Some(m) = plane(mask, width, height) else { return CASTOR_INVALID_ARGUMENT };
        if out_count.is_null() || (out_components.is_null() && capacity > 0) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let (components, _) = mask_fusion::detect(&m);
        let written = components.len().min(capacity);
        if written > 0 {
            let out = slice::from_raw_parts_mut(out_components, written * 6);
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
        width: u32,
        height: u32,
        candidate: u64,
        out_mask: *mut f32,
        out_length: usize,
        out_found: *mut u8,
    ) -> i32 {
        let Some(m) = plane(mask, width, height) else { return CASTOR_INVALID_ARGUMENT };
        if out_found.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        match mask_fusion::select(&m, candidate as usize) {
            Some(result) => {
                if !write(out_mask, out_length, &result.values) {
                    return CASTOR_INVALID_ARGUMENT;
                }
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
        extraction_width: u32,
        extraction_height: u32,
        selected: *const f32,
        selected_width: u32,
        selected_height: u32,
        out_mask: *mut f32,
        out_length: usize,
    ) -> i32 {
        let (Some(e), Some(s)) = (plane(extraction, extraction_width, extraction_height), plane(selected, selected_width, selected_height)) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let result = mask_fusion::extraction_mask(&e, &s);
        if write(out_mask, out_length, &result.values) {
            CASTOR_OK
        } else {
            CASTOR_INVALID_ARGUMENT
        }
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
        let Some(m) = plane(mask, width, height) else { return CASTOR_INVALID_ARGUMENT };
        let thickness = if rows.is_null() { None } else { Some(slice::from_raw_parts(rows, row_count)) };
        let result = match strategy {
            0 => depth::silhouette(&m, thickness, default_thickness),
            1 => {
                let (Some(plan), Some(source)) = (read_plan(plan_rects), bitmap(pixels, pixel_length, source_width, source_height)) else {
                    return CASTOR_INVALID_ARGUMENT;
                };
                depth::face_aware(&Ribbon { default_thickness, boundary_ribbon_pixels }, &m, thickness, &plan, &source)
            }
            _ => return CASTOR_INVALID_ARGUMENT,
        };
        if write(out_depth, out_length, &result.values) {
            CASTOR_OK
        } else {
            CASTOR_INVALID_ARGUMENT
        }
    }
}

crate::castor_ffi! {
    /// FaceAwareRibbonDepthEstimator.diagnostics: writes boundary depth,
    /// fringe-face separation and fringe coverage into `out_values`.
    fn castor_rig_depth_diagnostics(
        depth_values: *const f32,
        depth_width: u32,
        depth_height: u32,
        mask: *const f32,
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
        let (Some(d), Some(m), Some(plan), Some(source)) = (
            plane(depth_values, depth_width, depth_height),
            plane(mask, width, height),
            read_plan(plan_rects),
            bitmap(pixels, pixel_length, source_width, source_height),
        ) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let thickness = if rows.is_null() { None } else { Some(slice::from_raw_parts(rows, row_count)) };
        let (a, b, c) = depth::diagnostics(&Ribbon { default_thickness, boundary_ribbon_pixels }, &d, &m, &plan, &source, thickness, includes_fringe_relief != 0);
        slice::from_raw_parts_mut(out_values, 3).copy_from_slice(&[a, b, c]);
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
    pub horizontal_extent: f32,
    pub vertical_extent: f32,
}

unsafe fn layer_plan(p: &CastorLayerPlan) -> (LayerPlan, Envelope) {
    let rect = |r: [f64; 4]| Rect { x: r[0], y: r[1], w: r[2], h: r[3] };
    let points = |ptr: *const f64, n: usize| -> Vec<(f64, f64)> {
        if ptr.is_null() || n == 0 {
            return Vec::new();
        }
        slice::from_raw_parts(ptr, n * 2).chunks(2).map(|c| (c[0], c[1])).collect()
    };
    (
        LayerPlan {
            image_width: p.image_width as usize,
            image_height: p.image_height as usize,
            subject: rect(p.subject),
            head: rect(p.head),
            eye_left: rect(p.eye_left),
            eye_right: rect(p.eye_right),
            mouth: rect(p.mouth),
            collar_height: p.collar_height,
            eye_left_landmarks: points(p.eye_left_landmarks, p.eye_left_landmark_count),
            eye_right_landmarks: points(p.eye_right_landmarks, p.eye_right_landmark_count),
        },
        Envelope { horizontal_opaque_depth: p.horizontal_opaque_depth, horizontal_extent: p.horizontal_extent, vertical_extent: p.vertical_extent },
    )
}

/// The six extracted layers (body, neck seam, head, left eye, right eye, mouth).
pub struct CastorLayers {
    layers: [Bitmap; 6],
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
        let (Some(source), Some(m)) = (bitmap(pixels, pixel_length, width, height), plane(mask, mask_width, mask_height)) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if plan.is_null() || out_layers.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let inpainted = if inpainted.is_null() {
            None
        } else {
            match bitmap(inpainted, inpainted_length, inpainted_width, inpainted_height) {
                Some(b) => Some(b),
                None => return CASTOR_INVALID_ARGUMENT,
            }
        };
        let (plan, envelope) = layer_plan(&*plan);
        let e = layers::extract(&source, &m, &plan, sharpen_mask_edges != 0, inpainted.as_ref(), &envelope);
        *out_layers = Box::into_raw(Box::new(CastorLayers {
            layers: [e.body, e.neck_seam, e.head, e.eye_left, e.eye_right, e.mouth],
            poisoned: AtomicBool::new(false),
        }));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Layer `index` (0...5): size and a borrowed pointer to its RGBA8 bytes.
    fn castor_rig_layers_get(
        layers: *const CastorLayers,
        index: usize,
        out_width: *mut u32,
        out_height: *mut u32,
        out_pixels: *mut *const u8,
    ) handle(layers) -> i32 {
        if layers.is_null() || index >= 6 || out_width.is_null() || out_height.is_null() || out_pixels.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let b = &(*layers).layers[index];
        let width = b.width as u32;
        let height = b.height as u32;
        let pixels = b.pixels.as_ptr();
        *out_width = width;
        *out_height = height;
        *out_pixels = pixels;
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
        mask_width: u32,
        mask_height: u32,
        plan: *const CastorLayerPlan,
        sharpen_mask_edges: u8,
        out_pixels: *mut u8,
        out_length: usize,
        out_found: *mut u8,
    ) -> i32 {
        let (Some(source), Some(m)) = (bitmap(pixels, pixel_length, width, height), plane(mask, mask_width, mask_height)) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if plan.is_null() || out_found.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let (plan, envelope) = layer_plan(&*plan);
        match layers::occlusion_repair_mask(&source, &m, &plan, sharpen_mask_edges != 0, &envelope) {
            Some(b) => {
                if out_pixels.is_null() || out_length < b.pixels.len() {
                    return CASTOR_INVALID_ARGUMENT;
                }
                slice::from_raw_parts_mut(out_pixels, b.pixels.len()).copy_from_slice(&b.pixels);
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
        if (parts.is_null() && part_count > 0) || out_inversions.is_null() || out_areas.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let raw: &[CastorIntegrityPart] = if part_count == 0 { &[] } else { slice::from_raw_parts(parts, part_count) };
        let pairs = |p: *const f32, n: usize| -> Option<&[[f32; 2]]> {
            if p.is_null() {
                None
            } else if n == 0 {
                Some(&[])
            } else {
                Some(slice::from_raw_parts(p as *const [f32; 2], n))
            }
        };
        let mut planes: Vec<(Option<FloatPlane>, Option<FloatPlane>)> = Vec::with_capacity(raw.len());
        for p in raw {
            let a = if p.alpha.is_null() { None } else { plane(p.alpha, p.alpha_width, p.alpha_height) };
            let u = if p.unknown.is_null() { None } else { plane(p.unknown, p.unknown_width, p.unknown_height) };
            planes.push((a, u));
        }
        let mut list: Vec<IntegrityPart> = Vec::with_capacity(raw.len());
        for (p, (a, u)) in raw.iter().zip(&planes) {
            list.push(IntegrityPart {
                uvs: pairs(p.uvs, p.uv_count).unwrap_or(&[]),
                indices: if p.indices.is_null() || p.index_count == 0 { &[] } else { slice::from_raw_parts(p.indices, p.index_count) },
                opacity: p.opacity,
                evaluated: pairs(p.evaluated, p.evaluated_count),
                reference: pairs(p.reference, p.reference_count),
                alpha: a.as_ref(),
                unknown: u.as_ref(),
            });
        }
        let r = integrity::measure(&list, image_width, image_height, raster_resolution);
        *out_inversions = r.mesh_inversion_count;
        slice::from_raw_parts_mut(out_areas, 3).copy_from_slice(&[r.hole_area, r.ghost_area, r.unknown_exposure]);
        CASTOR_OK
    }
}

use castor_rig::plan as part_plan;

crate::castor_ffi! {
    /// PartPlanner.plan. `layout_rects`: head, left eye, right eye, mouth (16
    /// doubles). Writes subject, head, left eye, right eye, mouth rects and the
    /// collar height (21 doubles).
    fn castor_rig_part_plan(
        layout_rects: *const f64,
        mask: *const f32,
        mask_width: u32,
        mask_height: u32,
        image_width: i64,
        image_height: i64,
        out_values: *mut f64,
    ) -> i32 {
        let (Some(p), Some(m)) = (read_plan(layout_rects), plane(mask, mask_width, mask_height)) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let layout = part_plan::Layout { head: p.head, eye_left: p.eye_left, eye_right: p.eye_right, mouth: p.mouth };
        let (s, h, l, r, mo, collar) = part_plan::part_plan(&layout, &m, image_width, image_height);
        let out = slice::from_raw_parts_mut(out_values, 21);
        for (k, rect) in [s, h, l, r, mo].iter().enumerate() {
            out[k * 4..k * 4 + 4].copy_from_slice(&[rect.x, rect.y, rect.w, rect.h]);
        }
        out[20] = collar;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// LayerFactory.mouthWarpKeyforms: writes 5 * vertex_count x, y offsets.
    fn castor_rig_mouth_warp_offsets(
        vertices: *const f32,
        vertex_count: usize,
        out_offsets: *mut f32,
        out_length: usize,
    ) -> i32 {
        if (vertices.is_null() && vertex_count > 0) || out_offsets.is_null() || out_length < vertex_count * 10 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let v: &[[f32; 2]] = if vertex_count == 0 { &[] } else { slice::from_raw_parts(vertices as *const [f32; 2], vertex_count) };
        let keys = part_plan::mouth_warp_offsets(v);
        let out = slice::from_raw_parts_mut(out_offsets, vertex_count * 10);
        for (k, key) in keys.iter().enumerate() {
            for (i, o) in key.iter().enumerate() {
                out[(k * vertex_count + i) * 2] = o[0];
                out[(k * vertex_count + i) * 2 + 1] = o[1];
            }
        }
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
        depth_width: u32,
        depth_height: u32,
        scale: f32,
        cap: f32,
        has_cap: u8,
        out_depths: *mut f32,
        out_length: usize,
    ) -> i32 {
        let Some(d) = plane(depth, depth_width, depth_height) else { return CASTOR_INVALID_ARGUMENT };
        if (vertices.is_null() && vertex_count > 0) || out_depths.is_null() || out_length < vertex_count {
            return CASTOR_INVALID_ARGUMENT;
        }
        let v: &[[f32; 2]] = if vertex_count == 0 { &[] } else { slice::from_raw_parts(vertices as *const [f32; 2], vertex_count) };
        let values = part_plan::sampled_depths(v, image_width, image_height, &d, scale, (has_cap != 0).then_some(cap));
        slice::from_raw_parts_mut(out_depths, vertex_count).copy_from_slice(&values);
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
        mask_width: u32,
        mask_height: u32,
        out_rects: *mut f64,
        out_confidence: *mut f32,
        out_found: *mut u8,
    ) -> i32 {
        let (Some(b), Some(m)) = (bitmap(pixels, pixel_length, width, height), plane(mask, mask_width, mask_height)) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if out_rects.is_null() || out_confidence.is_null() || out_found.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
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
        mask_width: u32,
        mask_height: u32,
        out_histogram: *mut f32,
        out_masked_count: *mut f32,
    ) -> i32 {
        let (Some(b), Some(m)) = (bitmap(pixels, pixel_length, width, height), plane(mask, mask_width, mask_height)) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if out_histogram.is_null() || out_masked_count.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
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
        mask_width: u32,
        mask_height: u32,
        image_width: i64,
        image_height: i64,
        out_issues: *mut u32,
        out_confidence: *mut f32,
    ) -> i32 {
        let Some(m) = plane(mask, mask_width, mask_height) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if rects.is_null() || out_issues.is_null() || out_confidence.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let (issues, c) = review::review(&read_rects(rects), confidence, &m, image_width, image_height);
        *out_issues = issues;
        *out_confidence = c;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// AnimeLandmarkLayout.layout for the chosen detection: `bbox` 4 doubles,
    /// `points` 28 (x, y, score) triples. Writes 16 rect doubles and confidence.
    fn castor_rig_landmark_layout(
        width: f64,
        height: f64,
        bbox: *const f64,
        points: *const f64,
        out_rects: *mut f64,
        out_confidence: *mut f32,
        out_found: *mut u8,
    ) -> i32 {
        if bbox.is_null() || points.is_null() || out_rects.is_null() || out_confidence.is_null() || out_found.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let b = slice::from_raw_parts(bbox, 4);
        let p: Vec<[f64; 3]> =
            slice::from_raw_parts(points, review::LANDMARK_COUNT * 3).chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
        match review::landmark_layout(width, height, [b[0], b[1], b[2], b[3]], &p) {
            Some(l) => {
                let out = slice::from_raw_parts_mut(out_rects, 16);
                for (k, r) in l.rects.iter().enumerate() {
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
        let Some(b) = bitmap(pixels, pixel_length, width, height) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let (nw, nh) = (new_width as usize, new_height as usize);
        if nw == 0 || nh == 0 || out_pixels.is_null() || out_length != nw * nh * 4 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let r = b.area_downscaled(nw, nh);
        slice::from_raw_parts_mut(out_pixels, out_length).copy_from_slice(&r.pixels);
        CASTOR_OK
    }
}
