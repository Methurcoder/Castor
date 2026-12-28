//! SHA-256 for packages, matching `PackageIntegrity.sha256` in Swift.
//!
//! File hashing streams through a fixed 64 KiB buffer instead of loading the
//! archive into memory. Data hashing accepts one already-in-memory buffer (the
//! caller already holds it) up to the 2 GiB download limit.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::limits::{check_archive_size, KernelError};

const CHUNK_BYTES: usize = 64 * 1024;
const HEX: &[u8; 16] = b"0123456789abcdef";

fn hex_digest(digest: &[u8]) -> Result<String, KernelError> {
    let length = digest.len().checked_mul(2).ok_or(KernelError::Allocation)?;
    let mut text = String::new();
    text.try_reserve_exact(length).map_err(|_| KernelError::Allocation)?;
    for &byte in digest {
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(text)
}

/// Lowercase hexadecimal SHA-256 of one in-memory byte buffer.
pub fn sha256_hex_bytes(data: &[u8]) -> Result<String, KernelError> {
    check_archive_size(data.len() as u64)?;
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_digest(&hasher.finalize())
}

/// Lowercase hexadecimal SHA-256 of one file, streamed in 64 KiB chunks.
/// I/O failures map to `Invalid` so Swift reopens the file and throws its own
/// error without counting a Rust fallback.
pub fn sha256_hex_file(path: &Path) -> Result<String, KernelError> {
    let mut file = File::open(path).map_err(|_| KernelError::Invalid)?;
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(CHUNK_BYTES)
        .map_err(|_| KernelError::Allocation)?;
    buffer.resize(CHUNK_BYTES, 0);
    let mut hasher = Sha256::new();
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => hasher.update(&buffer[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(KernelError::Invalid),
        }
    }
    hex_digest(&hasher.finalize())
}
