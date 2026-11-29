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
