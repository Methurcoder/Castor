//! Shared size limits for the inference kernels.
//!
//! Every image-sized allocation checks its dimensions and arithmetic before
//! allocating, and reserves through `try_reserve` (directly or through
//! castor-rig's fallible helpers). Limit violations return `InvalidArgument`;
//! a failed reserve returns `Allocation`.

use castor_rig::image::{alloc_filled, alloc_with_capacity};

/// Maximum width or height of an image, mask or depth plane.
pub const MAX_IMAGE_SIDE: usize = 65_535;
/// Maximum pixels in one image, mask or depth plane (2^28).
pub const MAX_IMAGE_PIXELS: usize = 1 << 28;
/// Maximum values in one model input or output tensor (2^28).
pub const MAX_MODEL_VALUES: usize = 1 << 28;
/// Maximum number of parts across the body and head passes.
pub const MAX_PARTS: usize = 1024;
/// Maximum number of detection candidates in one pass.
pub const MAX_CANDIDATES: usize = 1 << 20;
/// Maximum number of refiner tiles for one canvas.
pub const MAX_TILES: usize = 1 << 18;
/// Maximum number of mesh points in one batched parallax depth or leg-cover call.
pub const MAX_PARALLAX_POINTS: usize = 1 << 20;

/// Failure from a limit check or fallible allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitError {
    InvalidArgument,
    Allocation,
}

/// Checked addition for offsets and sizes.
pub fn checked_add(a: usize, b: usize) -> Result<usize, LimitError> {
    a.checked_add(b).ok_or(LimitError::InvalidArgument)
}

/// Checked multiplication for sizes and strides.
pub fn checked_mul(a: usize, b: usize) -> Result<usize, LimitError> {
    a.checked_mul(b).ok_or(LimitError::InvalidArgument)
}

/// Checks one image size: both sides at most 65,535 and at most 2^28 pixels.
/// Returns the pixel count.
pub fn check_image_dimensions(width: usize, height: usize) -> Result<usize, LimitError> {
    if width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
        return Err(LimitError::InvalidArgument);
    }
    let pixels = checked_mul(width, height)?;
    if pixels > MAX_IMAGE_PIXELS {
        return Err(LimitError::InvalidArgument);
    }
    Ok(pixels)
}

/// RGBA8 bytes for an image after the size check (`pixels * 4`).
pub fn check_rgba_bytes(width: usize, height: usize) -> Result<usize, LimitError> {
    let pixels = check_image_dimensions(width, height)?;
    checked_mul(pixels, 4)
}

/// Checks one model tensor's value count (at most 2^28).
pub fn check_model_values(values: usize) -> Result<usize, LimitError> {
    if values > MAX_MODEL_VALUES {
        return Err(LimitError::InvalidArgument);
    }
    Ok(values)
}

/// Checks `channels * height * width` model values without overflow.
pub fn check_model_tensor(channels: usize, height: usize, width: usize) -> Result<usize, LimitError> {
    let pixels = check_image_dimensions(width, height)?;
    let values = checked_mul(channels, pixels)?;
    check_model_values(values)
}

/// Checks the part count (body and head together).
pub fn check_parts(count: usize) -> Result<usize, LimitError> {
    if count > MAX_PARTS {
        return Err(LimitError::InvalidArgument);
    }
    Ok(count)
}

/// Checks two part lists together without overflowing.
pub fn check_part_counts(body: usize, head: usize) -> Result<usize, LimitError> {
    let total = checked_add(body, head)?;
    check_parts(total)
}

/// Checks the candidate count for one detector pass.
pub fn check_candidates(count: usize) -> Result<usize, LimitError> {
    if count > MAX_CANDIDATES {
        return Err(LimitError::InvalidArgument);
    }
    Ok(count)
}

/// Checks the refiner tile count for one canvas.
pub fn check_tiles(count: usize) -> Result<usize, LimitError> {
    if count > MAX_TILES {
        return Err(LimitError::InvalidArgument);
    }
    Ok(count)
}

/// Fallible `try_reserve_exact` for variable-length buffers.
pub fn reserve_exact<T>(values: &mut Vec<T>, additional: usize) -> Result<(), LimitError> {
    values
        .try_reserve_exact(additional)
        .map_err(|_| LimitError::Allocation)
}

/// Zero-filled RGBA8 image buffer after the dimension checks. Uses castor-rig's
/// fallible `alloc_filled` (`try_reserve`, caught at the FFI boundary).
pub fn alloc_rgba(width: usize, height: usize) -> Result<Vec<u8>, LimitError> {
    let bytes = check_rgba_bytes(width, height)?;
    Ok(alloc_filled(bytes, 0))
}

/// Zero-filled float plane (`width * height`) after the dimension checks.
pub fn alloc_plane(width: usize, height: usize) -> Result<Vec<f32>, LimitError> {
    let pixels = check_image_dimensions(width, height)?;
    Ok(alloc_filled(pixels, 0.0))
}

/// Empty buffer reserved fallibly after the model-value limit check.
pub fn alloc_values<T>(capacity: usize) -> Result<Vec<T>, LimitError> {
    check_model_values(capacity)?;
    Ok(alloc_with_capacity(capacity))
}
