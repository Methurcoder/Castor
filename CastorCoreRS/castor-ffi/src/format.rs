//! C ABI for `castor-format` (binary plist avatar archives and saved-pet JSON).
//!
//! Three entry points: read an archive or a saved `CastorPet.json` into one
//! versioned result blob, and release that blob. Archive texture PNG bytes
//! are never copied; each texture in the archive blob is an offset/length
//! pair into the caller's input buffer. Saved-pet decoded data bytes are
//! carried in the blob.

use std::ptr;
use std::slice;

use castor_format::json::parse_json;
use castor_format::{read_archive_to_blob, read_saved_pet_to_blob, FormatError, MAX_INPUT_BYTES};

use crate::{CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

pub const CASTOR_FORMAT_OK: i32 = CASTOR_OK;
pub const CASTOR_FORMAT_INVALID_ARGUMENT: i32 = CASTOR_INVALID_ARGUMENT;
pub const CASTOR_FORMAT_INTERNAL_ERROR: i32 = CASTOR_INTERNAL_ERROR;
/// Input is not a valid binary plist archive or saved-pet JSON, exceeds a
/// safety limit, or is not supported. The caller falls back to Swift.
pub const CASTOR_FORMAT_MALFORMED: i32 = 4;
/// `flags` bit for `castor_format_read_saved_pet`: validate `evasionStyle`
/// against `EvasionStyle` like Mac `SavedPetCharacter` (set) or ignore the
/// field like `PetSource.SavedPet` (clear).
pub const CASTOR_FORMAT_SAVED_PET_VALIDATE_EVASION_STYLE: u32 = 1;

crate::castor_ffi! {
    /// Reads a binary plist `AvatarArchive` or `QualityAvatarArchive`.
    ///
    /// On success writes an owned, versioned result blob to `*out_blob` and
    /// `*out_length` and returns `CASTOR_FORMAT_OK`. On any error the outputs
    /// are left untouched. Release a successful blob with
    /// `castor_format_result_free`.
    fn castor_format_read_archive(
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if data.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_FORMAT_INVALID_ARGUMENT;
        }
        // Check the cap before forming a slice, and let the library reject
        // non-plist payloads (including zero length) as malformed data.
        if data_length > MAX_INPUT_BYTES {
            return CASTOR_FORMAT_MALFORMED;
        }
        let input = slice::from_raw_parts(data, data_length);
        match read_archive_to_blob(input) {
            Ok(blob) => {
                let boxed = blob.into_boxed_slice();
                let length = boxed.len();
                let pointer = Box::into_raw(boxed) as *mut u8;
                *out_blob = pointer;
                *out_length = length;
                CASTOR_FORMAT_OK
            }
            Err(FormatError::Allocation) => CASTOR_FORMAT_INTERNAL_ERROR,
            Err(FormatError::Malformed(_) | FormatError::Limit(_)) => CASTOR_FORMAT_MALFORMED,
        }
    }
}

crate::castor_ffi! {
    /// Reads a saved `CastorPet.json` payload (`document`, `imageData`,
    /// `arilsArchiveData`, `qualityArchiveData`, `evasionStyle`) into one
    /// owned versioned result blob. With `flags` bit
    /// `CASTOR_FORMAT_SAVED_PET_VALIDATE_EVASION_STYLE` set, `evasionStyle`
    /// must be a known `EvasionStyle`; without it the field is ignored like
    /// `PetSource.SavedPet`. On success writes `*out_blob` and `*out_length`
    /// and returns `CASTOR_FORMAT_OK`; on any error leaves both untouched.
    /// Release a successful blob with `castor_format_result_free`.
    fn castor_format_read_saved_pet(
        data: *const u8,
        data_length: usize,
        flags: u32,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if data.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_FORMAT_INVALID_ARGUMENT;
        }
        if flags & !CASTOR_FORMAT_SAVED_PET_VALIDATE_EVASION_STYLE != 0 {
            return CASTOR_FORMAT_INVALID_ARGUMENT;
        }
        if data_length > MAX_INPUT_BYTES {
            return CASTOR_FORMAT_MALFORMED;
        }
        let input = slice::from_raw_parts(data, data_length);
        let validate = flags & CASTOR_FORMAT_SAVED_PET_VALIDATE_EVASION_STYLE != 0;
        match read_saved_pet_to_blob(input, validate) {
            Ok(blob) => {
                let boxed = blob.into_boxed_slice();
                let length = boxed.len();
                let pointer = Box::into_raw(boxed) as *mut u8;
                *out_blob = pointer;
                *out_length = length;
                CASTOR_FORMAT_OK
            }
            Err(FormatError::Allocation) => CASTOR_FORMAT_INTERNAL_ERROR,
            Err(FormatError::Malformed(_) | FormatError::Limit(_)) => CASTOR_FORMAT_MALFORMED,
        }
    }
}

crate::castor_ffi! {
    /// Release a result blob returned by `castor_format_read_archive` or
    /// `castor_format_read_saved_pet`. `blob_length` must be the length
    /// written by that call.
    fn castor_format_result_free(blob: *mut u8, blob_length: usize) -> () {
        if blob.is_null() || blob_length == 0 {
            return;
        }
        let slice = ptr::slice_from_raw_parts_mut(blob, blob_length);
        drop(Box::from_raw(slice));
    }
}

crate::castor_ffi! {
    /// Validates one JSON document with Castor's unified reader
    /// (`castor_format::json`), matching the accepted Apple `JSONDecoder`
    /// syntax for the phase 5 conversation, settings and install kernels.
    /// Returns `CASTOR_FORMAT_OK` (0) when accepted, `CASTOR_FORMAT_MALFORMED`
    /// (4) for malformed or over-limit input, `CASTOR_FORMAT_INVALID_ARGUMENT`
    /// (1) for a null data pointer and `CASTOR_FORMAT_INTERNAL_ERROR` (3) on
    /// allocation failure or a caught panic. Phase 5 Rust modules call the
    /// same reader directly.
    fn castor_format_json_validate(data: *const u8, data_length: usize) -> i32 {
        if data.is_null() {
            return CASTOR_FORMAT_INVALID_ARGUMENT;
        }
        if data_length > MAX_INPUT_BYTES {
            return CASTOR_FORMAT_MALFORMED;
        }
        let input = slice::from_raw_parts(data, data_length);
        match parse_json(input) {
            Ok(_) => CASTOR_FORMAT_OK,
            Err(FormatError::Allocation) => CASTOR_FORMAT_INTERNAL_ERROR,
            Err(FormatError::Malformed(_) | FormatError::Limit(_)) => CASTOR_FORMAT_MALFORMED,
        }
    }
}
