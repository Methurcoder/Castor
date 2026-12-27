//! C ABI used by the Swift `PetRuntime` target.
//!
//! Every entry point validates its pointers and lengths. The writer is opaque
//! to the caller; encoded bytes are handed over as an owned buffer and must be
//! released with `castor_gif_buffer_free`.

use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_gif::{GifError, GifWriter};

use crate::FfiHandle;

pub const CASTOR_GIF_OK: i32 = 0;
pub const CASTOR_GIF_INVALID_ARGUMENT: i32 = 1;
pub const CASTOR_GIF_INVALID_STATE: i32 = 2;
pub const CASTOR_GIF_INTERNAL_ERROR: i32 = 3;

#[repr(C)]
pub struct CastorGifWriter {
    writer: GifWriter,
    poisoned: AtomicBool,
}

impl FfiHandle for CastorGifWriter {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

crate::castor_ffi! {
    fn castor_gif_writer_create(
        width: u32,
        height: u32,
        out_writer: *mut *mut CastorGifWriter,
    ) -> i32 {
        if out_writer.is_null() {
            return CASTOR_GIF_INVALID_ARGUMENT;
        }
        if width == 0 || height == 0 || width > u16::MAX as u32 || height > u16::MAX as u32 {
            return CASTOR_GIF_INVALID_ARGUMENT;
        }
        match GifWriter::new(width, height) {
            Ok(writer) => {
                let boxed = Box::new(CastorGifWriter { writer, poisoned: AtomicBool::new(false) });
                *out_writer = Box::into_raw(boxed);
                CASTOR_GIF_OK
            }
            Err(GifError::OutOfMemory) => CASTOR_GIF_INTERNAL_ERROR,
            Err(_) => CASTOR_GIF_INVALID_ARGUMENT,
        }
    }
}

crate::castor_ffi! {
    fn castor_gif_writer_append(
        handle: *mut CastorGifWriter,
        bgra: *const u8,
        length: usize,
        delay_centiseconds: u16,
        preview_out: *mut u8,
        preview_length: usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || bgra.is_null() || preview_out.is_null() {
            return CASTOR_GIF_INVALID_ARGUMENT;
        }
        let handle = &mut *handle;
        let Some(expected) = (handle.writer.width() as usize)
            .checked_mul(handle.writer.height() as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return CASTOR_GIF_INVALID_ARGUMENT;
        };
        if length != expected || preview_length < expected {
            return CASTOR_GIF_INVALID_ARGUMENT;
        }
        let frame = slice::from_raw_parts(bgra, length);
        let preview = slice::from_raw_parts_mut(preview_out, expected);
        match handle.writer.append(frame, delay_centiseconds, preview) {
            Ok(()) => CASTOR_GIF_OK,
            Err(GifError::Finished) => CASTOR_GIF_INVALID_STATE,
            Err(GifError::OutOfMemory) => CASTOR_GIF_INTERNAL_ERROR,
            Err(_) => CASTOR_GIF_INVALID_ARGUMENT,
        }
    }
}

crate::castor_ffi! {
    fn castor_gif_writer_finish(
        handle: *mut CastorGifWriter,
        out_data: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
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
}

crate::castor_ffi! {
    fn castor_gif_writer_size(handle: *const CastorGifWriter) handle(handle) -> usize {
        if handle.is_null() {
            return 0;
        }
        (*handle).writer.byte_len()
    }
}

crate::castor_ffi! {
    fn castor_gif_writer_destroy(handle: *mut CastorGifWriter) -> () {
        if !handle.is_null() {
            drop(Box::from_raw(handle));
        }
    }
}

crate::castor_ffi! {
    /// Release a buffer returned by `castor_gif_writer_finish`.
    fn castor_gif_buffer_free(data: *mut u8, length: usize) -> () {
        if data.is_null() || length == 0 {
            return;
        }
        let slice = ptr::slice_from_raw_parts_mut(data, length);
        drop(Box::from_raw(slice));
    }
}

crate::castor_ffi! {
    fn castor_gif_core_version() -> *const u8 {
        // Static, NUL-terminated; the caller must not free it.
        b"0.1.0\0".as_ptr()
    }
}
