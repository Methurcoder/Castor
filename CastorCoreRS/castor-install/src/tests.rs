//! Unit tests for shared install limits and the Swift-held lock proof.

use crate::limits::*;
use crate::lock::InstallLockHeld;

#[test]
fn install_limits_accept_the_boundaries_and_reject_one_more() {
    assert_eq!(MAX_ARCHIVE_BYTES, 2 * 1024 * 1024 * 1024);
    assert_eq!(MAX_EXPANDED_BYTES, 4 * 1024 * 1024 * 1024);
    assert_eq!(MAX_ENTRIES, 65_534);
    assert_eq!(MAX_FILES, 20_000);
    assert_eq!(MAX_PATH_BYTES, 1_024);
    assert_eq!(MAX_REQUEST_BYTES, 8_192);
    assert_eq!(REQUEST_LIFETIME_SECONDS, 60);

    assert_eq!(check_archive_size(0), Ok(()));
    assert_eq!(check_archive_size(MAX_ARCHIVE_BYTES), Ok(()));
    assert_eq!(check_archive_size(MAX_ARCHIVE_BYTES + 1), Err(InstallError::Limit("archive bytes")));
    assert_eq!(check_expanded_size(MAX_EXPANDED_BYTES), Ok(()));
    assert_eq!(check_expanded_size(MAX_EXPANDED_BYTES + 1), Err(InstallError::Limit("expanded bytes")));
    assert_eq!(check_entries(MAX_ENTRIES), Ok(()));
    assert_eq!(check_entries(MAX_ENTRIES + 1), Err(InstallError::Limit("zip entries")));
    assert_eq!(check_files(MAX_FILES), Ok(()));
    assert_eq!(check_files(MAX_FILES + 1), Err(InstallError::Limit("files")));
    assert_eq!(check_path_len(0), Err(InstallError::Limit("path bytes")));
    assert_eq!(check_path_len(1), Ok(()));
    assert_eq!(check_path_len(MAX_PATH_BYTES), Ok(()));
    assert_eq!(check_path_len(MAX_PATH_BYTES + 1), Err(InstallError::Limit("path bytes")));
    assert_eq!(check_request_size(MAX_REQUEST_BYTES), Ok(()));
    assert_eq!(check_request_size(MAX_REQUEST_BYTES + 1), Err(InstallError::Limit("request bytes")));
}

#[test]
fn checked_arithmetic_and_lock_flag_are_strict() {
    assert_eq!(checked_add(1, 2), Ok(3));
    assert_eq!(checked_add(u64::MAX, 1), Err(InstallError::InvalidArgument));
    assert_eq!(checked_mul(3, 4), Ok(12));
    assert_eq!(checked_mul(u64::MAX, 2), Err(InstallError::InvalidArgument));
    let mut values: Vec<u8> = Vec::new();
    assert_eq!(reserve_exact(&mut values, 8), Ok(()));
    assert!(values.capacity() >= 8);

    assert_eq!(InstallLockHeld::from_swift_flag(1), Ok(InstallLockHeld::from_swift_flag(1).unwrap()));
    assert_eq!(InstallLockHeld::from_swift_flag(0), Err(InstallError::InvalidState));
    assert_eq!(InstallLockHeld::from_swift_flag(2), Err(InstallError::InvalidState));
}
