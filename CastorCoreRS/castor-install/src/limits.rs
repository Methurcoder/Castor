//! Shared limits for install, package verification and in-app requests.
//!
//! These mirror the existing Swift installer bounds (`PackageZIP`, download
//! manifest checks and `InAppSetup`). They are checked before accepting input
//! and before allocating state sized by caller-supplied counts.

/// Largest downloaded archive accepted (2 GiB, the manifest fetch limit).
pub const MAX_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Largest total expanded size declared by a package (4 GiB, `PackageZIP`).
pub const MAX_EXPANDED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Largest central-directory entry count accepted (`u16` below 65,535).
pub const MAX_ENTRIES: usize = 65_534;
/// Largest file count in one update inventory (`UpdateInventory.validate`).
pub const MAX_FILES: usize = 20_000;
/// Largest UTF-8 path accepted by `DesktopInstaller.safeRelativePath`.
pub const MAX_PATH_BYTES: usize = 1_024;
/// Largest in-app setup request file accepted (8 KiB).
pub const MAX_REQUEST_BYTES: usize = 8_192;
/// Lifetime of an in-app setup request in seconds.
pub const REQUEST_LIFETIME_SECONDS: u32 = 60;

/// Failure from a limit check, lock check or fallible allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallError {
    InvalidArgument,
    InvalidState,
    Limit(&'static str),
    Allocation,
}

/// Checks a downloaded archive size against `MAX_ARCHIVE_BYTES`.
pub fn check_archive_size(bytes: u64) -> Result<(), InstallError> {
    if bytes > MAX_ARCHIVE_BYTES {
        Err(InstallError::Limit("archive bytes"))
    } else {
        Ok(())
    }
}

/// Checks a declared total expanded size against `MAX_EXPANDED_BYTES`.
pub fn check_expanded_size(bytes: u64) -> Result<(), InstallError> {
    if bytes > MAX_EXPANDED_BYTES {
        Err(InstallError::Limit("expanded bytes"))
    } else {
        Ok(())
    }
}

/// Checks a ZIP entry count against `MAX_ENTRIES`.
pub fn check_entries(count: usize) -> Result<(), InstallError> {
    if count > MAX_ENTRIES {
        Err(InstallError::Limit("zip entries"))
    } else {
        Ok(())
    }
}

/// Checks an inventory file count against `MAX_FILES`.
pub fn check_files(count: usize) -> Result<(), InstallError> {
    if count > MAX_FILES {
        Err(InstallError::Limit("files"))
    } else {
        Ok(())
    }
}

/// Checks a UTF-8 path length against `MAX_PATH_BYTES`.
pub fn check_path_len(length: usize) -> Result<(), InstallError> {
    if length == 0 || length > MAX_PATH_BYTES {
        Err(InstallError::Limit("path bytes"))
    } else {
        Ok(())
    }
}

/// Checks an in-app setup request/status file size against `MAX_REQUEST_BYTES`.
pub fn check_request_size(bytes: usize) -> Result<(), InstallError> {
    if bytes > MAX_REQUEST_BYTES {
        Err(InstallError::Limit("request bytes"))
    } else {
        Ok(())
    }
}

/// Checked addition for sizes and offsets.
pub fn checked_add(a: u64, b: u64) -> Result<u64, InstallError> {
    a.checked_add(b).ok_or(InstallError::InvalidArgument)
}

/// Checked multiplication for sizes and offsets.
pub fn checked_mul(a: u64, b: u64) -> Result<u64, InstallError> {
    a.checked_mul(b).ok_or(InstallError::InvalidArgument)
}

/// Fallible `try_reserve_exact` for variable-length buffers.
pub fn reserve_exact<T>(values: &mut Vec<T>, additional: usize) -> Result<(), InstallError> {
    values
        .try_reserve_exact(additional)
        .map_err(|_| InstallError::Allocation)
}
