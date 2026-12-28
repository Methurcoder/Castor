//! C ABI for `castor-infer` (inference preprocessing and postprocessing).
//!
//! The model runs stay in Swift: a work handle describes the next model
//! request (name, input/output names and input shape), Swift allocates and
//! fills the input through `castor_infer_segmentation_write_input`, runs the
//! model, and lends the answer back through `castor_infer_segmentation_finish`
//! in the same call. Every handle entry point uses `handle(...)` so a panic
//! leaves the handle usable only for destruction.

use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_infer::limits::{self, LimitError};
use castor_infer::segmentation::{self, Letterbox};

use crate::{
    FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK,
};

enum WorkState {
    Empty,
    SegmentationInput {
        box_: Letterbox,
        source_width: usize,
        source_height: usize,
    },
    SegmentationAnswer {
        box_: Letterbox,
        source_width: usize,
        source_height: usize,
    },
    Finished,
}

impl WorkState {
    fn segmentation(&self) -> Option<(Letterbox, usize, usize)> {
        match *self {
            WorkState::SegmentationInput { box_, source_width, source_height }
            | WorkState::SegmentationAnswer { box_, source_width, source_height } => {
                Some((box_, source_width, source_height))
            }
            _ => None,
        }
    }
}

/// Reusable per-picture state for the inference kernels. Each public entry
/// point creates one, walks the model hand-off and destroys it.
pub struct CastorInferWork {
    poisoned: AtomicBool,
    state: WorkState,
}

impl CastorInferWork {
    #[cfg(test)]
    pub(crate) fn new_for_test() -> Self {
        Self { poisoned: AtomicBool::new(false), state: WorkState::Empty }
    }
}

impl FfiHandle for CastorInferWork {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

pub(crate) fn status_for(error: LimitError) -> i32 {
    match error {
        LimitError::InvalidArgument => CASTOR_INVALID_ARGUMENT,
        LimitError::Allocation => CASTOR_INTERNAL_ERROR,
    }
}

fn checked_box_component(value: i64) -> Option<usize> {
    if value < 0 {
        None
    } else {
        usize::try_from(value).ok()
    }
}

crate::castor_ffi! {
    /// Checks an image size against the shared limits and writes
    /// `width * height` to `out_pixels` when non-null. Returns 0 on success
    /// and 1 (invalid argument) without touching `out_pixels` on failure.
    fn castor_infer_check_image(width: u32, height: u32, out_pixels: *mut u64) -> i32 {
        match limits::check_image_dimensions(width as usize, height as usize) {
            Ok(pixels) => {
                if !out_pixels.is_null() {
                    // SAFETY: the caller passed a writable pointer for one u64.
                    unsafe { *out_pixels = pixels as u64 };
                }
                CASTOR_OK
            }
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Creates an empty inference work handle.
    fn castor_infer_work_create(out_work: *mut *mut CastorInferWork) -> i32 {
        if out_work.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = Box::new(CastorInferWork {
            poisoned: AtomicBool::new(false),
            state: WorkState::Empty,
        });
        unsafe { *out_work = Box::into_raw(work) };
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Frees a work handle (including a poisoned one).
    fn castor_infer_work_destroy(work: *mut CastorInferWork) -> () {
        if !work.is_null() {
            unsafe { drop(Box::from_raw(work)) };
        }
    }
}

crate::castor_ffi! {
    /// Static NUL-terminated model name for the active request, or NULL.
    fn castor_infer_work_request_model(work: *const CastorInferWork) handle(work) -> *const u8 {
        if work.is_null() {
            return ptr::null();
        }
        let work = unsafe { &*work };
        if work.state.segmentation().is_some() {
            segmentation::MODEL_NAME_C.as_ptr()
        } else {
            ptr::null()
        }
    }
}

crate::castor_ffi! {
    /// Static NUL-terminated input name for the active request, or NULL.
    fn castor_infer_work_request_input(work: *const CastorInferWork) handle(work) -> *const u8 {
        if work.is_null() {
            return ptr::null();
        }
        let work = unsafe { &*work };
        if work.state.segmentation().is_some() {
            segmentation::INPUT_NAME_C.as_ptr()
        } else {
            ptr::null()
        }
    }
}

crate::castor_ffi! {
    /// Static NUL-terminated output name for the active request, or NULL.
    fn castor_infer_work_request_output(work: *const CastorInferWork) handle(work) -> *const u8 {
        if work.is_null() {
            return ptr::null();
        }
        let work = unsafe { &*work };
        if work.state.segmentation().is_some() {
            segmentation::OUTPUT_NAME_C.as_ptr()
        } else {
            ptr::null()
        }
    }
}

crate::castor_ffi! {
    /// Writes the active request's input shape and rank without writing past
    /// `capacity`. Returns 0 on success; output pointers are untouched on
    /// failure.
    fn castor_infer_work_request_shape(
        work: *const CastorInferWork,
        out_dims: *mut u32,
        capacity: u32,
        out_rank: *mut u32,
    ) handle(work) -> i32 {
        if work.is_null() || out_dims.is_null() || out_rank.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &*work };
        if work.state.segmentation().is_none() {
            return CASTOR_INVALID_STATE;
        }
        let shape = &segmentation::INPUT_SHAPE;
        if capacity < shape.len() as u32 {
            return CASTOR_INVALID_ARGUMENT;
        }
        unsafe {
            ptr::copy_nonoverlapping(shape.as_ptr(), out_dims, shape.len());
            *out_rank = shape.len() as u32;
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// `AnimeSegmentationPipeline.downsample`: RGBA8 resampling (area average
    /// when shrinking, bilinear when enlarging). Writes the output only after
    /// every check has passed.
    fn castor_infer_segmentation_downsample(
        rgba: *const u8,
        rgba_length: usize,
        width: u32,
        height: u32,
        to_width: u32,
        to_height: u32,
        out_rgba: *mut u8,
        out_rgba_length: usize,
    ) -> i32 {
        if rgba.is_null() || out_rgba.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let source = unsafe { slice::from_raw_parts(rgba, rgba_length) };
        let out = unsafe { slice::from_raw_parts_mut(out_rgba, out_rgba_length) };
        match segmentation::downsample_into(
            source,
            width as usize,
            height as usize,
            to_width as usize,
            to_height as usize,
            out,
        ) {
            Ok(()) => CASTOR_OK,
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Starts the one-model `probability` pipeline. The active request asks
    /// Swift for the `AnimeSegmentation` model's `image` input and
    /// `probability` output.
    fn castor_infer_segmentation_begin(
        work: *mut CastorInferWork,
        box_top: i64,
        box_left: i64,
        box_width: i64,
        box_height: i64,
        source_width: u32,
        source_height: u32,
    ) handle(work) -> i32 {
        if work.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        if !matches!(work.state, WorkState::Empty) {
            return CASTOR_INVALID_STATE;
        }
        let (Some(top), Some(left), Some(width), Some(height)) = (
            checked_box_component(box_top),
            checked_box_component(box_left),
            checked_box_component(box_width),
            checked_box_component(box_height),
        ) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let box_ = Letterbox { top, left, height, width };
        if let Err(error) = segmentation::validate_box(box_, segmentation::INPUT_SIZE) {
            return status_for(error);
        }
        let source_width = source_width as usize;
        let source_height = source_height as usize;
        if source_width == 0 || source_height == 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_image_dimensions(source_width, source_height) {
            return status_for(error);
        }
        work.state = WorkState::SegmentationInput { box_, source_width, source_height };
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Writes the request's `[1, 3, 1024, 1024]` model input directly into
    /// caller storage from the letterboxed RGBA8 pixels.
    fn castor_infer_segmentation_write_input(
        work: *mut CastorInferWork,
        letterboxed: *const u8,
        letterboxed_length: usize,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || letterboxed.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let (box_, source_width, source_height) = match work.state {
            WorkState::SegmentationInput { box_, source_width, source_height } => {
                (box_, source_width, source_height)
            }
            _ => return CASTOR_INVALID_STATE,
        };
        let pixels = unsafe { slice::from_raw_parts(letterboxed, letterboxed_length) };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match segmentation::prepare_input(pixels, box_, segmentation::INPUT_SIZE, out) {
            Ok(()) => {
                work.state = WorkState::SegmentationAnswer { box_, source_width, source_height };
                CASTOR_OK
            }
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Validates the model's `probability` answer (shape, length and finite
    /// values) and writes the resized source-size probability directly into
    /// caller storage. A non-finite answer is rejected without touching the
    /// output.
    fn castor_infer_segmentation_finish(
        work: *mut CastorInferWork,
        answer: *const f32,
        answer_length: usize,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || answer.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let (box_, source_width, source_height) = match work.state {
            WorkState::SegmentationAnswer { box_, source_width, source_height } => {
                (box_, source_width, source_height)
            }
            _ => return CASTOR_INVALID_STATE,
        };
        let answer = unsafe { slice::from_raw_parts(answer, answer_length) };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match segmentation::finish_probability(answer, box_, source_width, source_height, out) {
            Ok(()) => {
                work.state = WorkState::Finished;
                CASTOR_OK
            }
            Err(error) => status_for(error),
        }
    }
}
