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

use castor_infer::face::{self, FaceError};
use castor_infer::limits::{self, LimitError};
use castor_infer::segmentation::{self, Letterbox};

use crate::{
    FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK,
};

/// Success status returned by the face finish steps when detection completed
/// with no face. It is not an error: the caller returns nil without falling
/// back to Swift.
pub const CASTOR_INFER_FACE_NONE: i32 = 4;

/// One lent model-answer tensor (mirrors `CastorInferTensorView` in
/// `castor_infer.h`).
#[repr(C)]
pub struct CastorInferTensorView {
    pub values: *const f32,
    pub length: usize,
    pub rank: u32,
    pub dim0: u32,
    pub dim1: u32,
    pub dim2: u32,
    pub dim3: u32,
}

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
    Face(face::FaceSession),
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

    fn face_request(&self) -> Option<face::ModelRequest> {
        match self {
            WorkState::Face(session) => session.request(),
            _ => None,
        }
    }

    fn face(&mut self) -> Option<&mut face::FaceSession> {
        match self {
            WorkState::Face(session) => Some(session),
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

fn face_status(error: FaceError) -> i32 {
    match error {
        FaceError::InvalidArgument => CASTOR_INVALID_ARGUMENT,
        FaceError::InvalidState => CASTOR_INVALID_STATE,
        FaceError::Allocation => CASTOR_INTERNAL_ERROR,
    }
}

/// Borrows the lent answer tensors for the duration of `body`. Every pointer
/// and length is checked against the shared model-output limit before a
/// slice is created.
unsafe fn with_face_tensors<R>(
    tensors: *const CastorInferTensorView,
    count: usize,
    body: impl FnOnce(&[face::TensorRef]) -> R,
) -> Result<R, LimitError> {
    if tensors.is_null() || count == 0 || count > 16 {
        return Err(LimitError::InvalidArgument);
    }
    let views = slice::from_raw_parts(tensors, count);
    let mut refs: Vec<face::TensorRef> = Vec::new();
    limits::reserve_exact(&mut refs, count)?;
    for view in views {
        if view.values.is_null() || view.length == 0 || view.length > limits::MAX_MODEL_VALUES {
            return Err(LimitError::InvalidArgument);
        }
        let rank = view.rank as usize;
        if rank == 0 || rank > 4 {
            return Err(LimitError::InvalidArgument);
        }
        refs.push(face::TensorRef {
            values: slice::from_raw_parts(view.values, view.length),
            rank,
            dims: [
                view.dim0 as usize,
                view.dim1 as usize,
                view.dim2 as usize,
                view.dim3 as usize,
            ],
        });
    }
    Ok(body(&refs))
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
        } else if let Some(request) = work.state.face_request() {
            request.model.as_ptr()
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
        } else if let Some(request) = work.state.face_request() {
            request.input.as_ptr()
        } else {
            ptr::null()
        }
    }
}

crate::castor_ffi! {
    /// Static NUL-terminated first output name for the active request, or
    /// NULL. Use `castor_infer_work_request_output_at` when the request asks
    /// the model for several outputs.
    fn castor_infer_work_request_output(work: *const CastorInferWork) handle(work) -> *const u8 {
        if work.is_null() {
            return ptr::null();
        }
        let work = unsafe { &*work };
        if work.state.segmentation().is_some() {
            segmentation::OUTPUT_NAME_C.as_ptr()
        } else if let Some(request) = work.state.face_request() {
            request.outputs.first().map(|name| name.as_ptr()).unwrap_or(ptr::null())
        } else {
            ptr::null()
        }
    }
}

crate::castor_ffi! {
    /// Number of output names the active model request asks for, or 0 when
    /// no request is pending (or the handle is poisoned).
    fn castor_infer_work_request_output_count(work: *const CastorInferWork) handle(work) -> u32 {
        if work.is_null() {
            return 0;
        }
        let work = unsafe { &*work };
        if work.state.segmentation().is_some() {
            1
        } else if let Some(request) = work.state.face_request() {
            request.outputs.len() as u32
        } else {
            0
        }
    }
}

crate::castor_ffi! {
    /// Static NUL-terminated output name at `index` for the active request,
    /// or NULL when out of range or no request is pending.
    fn castor_infer_work_request_output_at(
        work: *const CastorInferWork,
        index: u32,
    ) handle(work) -> *const u8 {
        if work.is_null() {
            return ptr::null();
        }
        let work = unsafe { &*work };
        let index = index as usize;
        if work.state.segmentation().is_some() {
            if index == 0 {
                segmentation::OUTPUT_NAME_C.as_ptr()
            } else {
                ptr::null()
            }
        } else if let Some(request) = work.state.face_request() {
            request.outputs.get(index).map(|name| name.as_ptr()).unwrap_or(ptr::null())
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
        if work.state.segmentation().is_some() {
            let shape = &segmentation::INPUT_SHAPE;
            if capacity < shape.len() as u32 {
                return CASTOR_INVALID_ARGUMENT;
            }
            unsafe {
                ptr::copy_nonoverlapping(shape.as_ptr(), out_dims, shape.len());
                *out_rank = shape.len() as u32;
            }
            return CASTOR_OK;
        }
        if let Some(request) = work.state.face_request() {
            if capacity < request.rank as u32 {
                return CASTOR_INVALID_ARGUMENT;
            }
            unsafe {
                ptr::copy_nonoverlapping(request.shape.as_ptr(), out_dims, request.rank);
                *out_rank = request.rank as u32;
            }
            return CASTOR_OK;
        }
        CASTOR_INVALID_STATE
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

crate::castor_ffi! {
    /// Starts the three-model face pipeline for an RGB image of `width` x
    /// `height`. On success the handle holds the `AnimeFaceFeatures` request
    /// (input `image`, 14 outputs, shape `[1, 3, padH, padW]`).
    fn castor_infer_face_begin(
        work: *mut CastorInferWork,
        width: u32,
        height: u32,
    ) handle(work) -> i32 {
        if work.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        if !matches!(work.state, WorkState::Empty) {
            return CASTOR_INVALID_STATE;
        }
        match face::FaceSession::begin(width as usize, height as usize) {
            Ok(session) => {
                work.state = WorkState::Face(session);
                CASTOR_OK
            }
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes the `[1, 3, padH, padW]` features input directly into caller
    /// storage from RGB8 pixels (`width * height * 3` bytes).
    fn castor_infer_face_write_features_input(
        work: *mut CastorInferWork,
        rgb: *const u8,
        rgb_length: usize,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || rgb.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.face() else {
            return CASTOR_INVALID_STATE;
        };
        let rgb = unsafe { slice::from_raw_parts(rgb, rgb_length) };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match session.write_features_input(rgb, out) {
            Ok(()) => CASTOR_OK,
            Err(error) => face_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Consumes the lent `AnimeFaceFeatures` answer (14 tensors in request
    /// order), validates every shape and finite value, computes RPN proposals
    /// and batched NMS, and either asks for the box head next (0) or finishes
    /// with no face (`CASTOR_INFER_FACE_NONE`, without running the other
    /// models).
    fn castor_infer_face_features_finish(
        work: *mut CastorInferWork,
        tensors: *const CastorInferTensorView,
        count: usize,
    ) handle(work) -> i32 {
        if work.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.face() else {
            return CASTOR_INVALID_STATE;
        };
        let result = unsafe { with_face_tensors(tensors, count, |refs| session.features_finish(refs)) };
        match result {
            Ok(Ok(face::FeaturesOutcome::BoxHead)) => CASTOR_OK,
            Ok(Ok(face::FeaturesOutcome::NoFace)) => CASTOR_INFER_FACE_NONE,
            Ok(Err(error)) => face_status(error),
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes the `[N, 256, 7, 7]` box-head input by RoIAlign over the lent
    /// P2..P5 feature maps (4 tensors in request order) in the same call.
    fn castor_infer_face_write_box_input(
        work: *mut CastorInferWork,
        tensors: *const CastorInferTensorView,
        count: usize,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.face() else {
            return CASTOR_INVALID_STATE;
        };
        let result = unsafe {
            with_face_tensors(tensors, count, |refs| {
                let out = slice::from_raw_parts_mut(out_values, out_values_length);
                session.write_box_input(refs, out)
            })
        };
        match result {
            Ok(Ok(())) => CASTOR_OK,
            Ok(Err(error)) => face_status(error),
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Consumes the lent `AnimeFaceBoxHead` answer (`class_logits` then
    /// `box_deltas`), validates shapes and finite values, decodes boxes,
    /// filters, runs multiclass NMS and prepares the 1.1-scaled landmark box.
    /// Returns 0 to ask for the landmark model, or `CASTOR_INFER_FACE_NONE`
    /// when no candidate box remains (without running landmarks).
    fn castor_infer_face_box_finish(
        work: *mut CastorInferWork,
        tensors: *const CastorInferTensorView,
        count: usize,
    ) handle(work) -> i32 {
        if work.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.face() else {
            return CASTOR_INVALID_STATE;
        };
        let result = unsafe { with_face_tensors(tensors, count, |refs| session.box_finish(refs)) };
        match result {
            Ok(Ok(face::BoxOutcome::Landmarks)) => CASTOR_OK,
            Ok(Ok(face::BoxOutcome::NoFace)) => CASTOR_INFER_FACE_NONE,
            Ok(Err(error)) => face_status(error),
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes the normalized `[1, 3, 256, 256]` landmark crop directly into
    /// caller storage from the RGB8 source image.
    fn castor_infer_face_write_landmark_input(
        work: *mut CastorInferWork,
        rgb: *const u8,
        rgb_length: usize,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || rgb.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.face() else {
            return CASTOR_INVALID_STATE;
        };
        let rgb = unsafe { slice::from_raw_parts(rgb, rgb_length) };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match session.write_landmark_input(rgb, out) {
            Ok(()) => CASTOR_OK,
            Err(error) => face_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Consumes the lent `AnimeFaceLandmarks` answer (`heatmaps`, shape
    /// `[1, 28, 64, 64]`), validates shape and finite values, decodes the 28
    /// heatmaps and writes 89 floats into `out_values`: box x1, y1, x2, y2,
    /// detection score, then 28 `(x, y, score)` landmark triples.
    fn castor_infer_face_landmark_finish(
        work: *mut CastorInferWork,
        tensors: *const CastorInferTensorView,
        count: usize,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.face() else {
            return CASTOR_INVALID_STATE;
        };
        let result = unsafe {
            with_face_tensors(tensors, count, |refs| {
                let out = slice::from_raw_parts_mut(out_values, out_values_length);
                session.landmark_finish(refs, out)
            })
        };
        match result {
            Ok(Ok(())) => CASTOR_OK,
            Ok(Err(error)) => face_status(error),
            Err(error) => status_for(error),
        }
    }
}
