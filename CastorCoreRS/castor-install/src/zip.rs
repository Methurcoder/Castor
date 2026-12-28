//! B-2 streaming ZIP extraction for `PackageZIP.extract`.
//!
//! The archive is never loaded into memory: the EOCD tail (at most 65,557
//! bytes), one central/local header at a time, and one 64 KiB copy buffer are
//! used, with `flate2`'s streaming raw-deflate reader. Entries are written only
//! inside an empty destination folder that Rust verified (and created when it
//! was absent), using `create_new` so an existing file is never overwritten.
//!
//! Safety rules:
//! - regular files and directories only; symlinks and every other type are
//!   refused before anything is written;
//! - declared sizes are budgeted (already bounded to 4 GiB total); decoding
//!   stops the moment output would exceed the declared uncompressed size;
//! - CRC-32 and the exact uncompressed size are verified for every file;
//! - permissions are the recorded lower 9 bits (when a regular-file or
//!   directory mode was recorded), defaults 0644/0755 otherwise; no setuid,
//!   setgid or sticky bits;
//! - any failure (including a panic caught at the FFI boundary) unwinds
//!   through the cleanup guard, which removes every file and directory this
//!   call created (and the destination itself if Rust created it).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use flate2::read::DeflateDecoder;
use flate2::Crc;

use crate::archive::{scan_zip, ZipEntry};
use crate::limits::KernelError;

const IO_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    File,
    Directory,
}

fn classify_entry(entry: &ZipEntry) -> Result<EntryKind, KernelError> {
    let mode = (entry.external_attrs >> 16) as u16;
    let file_type = mode & 0xF000;
    if !matches!(file_type, 0x0000 | 0x8000 | 0x4000) {
        return Err(KernelError::Invalid);
    }
    let trailing_slash = entry.name.ends_with('/');
    if trailing_slash && file_type == 0x8000 {
        return Err(KernelError::Invalid);
    }
    let directory = trailing_slash || file_type == 0x4000;
    if directory {
        if entry.compressed_size != 0 || entry.uncompressed_size != 0 || entry.crc32 != 0 {
            return Err(KernelError::Invalid);
        }
        return Ok(EntryKind::Directory);
    }
    if entry.method == 0 && entry.compressed_size != entry.uncompressed_size {
        return Err(KernelError::Invalid);
    }
    Ok(EntryKind::File)
}

fn file_mode(entry: &ZipEntry) -> u32 {
    let mode = (entry.external_attrs >> 16) as u16;
    if mode & 0xF000 == 0x8000 {
        let permissions = u32::from(mode & 0o777);
        if permissions != 0 {
            return permissions;
        }
    }
    0o644
}

fn directory_mode(entry: &ZipEntry) -> u32 {
    let mode = (entry.external_attrs >> 16) as u16;
    if mode & 0xF000 == 0x4000 {
        let permissions = u32::from(mode & 0o777);
        if permissions != 0 {
            return permissions;
        }
    }
    0o755
}

#[cfg(unix)]
pub(crate) fn set_mode(path: &Path, mode: u32) -> Result<(), KernelError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777))
        .map_err(|_| KernelError::Invalid)
}

#[cfg(not(unix))]
pub(crate) fn set_mode(path: &Path, mode: u32) -> Result<(), KernelError> {
    let _ = (path, mode);
    Ok(())
}

fn clone_path(path: &Path) -> Result<PathBuf, KernelError> {
    let mut copy = PathBuf::new();
    copy.try_reserve(path.as_os_str().len()).map_err(|_| KernelError::Allocation)?;
    copy.push(path);
    Ok(copy)
}

fn join_child(parent: &Path, segment: &str) -> Result<PathBuf, KernelError> {
    let mut path = PathBuf::new();
    path.try_reserve(parent.as_os_str().len() + 1 + segment.len())
        .map_err(|_| KernelError::Allocation)?;
    path.push(parent);
    path.push(segment);
    Ok(path)
}

/// Removes everything created so far unless disarmed on success.
struct CleanupGuard {
    base: PathBuf,
    created: Vec<PathBuf>,
    created_root: bool,
    armed: bool,
}

impl CleanupGuard {
    fn record(&mut self, path: PathBuf) -> Result<(), KernelError> {
        self.created.try_reserve(1).map_err(|_| KernelError::Allocation)?;
        self.created.push(path);
        Ok(())
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        // A deferred directory chmod may have made a directory read-only;
        // restore owner access so its children can be removed.
        #[cfg(unix)]
        for path in self.created.iter().rev() {
            if let Ok(meta) = fs::symlink_metadata(path) {
                if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
                    let _ = set_mode(path, 0o700);
                }
            }
        }
        for path in self.created.iter().rev() {
            match fs::symlink_metadata(path) {
                Ok(meta) if meta.file_type().is_dir() && !meta.file_type().is_symlink() => {
                    let _ = fs::remove_dir(path);
                }
                Ok(_) => {
                    let _ = fs::remove_file(path);
                }
                Err(_) => {}
            }
        }
        if self.created_root {
            let _ = fs::remove_dir(&self.base);
        }
    }
}

/// Ensures `path` is a real directory, creating it when absent. Existing
/// entries are never reused as a write target unless they are directories
/// this extraction created (or an explicit directory already made on an
/// earlier entry); anything else is refused.
fn ensure_directory(path: &Path, guard: &mut CleanupGuard) -> Result<(), KernelError> {
    match fs::create_dir(path) {
        Ok(()) => {
            let recorded = match clone_path(path) {
                Ok(recorded) => recorded,
                Err(error) => {
                    let _ = fs::remove_dir(path);
                    return Err(error);
                }
            };
            if let Err(error) = guard.record(recorded) {
                let _ = fs::remove_dir(path);
                return Err(error);
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(path).map_err(|_| KernelError::Invalid)?;
            if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
                Ok(())
            } else {
                Err(KernelError::Invalid)
            }
        }
        Err(_) => Err(KernelError::Invalid),
    }
}

fn read_some(reader: &mut impl Read, buffer: &mut [u8]) -> Result<usize, KernelError> {
    loop {
        match reader.read(buffer) {
            Ok(count) => return Ok(count),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(KernelError::Invalid),
        }
    }
}

struct BoundedReader<'a> {
    file: &'a mut File,
    remaining: u64,
}

impl Read for BoundedReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            return Ok(0);
        }
        let want = buffer.len().min(self.remaining as usize).min(usize::MAX);
        let count = self.file.read(&mut buffer[..want])?;
        self.remaining -= count as u64;
        Ok(count)
    }
}

fn write_stored(
    file: &mut File,
    output: &mut File,
    entry: &ZipEntry,
    buffer: &mut [u8],
) -> Result<u32, KernelError> {
    let declared = entry.uncompressed_size;
    let mut remaining = entry.compressed_size;
    let mut written: u64 = 0;
    let mut crc = Crc::new();
    while remaining > 0 {
        let want = remaining.min(buffer.len() as u64) as usize;
        let count = read_some(file, &mut buffer[..want])?;
        if count == 0 {
            return Err(KernelError::Invalid);
        }
        remaining -= count as u64;
        if written.checked_add(count as u64).map_or(true, |total| total > declared) {
            return Err(KernelError::Invalid);
        }
        output.write_all(&buffer[..count]).map_err(|_| KernelError::Invalid)?;
        crc.update(&buffer[..count]);
        written += count as u64;
    }
    if written != declared {
        return Err(KernelError::Invalid);
    }
    Ok(crc.sum())
}

fn write_deflate(
    file: &mut File,
    output: &mut File,
    entry: &ZipEntry,
    buffer: &mut [u8],
) -> Result<u32, KernelError> {
    let declared = entry.uncompressed_size;
    let mut written: u64 = 0;
    let mut crc = Crc::new();
    let mut decoder = DeflateDecoder::new(BoundedReader {
        file,
        remaining: entry.compressed_size,
    });
    loop {
        let remaining = declared - written;
        let want = if remaining >= buffer.len() as u64 {
            buffer.len()
        } else {
            remaining as usize + 1
        };
        let count = match decoder.read(&mut buffer[..want]) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(KernelError::Invalid),
        };
        if written.checked_add(count as u64).map_or(true, |total| total > declared) {
            return Err(KernelError::Invalid);
        }
        output.write_all(&buffer[..count]).map_err(|_| KernelError::Invalid)?;
        crc.update(&buffer[..count]);
        written += count as u64;
    }
    if written != declared {
        return Err(KernelError::Invalid);
    }
    Ok(crc.sum())
}

fn extract_file(
    archive: &mut File,
    entry: &ZipEntry,
    path: &Path,
    guard: &mut CleanupGuard,
    buffer: &mut [u8],
) -> Result<(), KernelError> {
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| KernelError::Invalid)?;
    let recorded = match clone_path(path) {
        Ok(recorded) => recorded,
        Err(error) => {
            drop(output);
            let _ = fs::remove_file(path);
            return Err(error);
        }
    };
    if let Err(error) = guard.record(recorded) {
        drop(output);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    archive
        .seek(SeekFrom::Start(entry.data_offset))
        .map_err(|_| KernelError::Invalid)?;
    let crc = match entry.method {
        0 => write_stored(archive, &mut output, entry, buffer)?,
        8 => write_deflate(archive, &mut output, entry, buffer)?,
        _ => return Err(KernelError::Invalid),
    };
    if crc != entry.crc32 {
        return Err(KernelError::Invalid);
    }
    output.flush().map_err(|_| KernelError::Invalid)?;
    drop(output);
    set_mode(path, file_mode(entry))?;
    Ok(())
}

fn prepare_destination(destination: &Path) -> Result<bool, KernelError> {
    match fs::symlink_metadata(destination) {
        Ok(meta) => {
            if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
                return Err(KernelError::InvalidState);
            }
            let mut entries = fs::read_dir(destination).map_err(|_| KernelError::InvalidState)?;
            if entries.next().is_some() {
                return Err(KernelError::InvalidState);
            }
            Ok(false)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match fs::create_dir(destination) {
                Ok(()) => Ok(true),
                Err(_) => Err(KernelError::InvalidState),
            }
        }
        Err(_) => Err(KernelError::InvalidState),
    }
}

/// Extracts `archive_path` into `destination`.
///
/// `destination` must be absent (Rust creates it and removes it again on
/// failure) or an empty real directory. Returns `Delegate` before touching the
/// destination when any ZIP filename is non-ASCII; `Invalid` for corrupt,
/// unsafe or CRC/size-mismatched archives (after cleaning up); `InvalidState`
/// when the destination is not an empty real directory; and `Limit` /
/// `Allocation` for Rust-side bounds. On every error the cleanup guard removes
/// all files and directories this call created.
pub fn extract_zip(archive_path: &Path, destination: &Path) -> Result<(), KernelError> {
    extract_zip_impl(archive_path, destination, &mut |_| {})
}

pub(crate) fn extract_zip_impl(
    archive_path: &Path,
    destination: &Path,
    after_entry: &mut dyn FnMut(usize),
) -> Result<(), KernelError> {
    let mut archive = File::open(archive_path).map_err(|_| KernelError::Invalid)?;
    let size = archive.metadata().map_err(|_| KernelError::Invalid)?.len();
    // scan_zip checks the archive size limit, parses and validates every
    // central/local header and all names before the destination is touched.
    let entries = scan_zip(&mut archive, size, cfg!(windows))?;
    // Classify every entry before writing: symlinks, other file types,
    // inconsistent directory payloads and stored size mismatches are refused
    // without creating a single file.
    for entry in &entries {
        classify_entry(entry)?;
    }

    let mut base = PathBuf::new();
    base.try_reserve(destination.as_os_str().len())
        .map_err(|_| KernelError::Allocation)?;
    base.push(destination);
    let created_root = prepare_destination(destination)?;
    let mut guard = CleanupGuard {
        base,
        created: Vec::new(),
        created_root,
        armed: true,
    };
    let mut capacity = entries.len();
    for entry in &entries {
        capacity = capacity.saturating_add(entry.name.bytes().filter(|&byte| byte == b'/').count() + 1);
    }
    guard
        .created
        .try_reserve_exact(capacity)
        .map_err(|_| KernelError::Allocation)?;

    let mut buffer: Vec<u8> = Vec::new();
    buffer
        .try_reserve_exact(IO_CHUNK_BYTES)
        .map_err(|_| KernelError::Allocation)?;
    buffer.resize(IO_CHUNK_BYTES, 0);
    let mut deferred_directories: Vec<(PathBuf, u32, usize)> = Vec::new();
    deferred_directories
        .try_reserve(entries.len())
        .map_err(|_| KernelError::Allocation)?;

    for (index, entry) in entries.iter().enumerate() {
        let kind = classify_entry(entry)?;
        let parent_start = clone_path(&guard.base)?;
        let segments = entry.name.split('/').filter(|segment| !segment.is_empty());
        let total_segments = segments.clone().count();
        let mut parent = parent_start;
        let mut placed = false;
        for (segment_index, segment) in segments.enumerate() {
            let is_last = segment_index + 1 == total_segments;
            let child = join_child(&parent, segment)?;
            if is_last {
                match kind {
                    EntryKind::Directory => {
                        ensure_directory(&child, &mut guard)?;
                        deferred_directories.try_reserve(1).map_err(|_| KernelError::Allocation)?;
                        deferred_directories.push((child, directory_mode(entry), total_segments));
                    }
                    EntryKind::File => {
                        extract_file(&mut archive, entry, &child, &mut guard, &mut buffer)?;
                    }
                }
                placed = true;
            } else {
                ensure_directory(&child, &mut guard)?;
                parent = child;
            }
        }
        if !placed {
            // scan_zip rejects empty names, so this is unreachable; treat it
            // as corrupt input rather than silently skipping an entry.
            return Err(KernelError::Invalid);
        }
        after_entry(index);
    }

    // Apply explicit directory permissions after all files are written,
    // deepest first, so read-only directories still allow their children to
    // be created (the same order ditto exhibits).
    deferred_directories.sort_unstable_by(|left, right| right.2.cmp(&left.2));
    for (path, mode, _) in &deferred_directories {
        set_mode(path, *mode)?;
    }
    guard.disarm();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_classification_rejects_links_and_inconsistent_directories() {
        let base = ZipEntry {
            name: "a".to_string(),
            local_offset: 0,
            data_offset: 0,
            compressed_size: 0,
            uncompressed_size: 0,
            crc32: 0,
            method: 0,
            flags: 0,
            external_attrs: 0o100644 << 16,
        };
        assert_eq!(classify_entry(&base), Ok(EntryKind::File));
        let symlink = ZipEntry { external_attrs: 0o120777 << 16, ..base.clone() };
        assert_eq!(classify_entry(&symlink), Err(KernelError::Invalid));
        let fifo = ZipEntry { external_attrs: 0o010644 << 16, ..base.clone() };
        assert_eq!(classify_entry(&fifo), Err(KernelError::Invalid));
        let trailing = ZipEntry { name: "dir/".to_string(), external_attrs: 0, ..base.clone() };
        assert_eq!(classify_entry(&trailing), Ok(EntryKind::Directory));
        let trailing_regular = ZipEntry { name: "dir/".to_string(), ..base.clone() };
        assert_eq!(classify_entry(&trailing_regular), Err(KernelError::Invalid));
        let trailing_with_data = ZipEntry { name: "dir/".to_string(), uncompressed_size: 1, ..base.clone() };
        assert_eq!(classify_entry(&trailing_with_data), Err(KernelError::Invalid));
        let directory_without_slash = ZipEntry { external_attrs: 0o040755 << 16, ..base.clone() };
        assert_eq!(classify_entry(&directory_without_slash), Ok(EntryKind::Directory));
        let stored_mismatch = ZipEntry {
            compressed_size: 2,
            uncompressed_size: 3,
            external_attrs: 0o100644 << 16,
            ..base.clone()
        };
        assert_eq!(classify_entry(&stored_mismatch), Err(KernelError::Invalid));
        assert_eq!(file_mode(&base), 0o644);
        assert_eq!(file_mode(&ZipEntry { external_attrs: 0o100750 << 16, ..base.clone() }), 0o750);
        assert_eq!(file_mode(&ZipEntry { external_attrs: 0o104755 << 16, ..base.clone() }), 0o755);
        assert_eq!(file_mode(&ZipEntry { external_attrs: 0o600 << 16, ..base.clone() }), 0o644);
        assert_eq!(file_mode(&ZipEntry { external_attrs: 0, ..base.clone() }), 0o644);
        assert_eq!(directory_mode(&ZipEntry { external_attrs: 0o040700 << 16, ..base.clone() }), 0o700);
        assert_eq!(directory_mode(&ZipEntry { external_attrs: 0o040000 << 16, ..base.clone() }), 0o755);
        assert_eq!(directory_mode(&ZipEntry { external_attrs: 0, ..base }), 0o755);
    }
}
