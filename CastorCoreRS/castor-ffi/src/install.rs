//! C ABI scaffold for `castor-install`.
//!
//! Preparation exposes the shared archive/request size checks and the reusable
//! poisonable handle type. The Swift host owns `castor_install_lock`; mutating
//! entry points added later take a lock-held flag and convert it through
//! `castor_install::lock::InstallLockHeld`.

use std::sync::atomic::{AtomicBool, Ordering};

use castor_install::limits::{self, InstallError};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK};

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

pub(crate) fn status_for(error: InstallError) -> i32 {
    match error {
        InstallError::InvalidArgument | InstallError::Limit(_) => CASTOR_INVALID_ARGUMENT,
        InstallError::InvalidState => CASTOR_INVALID_STATE,
        InstallError::Allocation => CASTOR_INTERNAL_ERROR,
    }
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
