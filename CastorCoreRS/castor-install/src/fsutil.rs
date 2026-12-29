//! Small filesystem helpers shared by the phase 5 install kernels.
//!
//! These mirror the Foundation calls used by the Swift installer while keeping
//! every allocation fallible and every temporary file inside the destination
//! folder (so the final replacement is a single rename).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::limits::KernelError;

/// True when `path` exists as a symlink itself (dangling links included).
pub fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

/// True when `path` exists (following symlinks, like `FileManager.fileExists`).
pub fn exists(path: &Path) -> bool {
    fs::metadata(path).is_ok()
}

/// Generates an uppercase RFC 4122 version 4 UUID string. Uses `/dev/urandom`
/// when available and falls back to time/process/address entropy otherwise.
pub fn random_uuid() -> Result<String, KernelError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut bytes = [0u8; 16];
    #[allow(unused_mut)]
    let mut filled = false;
    #[cfg(unix)]
    {
        if let Ok(mut file) = File::open("/dev/urandom") {
            if file.read_exact(&mut bytes).is_ok() {
                filled = true;
            }
        }
    }
    if !filled {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        for (index, slot) in bytes.iter_mut().enumerate() {
            let value = nanos
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ count.wrapping_mul(0xBF58_476D_1CE4_E5B9)
                ^ (index as u64).wrapping_mul(0x94D0_49BB_1331_11EB);
            *slot = (value >> ((index % 8) * 8)) as u8;
        }
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = |slice: &[u8]| -> String {
        let mut text = String::with_capacity(slice.len() * 2);
        text.reserve_exact(slice.len() * 2);
        for &byte in slice {
            const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
            text.push(DIGITS[(byte >> 4) as usize] as char);
            text.push(DIGITS[(byte & 0x0f) as usize] as char);
        }
        text
    };
    let mut out = String::new();
    out.reserve_exact(36);
    out.push_str(&hex(&bytes[0..4]));
    out.push('-');
    out.push_str(&hex(&bytes[4..6]));
    out.push('-');
    out.push_str(&hex(&bytes[6..8]));
    out.push('-');
    out.push_str(&hex(&bytes[8..10]));
    out.push('-');
    out.push_str(&hex(&bytes[10..16]));
    Ok(out)
}

/// Matches Foundation `UUID(uuidString:)` for the canonical 8-4-4-4-12 form.
pub fn is_uuid_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, &byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Canonical uppercase form used by `UUID.uuidString`.
pub fn uppercase_uuid(text: &str) -> Option<String> {
    if !is_uuid_text(text) {
        return None;
    }
    Some(text.to_ascii_uppercase())
}

/// Removes one path recursively; symlinks are removed as links (their target
/// is never followed). Directories first become writable so read-only trees
/// can be cleaned up. Errors are ignored.
pub fn remove_tree_best_effort(path: &Path) {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(_) => return,
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        let _ = fs::remove_file(path);
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let child = entry.path();
            remove_tree_best_effort(&child);
        }
    }
    let _ = fs::remove_dir(path);
}

/// Removes one existing path (file, symlink or directory). Propagates errors
/// like Foundation `removeItem`; symlinks are never followed.
pub fn remove_path(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        fs::remove_file(path)
    } else {
        // Make directories writable first so read-only payload entries can be
        // removed (Foundation's removeItem succeeds for trees it wrote).
        make_tree_writable(path);
        fs::remove_dir_all(path)
    }
}

fn make_tree_writable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::symlink_metadata(path) {
            if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
                if let Ok(entries) = fs::read_dir(path) {
                    for entry in entries.flatten() {
                        make_tree_writable(&entry.path());
                    }
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Flushes one file or directory entry (best effort, like `castor_flush_path`).
pub fn flush_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        // File::open is read-only and sync_all is refused on Windows; open
        // with write access (without creating or truncating) for files, and
        // treat directories like the old C helper.
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_dir() => true,
            Ok(_) => OpenOptions::new()
                .write(true)
                .open(path)
                .and_then(|file| file.sync_all())
                .is_ok(),
            Err(_) => false,
        }
    }
    #[cfg(not(windows))]
    {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(_) => return false,
        };
        file.sync_all().is_ok()
    }
}

/// Flushes every regular file under `folder`, then the folder itself. Symlinks
/// are skipped and errors ignored (best effort).
pub fn flush_tree(folder: &Path) {
    fn visit(path: &Path) {
        if let Ok(meta) = fs::symlink_metadata(path) {
            if meta.file_type().is_symlink() {
                return;
            }
            if meta.file_type().is_dir() {
                if let Ok(entries) = fs::read_dir(path) {
                    for entry in entries.flatten() {
                        visit(&entry.path());
                    }
                }
            } else if meta.file_type().is_file() {
                let _ = flush_path(path);
            }
        }
    }
    visit(folder);
    let _ = flush_path(folder);
}

/// Flushes the directory containing `path`, best effort.
pub fn flush_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = flush_path(parent);
    }
}

/// Result of a durable replacement failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurableError {
    Write,
    Replace,
    Allocation,
}

/// Writes `data` to a temporary sibling `.tmp-<uuid>`, flushes it, renames it
/// over `target` in one step and flushes the parent directory. Matches
/// `DesktopInstaller.durableWrite`: staging write failures are `Write`, a
/// failed replace is `Replace` (the temporary file is removed).
pub fn durable_write(data: &[u8], target: &Path) -> Result<(), DurableError> {
    let parent = target.parent().ok_or(DurableError::Write)?;
    let temp_name = format!(".tmp-{}", random_uuid().map_err(|_| DurableError::Allocation)?);
    let staging = parent.join(temp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)
        .map_err(|_| DurableError::Write)?;
    if file.write_all(data).is_err() || file.sync_all().is_err() {
        drop(file);
        let _ = fs::remove_file(&staging);
        return Err(DurableError::Write);
    }
    drop(file);
    if replace_file_atomic(&staging, target).is_err() {
        let _ = fs::remove_file(&staging);
        return Err(DurableError::Replace);
    }
    flush_parent(target);
    Ok(())
}

/// Best-effort recording of a temporary file left behind by a killed writer
/// (the same `.tmp-` names `removeStaleWork` removes).
pub fn write_new_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

#[cfg(not(windows))]
pub fn replace_file_atomic(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(windows)]
pub fn replace_file_atomic(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    let result = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[allow(dead_code)]
#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777))
}

#[allow(dead_code)]
#[cfg(not(unix))]
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    let _ = (path, mode);
    Ok(())
}

/// Reads a small file, returning `None` when missing or too large.
pub fn read_limited(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let mut data = Vec::new();
    data.try_reserve_exact(meta.len() as usize).ok()?;
    let mut file = File::open(path).ok()?;
    file.read_to_end(&mut data).ok()?;
    Some(data)
}

/// Joins path segments with fallible allocation (used for caller-derived
/// names).
#[allow(dead_code)]
pub fn join_checked(base: &Path, name: &str) -> Result<PathBuf, KernelError> {
    let capacity = base.as_os_str().len() + 1 + name.len();
    let mut path = PathBuf::new();
    path.try_reserve(capacity).map_err(|_| KernelError::Allocation)?;
    path.push(base);
    path.push(name);
    Ok(path)
}
