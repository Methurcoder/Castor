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
use std::sync::Mutex;

use castor_install::archive;
use castor_install::hash;
use castor_install::install_flow::{self, Action, InstallFlow, PruneFlow};
use castor_install::layout::{self, LayoutError, RetireAction, RetireState};
use castor_install::limits::{self, InstallError, KernelError};
use castor_install::lock::InstallLockHeld;
use castor_install::models::{self, ModelOutcome};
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
enum InstallSession {
    Install(Box<InstallFlow>),
    Prune(Box<PruneFlow>),
    Retire(Box<RetireState>),
}

pub struct CastorInstallHandle {
    poisoned: AtomicBool,
    session: Mutex<Option<InstallSession>>,
}

impl CastorInstallHandle {
    #[cfg(test)]
    pub(crate) fn new_for_test() -> Self {
        Self {
            poisoned: AtomicBool::new(false),
            session: Mutex::new(None),
        }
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

fn write_raw_blob(bytes: Vec<u8>, out_blob: *mut *mut u8, out_length: *mut usize) -> i32 {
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

fn lock_proof(lock_held: u8) -> Result<InstallLockHeld, i32> {
    InstallLockHeld::from_swift_flag(lock_held).map_err(|error| status_for(error))
}

crate::castor_ffi! {
    /// Creates one reusable install-flow handle. The handle carries the
    /// active install/prune session and the poison flag; destroy it with
    /// `castor_install_handle_free`, which also removes an interrupted stage.
    fn castor_install_handle_create(out_handle: *mut *mut CastorInstallHandle) -> i32 {
        if out_handle.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let boxed = Box::new(CastorInstallHandle {
            poisoned: AtomicBool::new(false),
            session: Mutex::new(None),
        });
        unsafe { *out_handle = Box::into_raw(boxed) };
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Frees an install-flow handle even when poisoned. An active install
    /// session drops its stage cleanup guard, removing partial work.
    fn castor_install_handle_free(handle: *mut CastorInstallHandle) -> () {
        if handle.is_null() {
            return;
        }
        drop(unsafe { Box::from_raw(handle) });
    }
}

crate::castor_ffi! {
    /// Starts `DesktopInstaller.install` from one JSON request (see
    /// `castor_install::install_flow::parse_install_request`). Swift must hold
    /// `castor_install_lock` (`lock_held == 1`). Returns 0 and a `CACT` v1
    /// action blob, or a kernel status on invalid arguments/allocation.
    fn castor_install_flow_install(
        handle: *mut CastorInstallHandle,
        lock_held: u8,
        request: *const u8,
        request_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(status) = lock_proof(lock_held) {
            return status;
        }
        let bytes = match unsafe { input_bytes(request, request_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let parsed = match install_flow::parse_install_request(bytes) {
            Ok(request) => request,
            Err(error) => return kernel_status(error),
        };
        let mut flow = match InstallFlow::new(parsed) {
            Ok(flow) => Box::new(flow),
            Err(error) => return kernel_status(error),
        };
        let action = match flow.advance(0) {
            Ok(action) => action,
            Err(error) => return kernel_status(error),
        };
        let handle_ref = unsafe { &*handle };
        match handle_ref.session.lock() {
            Ok(mut guard) => *guard = Some(InstallSession::Install(flow)),
            Err(_) => return CASTOR_INTERNAL_ERROR,
        }
        write_raw_blob(action, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Starts `DesktopInstaller.pruneOldVersions` (lock held by Swift). The
    /// flow emits `Trash` actions for verified old folders and finishes with
    /// the count of removed folders.
    fn castor_install_flow_prune(
        handle: *mut CastorInstallHandle,
        lock_held: u8,
        root: *const u8,
        root_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(status) = lock_proof(lock_held) {
            return status;
        }
        let bytes = match unsafe { input_bytes(root, root_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let root = match path_from_utf8(bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        let mut flow = Box::new(PruneFlow::new(root));
        let action = match flow.advance(0) {
            Ok(action) => action,
            Err(error) => return kernel_status(error),
        };
        let handle_ref = unsafe { &*handle };
        match handle_ref.session.lock() {
            Ok(mut guard) => *guard = Some(InstallSession::Prune(flow)),
            Err(_) => return CASTOR_INTERNAL_ERROR,
        }
        write_raw_blob(action, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Resumes the active install or prune flow with Swift's event code
    /// (0 ok, 1 caller cancellation, 2 URLError.cancelled, 3 downloadFailed(0),
    /// 4 other downloadFailed, 5 other URLError, 6 other callback error, 7
    /// ZIP validation refused). Returns the next `CACT` action blob.
    fn castor_install_flow_resume(
        handle: *mut CastorInstallHandle,
        lock_held: u8,
        event: u32,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(status) = lock_proof(lock_held) {
            return status;
        }
        let handle_ref = unsafe { &*handle };
        let mut guard = match handle_ref.session.lock() {
            Ok(guard) => guard,
            Err(_) => return CASTOR_INTERNAL_ERROR,
        };
        let action = match guard.as_mut() {
            Some(InstallSession::Install(flow)) => flow.advance(event),
            Some(InstallSession::Prune(flow)) => flow.advance(event),
            Some(InstallSession::Retire(state)) => encode_retire_action(state.resume(event)),
            None => return CASTOR_INVALID_STATE,
        };
        drop(guard);
        match action {
            Ok(bytes) => write_raw_blob(bytes, out_blob, out_length),
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Starts `DesktopInstaller.uninstall` (lock held by Swift). Returns a
    /// `CACT` blob (`DoneVoid` or an `Error` action), CASTOR_INSTALL_INVALID_STATE
    /// when no selection exists is not used (DoneVoid is returned), and
    /// CASTOR_INSTALL_DELEGATE when Swift must run its own implementation to
    /// reproduce a decoding/read error without counting a fallback.
    fn castor_install_flow_uninstall(
        handle: *mut CastorInstallHandle,
        lock_held: u8,
        root: *const u8,
        root_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let _ = handle;
        if let Err(status) = lock_proof(lock_held) {
            return status;
        }
        let bytes = match unsafe { input_bytes(root, root_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let root = match path_from_utf8(bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match install_flow::uninstall(&root) {
            Ok(Some(action)) => write_raw_blob(action, out_blob, out_length),
            Ok(None) => CASTOR_INSTALL_DELEGATE,
            Err(error) => kernel_status(error),
        }
    }
}

pub const CASTOR_INSTALL_LAYOUT_NOT_SELECTED: i32 = 8;
pub const CASTOR_INSTALL_LAYOUT_OCCUPIED: i32 = 9;

fn layout_status(error: LayoutError) -> i32 {
    match error {
        LayoutError::Kernel(error) => kernel_status(error),
        LayoutError::InvalidManifest => CASTOR_INSTALL_INVALID,
        LayoutError::NotSelected => CASTOR_INSTALL_LAYOUT_NOT_SELECTED,
        LayoutError::Occupied => CASTOR_INSTALL_LAYOUT_OCCUPIED,
        LayoutError::Delegate => CASTOR_INSTALL_DELEGATE,
    }
}

fn encode_retire_action(action: RetireAction) -> Result<Vec<u8>, KernelError> {
    match action {
        RetireAction::Trash(path) => Action::Trash(path).encode(),
        RetireAction::Done(count) => Action::DoneCount(count).encode(),
        RetireAction::Error(kind) => Action::Error(kind).encode(),
    }
}

crate::castor_ffi! {
    /// Decides whether `DesktopInstallLayout.selectedRoot` uses the legacy
    /// root: writes 1 to `out_legacy` when the new root has no selection and
    /// the legacy root has a selected version whose folder still exists.
    fn castor_install_layout_selected_root(
        root: *const u8,
        root_length: usize,
        legacy_root: *const u8,
        legacy_root_length: usize,
        out_legacy: *mut u8,
    ) -> i32 {
        if out_legacy.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let root_bytes = match unsafe { input_bytes(root, root_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let root = match path_from_utf8(root_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        let legacy = if legacy_root.is_null() || legacy_root_length == 0 {
            None
        } else {
            let bytes = match unsafe { input_bytes(legacy_root, legacy_root_length) } {
                Ok(bytes) => bytes,
                Err(error) => return kernel_status(error),
            };
            match path_from_utf8(bytes) {
                Ok(path) => Some(path),
                Err(error) => return kernel_status(error),
            }
        };
        match layout::selected_root_is_legacy(&root, legacy.as_deref()) {
            Ok(value) => {
                unsafe { *out_legacy = if value { 1 } else { 0 } };
                CASTOR_OK
            }
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Points `<launch_folder>/<stem>.app` at the selected version, replacing
    /// only a symlink verified to be Castor's; other existing entries are
    /// refused with status 9 (occupied), no selection with 8, invalid record
    /// with 4, and 6 asks Swift to reproduce its exact decoding/IO error.
    fn castor_install_layout_link(request: *const u8, request_length: usize) -> i32 {
        let bytes = match unsafe { input_bytes(request, request_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let parsed = match layout::parse_link_request(bytes) {
            Ok(request) => request,
            Err(error) => return kernel_status(error),
        };
        match layout::link_launch_entry(&parsed) {
            Ok(()) => CASTOR_OK,
            Err(error) => layout_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Removes `<launch_folder>/<stem>.app` only when it is a symlink whose
    /// destination equals the selected version's app path.
    fn castor_install_layout_remove(request: *const u8, request_length: usize) -> i32 {
        let bytes = match unsafe { input_bytes(request, request_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let parsed = match layout::parse_link_request(bytes) {
            Ok(request) => request,
            Err(error) => return kernel_status(error),
        };
        match layout::remove_launch_entry(&parsed.folder, parsed.component, &parsed.root, &parsed.launch_folder) {
            Ok(()) => CASTOR_OK,
            Err(error) => layout_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Starts `DesktopInstallLayout.retireLegacyVersions` (legacy lock held by
    /// Swift). Emits Trash actions for verified legacy folders, the receipt
    /// and metadata while no folder remains, and ends with DoneCount.
    fn castor_install_flow_retire(
        handle: *mut CastorInstallHandle,
        lock_held: u8,
        request: *const u8,
        request_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(status) = lock_proof(lock_held) {
            return status;
        }
        let bytes = match unsafe { input_bytes(request, request_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let parsed = match layout::parse_retire_request(bytes) {
            Ok(request) => request,
            Err(error) => return kernel_status(error),
        };
        let mut state = Box::new(layout::RetireState::new(parsed));
        let action = match encode_retire_action(state.start()) {
            Ok(action) => action,
            Err(error) => return kernel_status(error),
        };
        let handle_ref = unsafe { &*handle };
        match handle_ref.session.lock() {
            Ok(mut guard) => *guard = Some(InstallSession::Retire(state)),
            Err(_) => return CASTOR_INTERNAL_ERROR,
        }
        write_raw_blob(action, out_blob, out_length)
    }
}

fn model_outcome_blob(outcome: ModelOutcome) -> Result<Vec<u8>, KernelError> {
    let mut body: Vec<u8> = Vec::new();
    match outcome {
        ModelOutcome::Valid => body.push(0),
        ModelOutcome::Invalid(reason) => {
            body.push(1);
            let length = u32::try_from(reason.len()).map_err(|_| KernelError::Limit("model reason"))?;
            body.try_reserve(4usize.checked_add(reason.len()).ok_or(KernelError::Allocation)?)
                .map_err(|_| KernelError::Allocation)?;
            body.extend_from_slice(&length.to_le_bytes());
            body.extend_from_slice(reason.as_bytes());
        }
        ModelOutcome::Delegate => body.push(2),
    }
    blob_with_magic(b"CMDV", &body)
}

fn model_location_blob(index: Option<usize>) -> Result<Vec<u8>, KernelError> {
    let mut body: Vec<u8> = Vec::new();
    match index {
        Some(index) => {
            body.push(1);
            let index = u32::try_from(index).map_err(|_| KernelError::Limit("model index"))?;
            body.extend_from_slice(&index.to_le_bytes());
        }
        None => body.push(0),
    }
    blob_with_magic(b"CMLC", &body)
}

crate::castor_ffi! {
    /// Validates a model description file without reading the caller's real
    /// profile paths itself: `kind` 0 = parts.json, 1 = depth.json, 2 =
    /// feelings.json, `directory` is one candidate folder supplied by Swift.
    /// Returns a `CMDV` v1 blob: magic/version + u8 outcome (0 valid, 1 invalid
    /// + u32 UTF-8 reason length + message, 2 delegate to Swift for exact read
    /// or JSON decoding errors). Kernel failures return a non-zero status.
    fn castor_install_models_validate(
        kind: u8,
        directory: *const u8,
        directory_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        let outcome = match kind {
            0 => models::validate_parts_file(&dir),
            1 => models::validate_depth_file(&dir),
            2 => models::validate_feelings_file(&dir),
            _ => return CASTOR_INVALID_ARGUMENT,
        };
        match outcome.and_then(model_outcome_blob) {
            Ok(blob) => write_blob(blob, out_blob, out_length),
            Err(error) => kernel_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Locates the first candidate folder with a valid description and model
    /// files (`kind` 0 parts, 1 depth, 2 feelings; `runtime` 0 Core ML, 1 ONNX
    /// for parts/depth). `candidates` is a JSON array of folder paths from
    /// Swift's environment/receipt search. Returns a `CMLC` v1 blob:
    /// magic/version + u8 found + (if found) u32 candidate index.
    fn castor_install_models_locate(
        kind: u8,
        candidates: *const u8,
        candidates_length: usize,
        runtime: u8,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let bytes = match unsafe { input_bytes(candidates, candidates_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let parsed = match models::parse_candidates_json(bytes) {
            Ok(paths) => paths,
            Err(error) => return kernel_status(error),
        };
        let result = match kind {
            0 => models::locate_parts(&parsed, runtime),
            1 => models::locate_depth(&parsed, runtime),
            2 => {
                if runtime > 1 {
                    Err(KernelError::InvalidArgument)
                } else {
                    models::locate_feelings(&parsed)
                }
            }
            _ => Err(KernelError::InvalidArgument),
        };
        match result.and_then(model_location_blob) {
            Ok(blob) => write_blob(blob, out_blob, out_length),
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

// ------------------------------------------------- B-4 in-app records ---

pub const CASTOR_INSTALL_LINK_REFUSED: i32 = 7;

fn inapp_status(error: castor_install::in_app::InAppError) -> i32 {
    use castor_install::in_app::InAppError;
    match error {
        InAppError::RefusedLink => CASTOR_INSTALL_LINK_REFUSED,
        InAppError::Invalid => CASTOR_INSTALL_INVALID,
        InAppError::Delegate => CASTOR_INSTALL_DELEGATE,
        InAppError::Kernel(error) => kernel_status(error),
    }
}

fn optional_json_blob(magic: &[u8; 4], payload: Option<&[u8]>) -> Result<Vec<u8>, KernelError> {
    let mut body: Vec<u8> = Vec::new();
    match payload {
        Some(json) => {
            let length = u32::try_from(json.len()).map_err(|_| KernelError::Limit("json bytes"))?;
            let capacity = 5usize.checked_add(json.len()).ok_or(KernelError::Allocation)?;
            body.try_reserve_exact(capacity).map_err(|_| KernelError::Allocation)?;
            body.push(1);
            body.extend_from_slice(&length.to_le_bytes());
            body.extend_from_slice(json);
        }
        None => body.push(0),
    }
    blob_with_magic(magic, &body)
}

crate::castor_ffi! {
    /// Writes the starting status and request files for one `InAppSetup.Request`
    /// (JSON produced by Swift's default JSONEncoder). Returns 0 on success,
    /// 7 when the folder or record path is a symlink, 4 for malformed input,
    /// 6 when Swift should reproduce Foundation's exact error, or a kernel
    /// status (1/2/3/5) on Rust-side failure.
    fn castor_install_inapp_submit(
        request: *const u8,
        request_length: usize,
        directory: *const u8,
        directory_length: usize,
    ) -> i32 {
        let request = match unsafe { input_bytes(request, request_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir_bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(dir_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match castor_install::in_app::submit(request, &dir) {
            Ok(()) => CASTOR_OK,
            Err(error) => inapp_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Removes a waiting request file (best effort).
    fn castor_install_inapp_withdraw(directory: *const u8, directory_length: usize) -> i32 {
        let bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        castor_install::in_app::withdraw(&dir);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Takes and removes the waiting request. Writes a `CIRQ` v1 blob to
    /// `out_blob`: magic/version + u8 present + (if present) u32 JSON length +
    /// request JSON. Expired, malformed, symlinked or oversized requests return
    /// present=0 (and the file is removed unless the folder is a symlink).
    fn castor_install_inapp_take_request(
        directory: *const u8,
        directory_length: usize,
        now_reference: f64,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match castor_install::in_app::take_request(&dir, now_reference)
            .and_then(|value| optional_json_blob(b"CIRQ", value.as_deref()).map_err(Into::into))
        {
            Ok(blob) => write_blob(blob, out_blob, out_length),
            Err(error) => inapp_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes one `InAppSetup.Status` record (JSON from Swift's encoder) with
    /// the same folder/link/permission rules as `submit`.
    fn castor_install_inapp_report(
        status: *const u8,
        status_length: usize,
        directory: *const u8,
        directory_length: usize,
    ) -> i32 {
        let status = match unsafe { input_bytes(status, status_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir_bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(dir_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match castor_install::in_app::report(status, &dir) {
            Ok(()) => CASTOR_OK,
            Err(error) => inapp_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Reads the status file when it still belongs to `id` (UUID text),
    /// writing a `CIRS` v1 blob with the same present/JSON layout as `take`.
    fn castor_install_inapp_status(
        id: *const u8,
        id_length: usize,
        directory: *const u8,
        directory_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let id = match unsafe { input_text(id, id_length) } {
            Ok(text) => text,
            Err(error) => return kernel_status(error),
        };
        let dir_bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(dir_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match castor_install::in_app::status(id, &dir)
            .and_then(|value| optional_json_blob(b"CIRS", value.as_deref()).map_err(Into::into))
        {
            Ok(blob) => write_blob(blob, out_blob, out_length),
            Err(error) => inapp_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Writes the (empty) per-request cancel file.
    fn castor_install_inapp_cancel(
        id: *const u8,
        id_length: usize,
        directory: *const u8,
        directory_length: usize,
    ) -> i32 {
        let id = match unsafe { input_text(id, id_length) } {
            Ok(text) => text,
            Err(error) => return kernel_status(error),
        };
        let dir_bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(dir_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match castor_install::in_app::cancel(id, &dir) {
            Ok(()) => CASTOR_OK,
            Err(error) => inapp_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Reports whether the cancel file exists, writing 1/0 to `out_cancelled`.
    fn castor_install_inapp_is_cancelled(
        id: *const u8,
        id_length: usize,
        directory: *const u8,
        directory_length: usize,
        out_cancelled: *mut u8,
    ) -> i32 {
        if out_cancelled.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let id = match unsafe { input_text(id, id_length) } {
            Ok(text) => text,
            Err(error) => return kernel_status(error),
        };
        let dir_bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(dir_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match castor_install::in_app::is_cancelled(id, &dir) {
            Ok(value) => {
                unsafe { *out_cancelled = if value { 1 } else { 0 } };
                CASTOR_OK
            }
            Err(error) => inapp_status(error),
        }
    }
}

crate::castor_ffi! {
    /// Removes the per-request cancel file (best effort).
    fn castor_install_inapp_clear_cancel(
        id: *const u8,
        id_length: usize,
        directory: *const u8,
        directory_length: usize,
    ) -> i32 {
        let id = match unsafe { input_text(id, id_length) } {
            Ok(text) => text,
            Err(error) => return kernel_status(error),
        };
        let dir_bytes = match unsafe { input_bytes(directory, directory_length) } {
            Ok(bytes) => bytes,
            Err(error) => return kernel_status(error),
        };
        let dir = match path_from_utf8(dir_bytes) {
            Ok(path) => path,
            Err(error) => return kernel_status(error),
        };
        match castor_install::in_app::clear_cancel(id, &dir) {
            Ok(()) => CASTOR_OK,
            Err(error) => inapp_status(error),
        }
    }
}
