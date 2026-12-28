//! Install-lock discipline shared by later install-flow entry points.
//!
//! The OS lock (`castor_install_lock` in the host's C shim) is always acquired
//! and released by Swift. Rust never takes its own lock; an FFI call that may
//! change installed files receives Swift's "lock held" flag and must convert
//! it into an `InstallLockHeld` proof before touching the file system.

use crate::limits::InstallError;

/// Proof that the caller (Swift) holds `castor_install_lock` for the duration
/// of the current call. Construct only from the FFI flag `1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallLockHeld(());

impl InstallLockHeld {
    /// Converts the C ABI `lock_held` flag into a lock proof. Any value other
    /// than `1` is rejected as an invalid state, so a mutating entry point
    /// cannot silently run without the host lock.
    pub fn from_swift_flag(flag: u8) -> Result<Self, InstallError> {
        if flag == 1 {
            Ok(Self(()))
        } else {
            Err(InstallError::InvalidState)
        }
    }
}
