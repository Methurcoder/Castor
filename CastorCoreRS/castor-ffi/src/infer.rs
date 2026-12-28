//! C ABI for `castor-infer` (inference preprocessing and postprocessing).
//!
//! The model runs stay in Swift: a work handle describes the next model
//! request (name, input/output names and input shape), Swift allocates and
//! fills the input through `castor_infer_segmentation_write_input`, runs the
//! model, and lends the answer back through `castor_infer_segmentation_finish`
//! in the same call. Every handle entry point uses `handle(...)` so a panic
//! leaves the handle usable only for destruction.

use std::ffi::{c_char, CStr};
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_infer::face::{self, FaceError};
use castor_infer::limits::{self, LimitError};
use castor_infer::part::{self, PartError, PartMapping};
use castor_infer::part_depth::{self, DepthError};
use castor_infer::part_repair;
use castor_infer::segmentation::{self, Letterbox};

use crate::{
    FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK,
};

/// Success status returned by the face finish steps when detection completed
/// with no face. It is not an error: the caller returns nil without falling
/// back to Swift.
pub const CASTOR_INFER_FACE_NONE: i32 = 4;

/// Status returned by `castor_infer_part_decompose_begin` when no pixel has
/// alpha > 0 (Swift `PartDecompositionError.emptyImage`).
pub const CASTOR_INFER_PART_EMPTY: i32 = 5;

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

#[repr(C)]
pub struct CastorInferStudentDescription {
    pub model: *const c_char,
    pub onnx: *const c_char,
    pub input: *const c_char,
    pub output: *const c_char,
    pub tags: *const u8,
    pub tags_length: usize,
    pub height: u32,
    pub width: u32,
    pub tag_count: u32,
    pub has_crop_threshold: u32,
    pub crop_threshold: f32,
}

#[repr(C)]
pub struct CastorInferRefinerDescription {
    pub model: *const c_char,
    pub onnx: *const c_char,
    pub input: *const c_char,
    pub output: *const c_char,
    pub tile: u32,
    pub overlap: u32,
    pub factor: f32,
    pub cull: f32,
}

#[repr(C)]
pub struct CastorInferPartDescription {
    pub format: i64,
    pub name: *const c_char,
    pub version: *const c_char,
    pub precision: *const c_char,
    pub body: CastorInferStudentDescription,
    pub head: CastorInferStudentDescription,
    pub refiner: CastorInferRefinerDescription,
    pub draw_order: *const u8,
    pub draw_order_length: usize,
    pub canvas_long_side: u32,
    pub canvas_multiple: u32,
    pub draw_order_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CastorInferPartMapping {
    pub source_width: i64,
    pub source_height: i64,
    pub crop_x: i64,
    pub crop_y: i64,
    pub pad_x: i64,
    pub pad_y: i64,
    pub padded_width: i64,
    pub padded_height: i64,
    pub canvas_width: i64,
    pub canvas_height: i64,
}

impl From<PartMapping> for CastorInferPartMapping {
    fn from(mapping: PartMapping) -> Self {
        Self {
            source_width: mapping.source_width,
            source_height: mapping.source_height,
            crop_x: mapping.crop_x,
            crop_y: mapping.crop_y,
            pad_x: mapping.pad_x,
            pad_y: mapping.pad_y,
            padded_width: mapping.padded_width,
            padded_height: mapping.padded_height,
            canvas_width: mapping.canvas_width,
            canvas_height: mapping.canvas_height,
        }
    }
}

#[repr(C)]
pub struct CastorInferDepthDescription {
    pub format: i64,
    pub model: *const c_char,
    pub onnx: *const c_char,
    pub input: *const c_char,
    pub output: *const c_char,
    pub height: u32,
    pub width: u32,
    pub input_tags: *const u8,
    pub input_tags_length: usize,
    pub input_tag_count: u32,
    pub depth_tags: *const u8,
    pub depth_tags_length: usize,
    pub depth_tag_count: u32,
    pub fallback: *const f32,
    pub fallback_length: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CastorInferPartInfo {
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub part_count: u32,
    pub has_head_box: u32,
    pub head_box: [i64; 4],
    pub mapping: CastorInferPartMapping,
    pub refiner_tiles: u32,
    pub has_depth_input: u32,
    pub depth_frame_width: u32,
    pub depth_frame_height: u32,
    pub depth_offset_x: i64,
    pub depth_offset_y: i64,
    pub depth_fitted_width: u32,
    pub depth_fitted_height: u32,
    pub depth_canvas_width: u32,
    pub depth_canvas_height: u32,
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
    Part(part::PartSession),
    PartDepth(part_depth::DepthSession),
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

    fn part_request(&self) -> Option<part::PartRequest<'_>> {
        match self {
            WorkState::Part(session) => session.request(),
            _ => None,
        }
    }

    fn part(&mut self) -> Option<&mut part::PartSession> {
        match self {
            WorkState::Part(session) => Some(session),
            _ => None,
        }
    }

    fn depth_request(&self) -> Option<part_depth::DepthRequest<'_>> {
        match self {
            WorkState::PartDepth(session) => session.request(),
            _ => None,
        }
    }

    fn depth(&mut self) -> Option<&mut part_depth::DepthSession> {
        match self {
            WorkState::PartDepth(session) => Some(session),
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

fn part_status(error: PartError) -> i32 {
    match error {
        PartError::InvalidArgument => CASTOR_INVALID_ARGUMENT,
        PartError::InvalidState => CASTOR_INVALID_STATE,
        PartError::Allocation => CASTOR_INTERNAL_ERROR,
        PartError::EmptyImage => CASTOR_INFER_PART_EMPTY,
    }
}

fn depth_status(error: DepthError) -> i32 {
    match error {
        DepthError::InvalidArgument => CASTOR_INVALID_ARGUMENT,
        DepthError::InvalidState => CASTOR_INVALID_STATE,
        DepthError::Allocation => CASTOR_INTERNAL_ERROR,
    }
}

fn c_string(pointer: *const c_char) -> Result<String, LimitError> {
    if pointer.is_null() {
        return Err(LimitError::InvalidArgument);
    }
    let bytes = unsafe { CStr::from_ptr(pointer) }.to_bytes();
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| LimitError::InvalidArgument)
}

fn optional_c_string(pointer: *const c_char) -> Result<Option<String>, LimitError> {
    if pointer.is_null() {
        Ok(None)
    } else {
        c_string(pointer).map(Some)
    }
}

fn tag_list(pointer: *const u8, length: usize, count: u32) -> Result<Vec<String>, LimitError> {
    let count = count as usize;
    if count > limits::MAX_PARTS {
        return Err(LimitError::InvalidArgument);
    }
    let mut tags: Vec<String> = Vec::new();
    limits::reserve_exact(&mut tags, count)?;
    if count == 0 {
        if length != 0 {
            return Err(LimitError::InvalidArgument);
        }
        return Ok(tags);
    }
    if pointer.is_null() || length == 0 {
        return Err(LimitError::InvalidArgument);
    }
    let bytes = unsafe { slice::from_raw_parts(pointer, length) };
    let mut start = 0usize;
    for _ in 0..count {
        if start >= bytes.len() {
            return Err(LimitError::InvalidArgument);
        }
        let end = bytes[start..]
            .iter()
            .position(|&byte| byte == 0)
            .map(|offset| start + offset)
            .ok_or(LimitError::InvalidArgument)?;
        let text = std::str::from_utf8(&bytes[start..end]).map_err(|_| LimitError::InvalidArgument)?;
        let mut owned = String::new();
        owned.try_reserve_exact(text.len()).map_err(|_| LimitError::Allocation)?;
        owned.push_str(text);
        tags.push(owned);
        start = end + 1;
    }
    if start != bytes.len() {
        return Err(LimitError::InvalidArgument);
    }
    Ok(tags)
}

unsafe fn parse_student(description: &CastorInferStudentDescription) -> Result<part::StudentSpec, LimitError> {
    let tags = tag_list(description.tags, description.tags_length, description.tag_count)?;
    Ok(part::StudentSpec {
        model: c_string(description.model)?,
        onnx: optional_c_string(description.onnx)?,
        input: c_string(description.input)?,
        output: c_string(description.output)?,
        height: description.height as usize,
        width: description.width as usize,
        tags,
        crop_threshold: if description.has_crop_threshold != 0 {
            Some(description.crop_threshold)
        } else {
            None
        },
    })
}

unsafe fn parse_description(
    description: *const CastorInferPartDescription,
) -> Result<part::OwnedDescription, LimitError> {
    if description.is_null() {
        return Err(LimitError::InvalidArgument);
    }
    let description = &*description;
    let body = parse_student(&description.body)?;
    let head = parse_student(&description.head)?;
    let refiner = part::RefinerSpec {
        model: c_string(description.refiner.model)?,
        onnx: optional_c_string(description.refiner.onnx)?,
        input: c_string(description.refiner.input)?,
        output: c_string(description.refiner.output)?,
        tile: description.refiner.tile as usize,
        overlap: description.refiner.overlap as usize,
        factor: description.refiner.factor,
        cull: description.refiner.cull,
    };
    let draw_order = tag_list(
        description.draw_order,
        description.draw_order_length,
        description.draw_order_count,
    )?;
    let spec = part::PartSpec {
        format: description.format,
        name: c_string(description.name)?,
        version: c_string(description.version)?,
        precision: optional_c_string(description.precision)?,
        canvas_long_side: description.canvas_long_side as usize,
        canvas_multiple: description.canvas_multiple as usize,
        body,
        head,
        refiner,
        draw_order,
    };
    part::OwnedDescription::new(spec).map_err(|error| match error {
        PartError::InvalidArgument => LimitError::InvalidArgument,
        PartError::Allocation => LimitError::Allocation,
        _ => LimitError::InvalidArgument,
    })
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
        } else if let Some(request) = work.state.part_request() {
            request.model.as_ptr() as *const u8
        } else if let Some(request) = work.state.depth_request() {
            request.model.as_ptr() as *const u8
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
        } else if let Some(request) = work.state.part_request() {
            request.input.as_ptr() as *const u8
        } else if let Some(request) = work.state.depth_request() {
            request.input.as_ptr() as *const u8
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
        } else if let Some(request) = work.state.part_request() {
            request.output.as_ptr() as *const u8
        } else if let Some(request) = work.state.depth_request() {
            request.output.as_ptr() as *const u8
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
        } else if work.state.part_request().is_some() || work.state.depth_request().is_some() {
            1
        } else {
            0
        }
    }
}

crate::castor_ffi! {
    /// Number of tensors in the active model request: 1 for the
    /// single-tensor requests and the tile count for a refiner batch; 0 when
    /// no request is pending.
    fn castor_infer_work_request_batch_count(work: *const CastorInferWork) handle(work) -> u32 {
        if work.is_null() {
            return 0;
        }
        let work = unsafe { &*work };
        if work.state.segmentation().is_some() {
            1
        } else if work.state.face_request().is_some() {
            1
        } else if let Some(request) = work.state.part_request() {
            request.batch_count
        } else if work.state.depth_request().is_some() {
            1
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
        } else if let Some(request) = work.state.part_request() {
            if index == 0 {
                request.output.as_ptr() as *const u8
            } else {
                ptr::null()
            }
        } else if let Some(request) = work.state.depth_request() {
            if index == 0 {
                request.output.as_ptr() as *const u8
            } else {
                ptr::null()
            }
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
        if let Some(request) = work.state.part_request() {
            if capacity < request.rank as u32 {
                return CASTOR_INVALID_ARGUMENT;
            }
            unsafe {
                ptr::copy_nonoverlapping(request.shape.as_ptr(), out_dims, request.rank);
                *out_rank = request.rank as u32;
            }
            return CASTOR_OK;
        }
        if let Some(request) = work.state.depth_request() {
            if capacity < request.shape.len() as u32 {
                return CASTOR_INVALID_ARGUMENT;
            }
            unsafe {
                ptr::copy_nonoverlapping(request.shape.as_ptr(), out_dims, request.shape.len());
                *out_rank = request.shape.len() as u32;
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

crate::castor_ffi! {
    /// Starts the part decomposition: validates the description, builds the
    /// canvas and body letterbox, and leaves the body student request active.
    fn castor_infer_part_decompose_begin(
        work: *mut CastorInferWork,
        description: *const CastorInferPartDescription,
        rgba: *const u8,
        rgba_length: usize,
        width: u32,
        height: u32,
        keeps_depth_input: u8,
        refiner_batch: u32,
    ) handle(work) -> i32 {
        if work.is_null() || description.is_null() || rgba.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        if !matches!(work.state, WorkState::Empty) {
            return CASTOR_INVALID_STATE;
        }
        let width = width as usize;
        let height = height as usize;
        if let Err(error) = part::check_part_description_inputs(width, height, rgba_length) {
            return status_for(error);
        }
        let owned = match unsafe { parse_description(description) } {
            Ok(owned) => owned,
            Err(error) => return status_for(error),
        };
        let pixels = unsafe { slice::from_raw_parts(rgba, rgba_length) };
        match part::PartSession::begin(
            owned,
            pixels,
            width,
            height,
            keeps_depth_input != 0,
            refiner_batch as usize,
        ) {
            Ok(session) => {
                work.state = WorkState::Part(session);
                CASTOR_OK
            }
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes the `[1, 4, bodyH, bodyW]` body student input from the stored
    /// letterboxed canvas.
    fn castor_infer_part_decompose_write_body_input(
        work: *mut CastorInferWork,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match session.write_body_input(out) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Consumes the lent body student answer.
    fn castor_infer_part_decompose_body_finish(
        work: *mut CastorInferWork,
        answer: *const f32,
        answer_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || answer.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let answer = unsafe { slice::from_raw_parts(answer, answer_length) };
        match session.body_finish(answer) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes the `[1, 4, headH, headW]` head student input.
    fn castor_infer_part_decompose_write_head_input(
        work: *mut CastorInferWork,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match session.write_head_input(out) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Consumes the lent head student answer.
    fn castor_infer_part_decompose_head_finish(
        work: *mut CastorInferWork,
        answer: *const f32,
        answer_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || answer.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let answer = unsafe { slice::from_raw_parts(answer, answer_length) };
        match session.head_finish(answer) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes item `item` of the pending refiner batch input.
    fn castor_infer_part_decompose_write_refiner_input(
        work: *mut CastorInferWork,
        item: u32,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match session.write_refiner_input(item, out) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Consumes the lent refiner batch answers.
    fn castor_infer_part_decompose_refiner_finish(
        work: *mut CastorInferWork,
        answers: *const *const f32,
        lengths: *const usize,
        count: usize,
    ) handle(work) -> i32 {
        if work.is_null() || count > limits::MAX_TILES {
            return CASTOR_INVALID_ARGUMENT;
        }
        if count > 0 && (answers.is_null() || lengths.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let mut refs: Vec<&[f32]> = Vec::new();
        if let Err(error) = limits::reserve_exact(&mut refs, count) {
            return status_for(error);
        }
        if count > 0 {
            let raw_answers = unsafe { slice::from_raw_parts(answers, count) };
            let raw_lengths = unsafe { slice::from_raw_parts(lengths, count) };
            for index in 0..count {
                let length = raw_lengths[index];
                if raw_answers[index].is_null() || length == 0 || length > limits::MAX_MODEL_VALUES {
                    return CASTOR_INVALID_ARGUMENT;
                }
                refs.push(unsafe { slice::from_raw_parts(raw_answers[index], length) });
            }
        }
        match session.refiner_finish(&refs) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes the finished decomposition metadata.
    fn castor_infer_part_decompose_info(
        work: *const CastorInferWork,
        out_info: *mut CastorInferPartInfo,
    ) handle(work) -> i32 {
        if work.is_null() || out_info.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &*work };
        let WorkState::Part(session) = &work.state else {
            return CASTOR_INVALID_STATE;
        };
        let info = match session.info() {
            Ok(info) => info,
            Err(error) => return part_status(error),
        };
        let target = unsafe { &mut *out_info };
        *target = CastorInferPartInfo {
            canvas_width: info.canvas_width,
            canvas_height: info.canvas_height,
            part_count: info.part_count,
            has_head_box: if info.has_head_box { 1 } else { 0 },
            head_box: info.head_box,
            mapping: info.mapping.into(),
            refiner_tiles: info.refiner_tiles,
            has_depth_input: if info.has_depth_input { 1 } else { 0 },
            depth_frame_width: info.depth_frame_width,
            depth_frame_height: info.depth_frame_height,
            depth_offset_x: info.depth_offset_x,
            depth_offset_y: info.depth_offset_y,
            depth_fitted_width: info.depth_fitted_width,
            depth_fitted_height: info.depth_fitted_height,
            depth_canvas_width: info.depth_canvas_width,
            depth_canvas_height: info.depth_canvas_height,
        };
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Copies layer `index` into caller storage and releases Rust's buffer.
    fn castor_infer_part_decompose_take_layer(
        work: *mut CastorInferWork,
        index: u32,
        out_bytes: *mut u8,
        out_bytes_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_bytes.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let out = unsafe { slice::from_raw_parts_mut(out_bytes, out_bytes_length) };
        match session.take_layer(index as usize, out) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Copies the canvas into caller storage and releases Rust's buffer.
    fn castor_infer_part_decompose_take_canvas(
        work: *mut CastorInferWork,
        out_bytes: *mut u8,
        out_bytes_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_bytes.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let out = unsafe { slice::from_raw_parts_mut(out_bytes, out_bytes_length) };
        match session.take_canvas(out) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Copies the depth input picture into caller storage and releases it.
    fn castor_infer_part_decompose_take_depth_picture(
        work: *mut CastorInferWork,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_values.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match session.take_depth_picture(out) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Copies depth alpha `index` into caller storage and releases it.
    fn castor_infer_part_decompose_take_depth_alpha(
        work: *mut CastorInferWork,
        index: u32,
        out_bytes: *mut u8,
        out_bytes_length: usize,
    ) handle(work) -> i32 {
        if work.is_null() || out_bytes.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.part() else {
            return CASTOR_INVALID_STATE;
        };
        let out = unsafe { slice::from_raw_parts_mut(out_bytes, out_bytes_length) };
        match session.take_depth_alpha(index as usize, out) {
            Ok(()) => CASTOR_OK,
            Err(error) => part_status(error),
        }
    }
}

crate::castor_ffi! {
    /// `PartDecomposer.straightRGBA`: straight RGBA of a premultiplied bitmap
    /// (`source_length == width * height * 4`), with the subject mask when it
    /// is non-null and has the same size (`mask_width * mask_height`). Writes
    /// the straight RGBA bytes into `out_rgba`. Non-finite mask values, bad
    /// sizes or lengths return 1 without touching `out_rgba`; allocation
    /// failures return 3.
    fn castor_infer_part_repair_straight(
        source: *const u8,
        source_length: usize,
        width: u32,
        height: u32,
        subject_mask: *const f32,
        subject_mask_length: usize,
        mask_width: u32,
        mask_height: u32,
        out_rgba: *mut u8,
        out_rgba_length: usize,
    ) -> i32 {
        if source.is_null() || out_rgba.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let (width, height) = (width as usize, height as usize);
        if width == 0 || height == 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let pixels = match limits::check_image_dimensions(width, height) {
            Ok(pixels) => pixels,
            Err(error) => return status_for(error),
        };
        let bytes = match limits::checked_mul(pixels, 4) {
            Ok(bytes) => bytes,
            Err(error) => return status_for(error),
        };
        if source_length != bytes || out_rgba_length != bytes {
            return CASTOR_INVALID_ARGUMENT;
        }
        let use_mask = !subject_mask.is_null()
            && mask_width as usize == width
            && mask_height as usize == height;
        let mask_values = if use_mask {
            if subject_mask_length != pixels {
                return CASTOR_INVALID_ARGUMENT;
            }
            Some(unsafe { slice::from_raw_parts(subject_mask, subject_mask_length) })
        } else {
            None
        };
        let source_pixels = unsafe { slice::from_raw_parts(source, source_length) };
        let out = unsafe { slice::from_raw_parts_mut(out_rgba, out_rgba_length) };
        let mask = mask_values.map(|values| (values, width, height));
        match part_repair::straight_rgba_into(source_pixels, width, height, mask, out) {
            Ok(()) => CASTOR_OK,
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// `PartDecomposer.repaired`: opaque source colour everywhere except the
    /// masked pixels (`repair_mask[i * 4] >= 128`) covered by the resolved
    /// backing layers (`layers` point to `layer_count` straight RGBA canvases
    /// of `canvas_width * canvas_height * 4` bytes, read without copying).
    /// Writes `width * height * 4` RGBA bytes into `out_pixels`. Bad sizes,
    /// lengths, mapping or layers return 1 without touching `out_pixels`;
    /// allocation failures return 3.
    fn castor_infer_part_repair_repaired(
        source: *const u8,
        source_length: usize,
        width: u32,
        height: u32,
        repair_mask: *const u8,
        repair_mask_length: usize,
        canvas_width: u32,
        canvas_height: u32,
        mapping: *const CastorInferPartMapping,
        layers: *const *const u8,
        layer_lengths: *const usize,
        layer_count: usize,
        out_pixels: *mut u8,
        out_pixels_length: usize,
    ) -> i32 {
        if source.is_null() || repair_mask.is_null() || mapping.is_null() || out_pixels.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if layer_count > part_repair::MAX_LAYERS {
            return CASTOR_INVALID_ARGUMENT;
        }
        if layer_count > 0 && (layers.is_null() || layer_lengths.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let (width, height) = (width as usize, height as usize);
        let (canvas_width, canvas_height) = (canvas_width as usize, canvas_height as usize);
        if width == 0 || height == 0 || canvas_width == 0 || canvas_height == 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let pixels = match limits::check_image_dimensions(width, height) {
            Ok(pixels) => pixels,
            Err(error) => return status_for(error),
        };
        let bytes = match limits::checked_mul(pixels, 4) {
            Ok(bytes) => bytes,
            Err(error) => return status_for(error),
        };
        let canvas_pixels = match limits::check_image_dimensions(canvas_width, canvas_height) {
            Ok(pixels) => pixels,
            Err(error) => return status_for(error),
        };
        let canvas_bytes = match limits::checked_mul(canvas_pixels, 4) {
            Ok(bytes) => bytes,
            Err(error) => return status_for(error),
        };
        if source_length != bytes
            || repair_mask_length != bytes
            || out_pixels_length != bytes
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let raw_mapping = unsafe { &*mapping };
        let mapping = PartMapping {
            source_width: raw_mapping.source_width,
            source_height: raw_mapping.source_height,
            crop_x: raw_mapping.crop_x,
            crop_y: raw_mapping.crop_y,
            pad_x: raw_mapping.pad_x,
            pad_y: raw_mapping.pad_y,
            padded_width: raw_mapping.padded_width,
            padded_height: raw_mapping.padded_height,
            canvas_width: raw_mapping.canvas_width,
            canvas_height: raw_mapping.canvas_height,
        };
        let mut refs: Vec<&[u8]> = Vec::new();
        if let Err(error) = limits::reserve_exact(&mut refs, layer_count) {
            return status_for(error);
        }
        if layer_count > 0 {
            let raw_layers = unsafe { slice::from_raw_parts(layers, layer_count) };
            let raw_lengths = unsafe { slice::from_raw_parts(layer_lengths, layer_count) };
            for index in 0..layer_count {
                if raw_layers[index].is_null() || raw_lengths[index] != canvas_bytes {
                    return CASTOR_INVALID_ARGUMENT;
                }
                refs.push(unsafe { slice::from_raw_parts(raw_layers[index], canvas_bytes) });
            }
        }
        let source_pixels = unsafe { slice::from_raw_parts(source, source_length) };
        let mask_pixels = unsafe { slice::from_raw_parts(repair_mask, repair_mask_length) };
        let out = unsafe { slice::from_raw_parts_mut(out_pixels, out_pixels_length) };
        match part_repair::repaired_into(
            source_pixels,
            width,
            height,
            mask_pixels,
            canvas_width,
            canvas_height,
            &mapping,
            &refs,
            out,
        ) {
            Ok(()) => CASTOR_OK,
            Err(error) => status_for(error),
        }
    }
}

unsafe fn parse_depth_description(
    description: *const CastorInferDepthDescription,
) -> Result<part_depth::OwnedDepthDescription, DepthError> {
    if description.is_null() {
        return Err(DepthError::InvalidArgument);
    }
    let description = &*description;
    let model = c_string(description.model).map_err(DepthError::from)?;
    let onnx = optional_c_string(description.onnx).map_err(DepthError::from)?;
    let input = c_string(description.input).map_err(DepthError::from)?;
    let output = c_string(description.output).map_err(DepthError::from)?;
    let input_tags = tag_list(
        description.input_tags,
        description.input_tags_length,
        description.input_tag_count,
    )
    .map_err(DepthError::from)?;
    let depth_tags = tag_list(
        description.depth_tags,
        description.depth_tags_length,
        description.depth_tag_count,
    )
    .map_err(DepthError::from)?;
    let count = description.depth_tag_count as usize;
    if description.fallback_length != count || count > limits::MAX_PARTS {
        return Err(DepthError::InvalidArgument);
    }
    let fallback = if count == 0 {
        Vec::new()
    } else {
        if description.fallback.is_null() {
            return Err(DepthError::InvalidArgument);
        }
        let raw = slice::from_raw_parts(description.fallback, count);
        let mut values = limits::alloc_values::<f32>(count).map_err(DepthError::from)?;
        values.extend_from_slice(raw);
        values
    };
    let spec = part_depth::DepthSpec {
        format: description.format,
        model,
        onnx,
        input,
        output,
        height: description.height as usize,
        width: description.width as usize,
        input_tags,
        depth_tags,
        fallback,
    };
    part_depth::OwnedDepthDescription::new(spec)
}

crate::castor_ffi! {
    /// `PartDepthModel.estimate`: starts the one-model depth hand-off for the
    /// validated `depth.json` description. `picture` (`4 * height * width`
    /// finite floats) and `alphas` (`input_tag_count` planes of
    /// `height * width` bytes, borrowed only for validation here and read
    /// again by `write_input`/`finish`) are not retained. On success the
    /// handle holds the depth request (model, input, output and shape
    /// `[1, 4 + inputTagCount, height, width]`). Returns 0 on success, 1 on
    /// invalid arguments/limits or a description that fails validation, 2 in
    /// the wrong state, 3 on allocation failure.
    fn castor_infer_part_depth_begin(
        work: *mut CastorInferWork,
        description: *const CastorInferDepthDescription,
        picture: *const f32,
        picture_length: usize,
        alphas: *const *const u8,
        alpha_lengths: *const usize,
        alpha_count: usize,
    ) handle(work) -> i32 {
        if work.is_null()
            || description.is_null()
            || picture.is_null()
            || alphas.is_null()
            || alpha_lengths.is_null()
            || alpha_count == 0
            || alpha_count > limits::MAX_PARTS
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        if !matches!(work.state, WorkState::Empty) {
            return CASTOR_INVALID_STATE;
        }
        let desc = match unsafe { parse_depth_description(description) } {
            Ok(desc) => desc,
            Err(error) => return depth_status(error),
        };
        if alpha_count != desc.input_tag_count {
            return CASTOR_INVALID_ARGUMENT;
        }
        let lengths = unsafe { slice::from_raw_parts(alpha_lengths, alpha_count) };
        if let Err(error) = part_depth::check_input_lengths(picture_length, lengths, &desc) {
            return status_for(error);
        }
        let raw_alphas = unsafe { slice::from_raw_parts(alphas, alpha_count) };
        if raw_alphas.iter().any(|pointer| pointer.is_null()) {
            return CASTOR_INVALID_ARGUMENT;
        }
        work.state = WorkState::PartDepth(part_depth::DepthSession::new(desc));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Writes the `[1, 4 + inputTagCount, height, width]` depth model input
    /// directly into `out_values`: the picture planes copied unchanged and
    /// each alpha plane as `byte / 255`, in `inputTags` order. Validates
    /// lengths, pointers and finite picture values before writing. Returns 0
    /// on success, 1 on invalid arguments/limits or non-finite values, 2 in
    /// the wrong state, 3 on allocation failure; `out_values` is untouched on
    /// failure.
    fn castor_infer_part_depth_write_input(
        work: *mut CastorInferWork,
        picture: *const f32,
        picture_length: usize,
        alphas: *const *const u8,
        alpha_lengths: *const usize,
        alpha_count: usize,
        out_values: *mut f32,
        out_values_length: usize,
    ) handle(work) -> i32 {
        if work.is_null()
            || picture.is_null()
            || alphas.is_null()
            || alpha_lengths.is_null()
            || out_values.is_null()
            || alpha_count == 0
            || alpha_count > limits::MAX_PARTS
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let Some(session) = work.state.depth() else {
            return CASTOR_INVALID_STATE;
        };
        if !session.is_request() {
            return CASTOR_INVALID_STATE;
        }
        let plane = session.desc.plane();
        let expected_picture = match limits::checked_mul(4, plane) {
            Ok(values) => values,
            Err(error) => return status_for(error),
        };
        if alpha_count != session.desc.input_tag_count
            || picture_length != expected_picture
            || out_values_length != session.desc.input_values()
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let raw_alphas = unsafe { slice::from_raw_parts(alphas, alpha_count) };
        let raw_lengths = unsafe { slice::from_raw_parts(alpha_lengths, alpha_count) };
        let mut refs: Vec<&[u8]> = Vec::new();
        if let Err(error) = limits::reserve_exact(&mut refs, alpha_count) {
            return status_for(error);
        }
        for index in 0..alpha_count {
            if raw_alphas[index].is_null() || raw_lengths[index] != plane {
                return CASTOR_INVALID_ARGUMENT;
            }
            refs.push(unsafe { slice::from_raw_parts(raw_alphas[index], plane) });
        }
        let picture_slice = unsafe { slice::from_raw_parts(picture, picture_length) };
        let out = unsafe { slice::from_raw_parts_mut(out_values, out_values_length) };
        match session.write_input(picture_slice, &refs, out) {
            Ok(()) => CASTOR_OK,
            Err(error) => depth_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Consumes the lent depth answer (`depthTagCount * height * width`
    /// finite floats), then writes each depth plane directly into
    /// `out_planes[k]` (`depthTagCount` planes of `height * width` floats,
    /// `depthTags` order) and the per-part means into `out_means`
    /// (`depthTagCount` floats; a part with no alpha byte above 127 gets its
    /// resolved fixed fallback). The pointers and lengths are all validated
    /// before anything is written. A wrong answer size, non-finite answer,
    /// bad alpha/plane/means lengths or pointers returns 1 without touching
    /// the outputs; 2 in the wrong state; 3 on allocation failure.
    fn castor_infer_part_depth_finish(
        work: *mut CastorInferWork,
        answer: *const f32,
        answer_length: usize,
        alphas: *const *const u8,
        alpha_lengths: *const usize,
        alpha_count: usize,
        out_planes: *const *mut f32,
        out_plane_lengths: *const usize,
        out_plane_count: usize,
        out_means: *mut f32,
        out_means_length: usize,
    ) handle(work) -> i32 {
        if work.is_null()
            || answer.is_null()
            || alphas.is_null()
            || alpha_lengths.is_null()
            || out_planes.is_null()
            || out_plane_lengths.is_null()
            || out_means.is_null()
            || alpha_count == 0
            || alpha_count > limits::MAX_PARTS
            || out_plane_count == 0
            || out_plane_count > limits::MAX_PARTS
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let work = unsafe { &mut *work };
        let result = {
            let Some(session) = work.state.depth() else {
                return CASTOR_INVALID_STATE;
            };
            if !session.is_answer() {
                return CASTOR_INVALID_STATE;
            }
            let plane = session.desc.plane();
            if alpha_count != session.desc.input_tag_count
                || answer_length != session.desc.output_values()
                || out_plane_count != session.desc.depth_tag_count
                || out_means_length != session.desc.depth_tag_count
            {
                return CASTOR_INVALID_ARGUMENT;
            }
            let raw_alphas = unsafe { slice::from_raw_parts(alphas, alpha_count) };
            let raw_lengths = unsafe { slice::from_raw_parts(alpha_lengths, alpha_count) };
            let mut refs: Vec<&[u8]> = Vec::new();
            if let Err(error) = limits::reserve_exact(&mut refs, alpha_count) {
                return status_for(error);
            }
            for index in 0..alpha_count {
                if raw_alphas[index].is_null() || raw_lengths[index] != plane {
                    return CASTOR_INVALID_ARGUMENT;
                }
                refs.push(unsafe { slice::from_raw_parts(raw_alphas[index], plane) });
            }
            let raw_planes = unsafe { slice::from_raw_parts(out_planes, out_plane_count) };
            let raw_plane_lengths =
                unsafe { slice::from_raw_parts(out_plane_lengths, out_plane_count) };
            for index in 0..out_plane_count {
                if raw_planes[index].is_null() || raw_plane_lengths[index] != plane {
                    return CASTOR_INVALID_ARGUMENT;
                }
            }
            let mut planes: Vec<&mut [f32]> = Vec::new();
            if let Err(error) = limits::reserve_exact(&mut planes, out_plane_count) {
                return status_for(error);
            }
            for index in 0..out_plane_count {
                planes.push(unsafe { slice::from_raw_parts_mut(raw_planes[index], plane) });
            }
            let answer_slice = unsafe { slice::from_raw_parts(answer, answer_length) };
            let means = unsafe { slice::from_raw_parts_mut(out_means, out_means_length) };
            session.finish(answer_slice, &refs, &mut planes, means)
        };
        match result {
            Ok(()) => {
                work.state = WorkState::Finished;
                CASTOR_OK
            }
            Err(error) => depth_status(error),
        }
    }
}
