//! C ABI used by the Swift `PetRuntime` target.
//!
//! Every entry point validates its pointers and lengths. The writer is opaque
//! to the caller; encoded bytes are handed over as an owned buffer and must be
//! released with `castor_gif_buffer_free`.

use std::ptr;
use std::slice;

use castor_gif::{GifError, GifWriter};

pub const CASTOR_GIF_OK: i32 = 0;
pub const CASTOR_GIF_INVALID_ARGUMENT: i32 = 1;
pub const CASTOR_GIF_INVALID_STATE: i32 = 2;
pub const CASTOR_GIF_INTERNAL_ERROR: i32 = 3;

#[repr(C)]
pub struct CastorGifWriter {
    writer: GifWriter,
}

#[no_mangle]
pub unsafe extern "C" fn castor_gif_writer_create(
    width: u32,
    height: u32,
    out_writer: *mut *mut CastorGifWriter,
) -> i32 {
    if out_writer.is_null() {
        return CASTOR_GIF_INVALID_ARGUMENT;
    }
    match GifWriter::new(width, height) {
        Ok(writer) => {
            let boxed = Box::new(CastorGifWriter { writer });
            *out_writer = Box::into_raw(boxed);
            CASTOR_GIF_OK
        }
        Err(_) => CASTOR_GIF_INVALID_ARGUMENT,
    }
}

#[no_mangle]
pub unsafe extern "C" fn castor_gif_writer_append(
    handle: *mut CastorGifWriter,
    bgra: *const u8,
    length: usize,
    delay_centiseconds: u16,
    preview_out: *mut u8,
    preview_length: usize,
) -> i32 {
    if handle.is_null() || bgra.is_null() || preview_out.is_null() {
        return CASTOR_GIF_INVALID_ARGUMENT;
    }
    let handle = &mut *handle;
    let frame = slice::from_raw_parts(bgra, length);
    let expected = handle.writer.width() as usize * handle.writer.height() as usize * 4;
    if preview_length < expected {
        return CASTOR_GIF_INVALID_ARGUMENT;
    }
    let preview = slice::from_raw_parts_mut(preview_out, expected);
    match handle.writer.append(frame, delay_centiseconds, preview) {
        Ok(()) => CASTOR_GIF_OK,
        Err(GifError::Finished) => CASTOR_GIF_INVALID_STATE,
        Err(_) => CASTOR_GIF_INVALID_ARGUMENT,
    }
}

#[no_mangle]
pub unsafe extern "C" fn castor_gif_writer_finish(
    handle: *mut CastorGifWriter,
    out_data: *mut *mut u8,
    out_length: *mut usize,
) -> i32 {
    if handle.is_null() || out_data.is_null() || out_length.is_null() {
        return CASTOR_GIF_INVALID_ARGUMENT;
    }
    let handle = &mut *handle;
    match handle.writer.finish() {
        Ok(data) => {
            let boxed = data.into_boxed_slice();
            let length = boxed.len();
            let pointer = Box::into_raw(boxed) as *mut u8;
            *out_data = pointer;
            *out_length = length;
            CASTOR_GIF_OK
        }
        Err(GifError::Finished) => CASTOR_GIF_INVALID_STATE,
        Err(_) => CASTOR_GIF_INTERNAL_ERROR,
    }
}

#[no_mangle]
pub unsafe extern "C" fn castor_gif_writer_size(handle: *const CastorGifWriter) -> usize {
    if handle.is_null() {
        return 0;
    }
    (*handle).writer.byte_len()
}

#[no_mangle]
pub unsafe extern "C" fn castor_gif_writer_destroy(handle: *mut CastorGifWriter) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

/// Release a buffer returned by `castor_gif_writer_finish`.
#[no_mangle]
pub unsafe extern "C" fn castor_gif_buffer_free(data: *mut u8, length: usize) {
    if data.is_null() || length == 0 {
        return;
    }
    let slice = ptr::slice_from_raw_parts_mut(data, length);
    drop(Box::from_raw(slice));
}

#[no_mangle]
pub extern "C" fn castor_gif_core_version() -> *const u8 {
    // Static, NUL-terminated; the caller must not free it.
    b"0.1.0\0".as_ptr()
}
