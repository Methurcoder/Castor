//! C ABI for `castor-install` (phase 5 package checks and ZIP extraction).
//!
//! The Swift host owns `castor_install_lock`; mutating entry points receive
//! the lock-held state from Swift (see `castor_install::lock::InstallLockHeld`)
//! and Rust never takes its own lock. Status codes for the kernel entry points
//! distinguish refused input (`CASTOR_INSTALL_INVALID`), inputs Rust leaves to
//! Swift (`CASTOR_INSTALL_DELEGATE`, no fallback counted) and Rust-side limit
//! or allocation failures (`CASTOR_INSTALL_LIMIT` / `CASTOR_INTERNAL_ERROR`,
//! one fallback counted by the Swift wrapper).

use std::path::PathBuf;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_install::archive;
use castor_install::hash;
use castor_install::limits::{self, InstallError, KernelError};
use castor_install::package;
use castor_install::version;
use castor_install::zip;

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK};

/// Kernel status codes (added in ABI 19).
pub const CASTOR_INSTALL_INVALID: i32 = 4;
pub const CASTOR_INSTALL_LIMIT: i32 = 5;
pub const CASTOR_INSTALL_DELEGATE: i32 = 6;

const RESULT_VERSION: u32 = 1;
const SHA_MAGIC: &[u8; 4] = b"CSHA";
const DISPLAY_MAGIC: &[u8; 4] = b"CVSN";

/// Reusable install-flow state. The poison flag is set when an FFI call on
/// this handle panics; afterwards only destruction is allowed.
pub struct CastorInstallHandle {
    poisoned: AtomicBool,
}

impl CastorInstallHandle {
    #[cfg(test)]
    pub(crate) fn new_for_test() -> Self {
        Self { poisoned: AtomicBool::new(false) }
    }
}

impl FfiHandle for CastorInstallHandle {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

/// Status mapping kept for the two preparation length-check exports.
pub(crate) fn status_for(error: InstallError) -> i32 {
    match error {
        InstallError::InvalidArgument | InstallError::Limit(_) => CASTOR_INVALID_ARGUMENT,
        InstallError::InvalidState => CASTOR_INVALID_STATE,
        InstallError::Allocation => CASTOR_INTERNAL_ERROR,
    }
}

fn kernel_status(error: KernelError) -> i32 {
    match error {
        KernelError::InvalidArgument => CASTOR_INVALID_ARGUMENT,
        KernelError::InvalidState => CASTOR_INVALID_STATE,
        KernelError::Allocation => CASTOR_INTERNAL_ERROR,
        KernelError::Invalid => CASTOR_INSTALL_INVALID,
        KernelError::Limit(_) => CASTOR_INSTALL_LIMIT,
        KernelError::Delegate => CASTOR_INSTALL_DELEGATE,
    }
}

/// Borrows caller bytes; a zero-length input may pass a null pointer.
unsafe fn input_bytes<'a>(data: *const u8, length: usize) -> Result<&'a [u8], KernelError> {
    if length == 0 {
        return Ok(&[]);
    }
    if data.is_null() {
        return Err(KernelError::InvalidArgument);
    }
    Ok(slice::from_raw_parts(data, length))
}

unsafe fn input_text<'a>(data: *const u8, length: usize) -> Result<&'a str, KernelError> {
    let bytes = input_bytes(data, length)?;
    core::str::from_utf8(bytes).map_err(|_| KernelError::InvalidArgument)
}

fn path_from_utf8(bytes: &[u8]) -> Result<PathBuf, KernelError> {
    if bytes.is_empty() {
        return Err(KernelError::InvalidArgument);
    }
    let text = core::str::from_utf8(bytes).map_err(|_| KernelError::InvalidArgument)?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let _ = text;
        Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        Ok(PathBuf::from(text))
    }
}

fn blob_with_magic(magic: &[u8; 4], payload: &[u8]) -> Result<Vec<u8>, KernelError> {
    let length = 8usize
        .checked_add(payload.len())
        .ok_or(KernelError::Allocation)?;
    let mut blob: Vec<u8> = Vec::new();
    blob.try_reserve_exact(length).map_err(|_| KernelError::Allocation)?;
    blob.extend_from_slice(magic);
    blob.extend_from_slice(&RESULT_VERSION.to_le_bytes());
    blob.extend_from_slice(payload);
    Ok(blob)
}

fn write_blob(bytes: Vec<u8>, out_blob: *mut *mut u8, out_length: *mut usize) -> i32 {
    if bytes.is_empty() {
        return CASTOR_INTERNAL_ERROR;
    }
    let boxed = bytes.into_boxed_slice();
    let length = boxed.len();
    let pointer = Box::into_raw(boxed) as *mut u8;
    unsafe {
        *out_blob = pointer;
        *out_length = length;
    }
    CASTOR_OK
}

fn sha_blob(hex: &str) -> Result<Vec<u8>, KernelError> {
    blob_with_magic(SHA_MAGIC, hex.as_bytes())
}

crate::castor_ffi! {
    /// Checks a downloaded archive size against the 2 GiB limit. Returns 0 on
    /// success and 1 (invalid argument) if over.
    fn castor_install_check_archive_size(byte_length: u64) -> i32 {
        match limits::check_archive_size(byte_length) {
            Ok(()) => CASTOR_OK,
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Checks an in-app setup request or status file size against the 8 KiB
    /// limit. Returns 0 on success and 1 (invalid argument) if over.
    fn castor_install_check_request_size(byte_length: usize) -> i32 {
        match limits::check_request_size(byte_length) {
            Ok(()) => CASTOR_OK,
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Lowercase hexadecimal SHA-256 of one byte buffer (at most 2 GiB) into a
    /// `CSHA` v1 blob (magic, u32 version 1, 64 ASCII hex bytes).
    fn castor_install_sha256_data(
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let input = match unsafe { input_bytes(data, data_length) } {
            Ok(input) => input,
            Err(error) => return kernel_status(error),
        };
        match hash::sha256_hex_bytes(input).and_then(|hex| sha_blob(&hex)) {
            Ok(blob) => write_blob(blob, out_blob, out_length),
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Streams one file with SHA-256 into a `CSHA` v1 blob. I/O failures
    /// return CASTOR_INSTALL_INVALID so Swift reopens the file and throws its
    /// own error without counting a fallback.
    fn castor_install_sha256_file(
        path: *const u8,
        path_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let bytes = match unsafe { input_bytes(path, path_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let path = match path_from_utf8(bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match hash::sha256_hex_file(&path).and_then(|hex| sha_blob(&hex)) {
            Ok(blob) => write_blob(blob, out_blob, out_length),
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Validates one in-memory package ZIP against `PackageZIP.validate`.
    /// Component code: 0 app, 1 NeuralTTS, 2 Feelings, 3 SeeThrough, 4 Depth.
    /// Returns 0 accepted, 4 refused (same Swift ZIPError.invalid), 6 delegate
    /// because a name is not ASCII, 5/3/1 on Rust limit/allocation/argument.
    fn castor_install_zip_validate(
        data: *const u8,
        data_length: usize,
        platform: *const u8,
        platform_length: usize,
        component: u32,
    ) -> i32 {
        let bytes = match unsafe { input_bytes(data, data_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let platform = match unsafe { input_text(platform, platform_length) } {
            Ok(platform) => platform,
            Err(error) => return kernel_status(error),
        };
        match archive::validate_zip(bytes, platform, component) {
            Ok(()) => CASTOR_OK,
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Runs the B-1 manifest package check on one packed `CPKG` v1 request
    /// (see `castor_install::package::package_check`). Returns 0 when the
    /// package and its URL are accepted, 4 for the same refusal as Swift's
    /// `InstallError.invalidManifest`, and limit/allocation/argument statuses
    /// for the Swift wrapper's fallback.
    fn castor_install_package_check(request: *const u8, request_length: usize) -> i32 {
        let bytes = match unsafe { input_bytes(request, request_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        match package::package_check(bytes) {
            Ok(()) => CASTOR_OK,
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Compares two ASCII version strings like `InAppSetup.isNewer(tag:than:)`,
    /// writing 0/1 to `out_newer` on success. Non-ASCII strings return
    /// CASTOR_INSTALL_DELEGATE without writing the output.
    fn castor_install_version_newer(
        tag: *const u8,
        tag_length: usize,
        than: *const u8,
        than_length: usize,
        out_newer: *mut u8,
    ) -> i32 {
        if out_newer.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let tag = match unsafe { input_text(tag, tag_length) } {
            Ok(text) => text,
            Err(error) => return kernel_status(error),
        };
        let than = match unsafe { input_text(than, than_length) } {
            Ok(text) => text,
            Err(error) => return kernel_status(error),
        };
        match version::is_newer(tag, than) {
            Ok(newer) => {
                unsafe { *out_newer = if newer { 1 } else { 0 } };
                CASTOR_OK
            }
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Formats an ASCII version tag like `InAppSetup.displayName` into a
    /// `CVSN` v1 blob (magic, u32 version 1, UTF-8 text). Non-ASCII input
    /// returns CASTOR_INSTALL_DELEGATE and leaves outputs untouched.
    fn castor_install_version_display_name(
        version_data: *const u8,
        version_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let text = match unsafe { input_text(version_data, version_length) } {
            Ok(text) => text,
            Err(error) => return kernel_status(error),
        };
        match version::display_name(text).and_then(|name| blob_with_magic(DISPLAY_MAGIC, name.as_bytes())) {
            Ok(blob) => write_blob(blob, out_blob, out_length),
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Streams one validated package ZIP from `archive_path` into
    /// `destination_path`. The destination must be absent (Rust creates and,
    /// on failure, removes it) or an empty real directory. Returns
    /// CASTOR_INSTALL_OK on success, CASTOR_INSTALL_DELEGATE (no writes) for a
    /// non-ASCII filename, CASTOR_INSTALL_INVALID for corrupt/unsafe/CRC or
    /// size-mismatched archives after removing everything written,
    /// CASTOR_INSTALL_INVALID_STATE when the destination is not an empty real
    /// directory, and limit/allocation/argument statuses otherwise.
    fn castor_install_zip_extract(
        archive_path: *const u8,
        archive_path_length: usize,
        destination_path: *const u8,
        destination_path_length: usize,
    ) -> i32 {
        let archive_bytes = match unsafe { input_bytes(archive_path, archive_path_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let destination_bytes = match unsafe { input_bytes(destination_path, destination_path_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let archive = match path_from_utf8(archive_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        let destination = match path_from_utf8(destination_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match zip::extract_zip(&archive, &destination) {
            Ok(()) => CASTOR_OK,
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Releases a result blob returned by an install kernel
    /// `castor_install_*` function. `blob_length` must be the written length.
    fn castor_install_result_free(blob: *mut u8, blob_length: usize) -> () {
        if blob.is_null() || blob_length == 0 {
            return;
        }
        let slice = ptr::slice_from_raw_parts_mut(blob, blob_length);
        drop(Box::from_raw(slice));
    }
}
