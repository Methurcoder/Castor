//! Strict ZIP central-directory validation shared by `PackageZIP.validate`
//! (B-1) and streaming extraction (B-2).
//!
//! The rules match `PackageZIP.validate` at Swift `14d2755`: EOCD placement
//! and comment length, one disk, non-Zip64 sizes, stored/deflate only,
//! unencrypted, local header agreement and bounds, safe relative names,
//! case-insensitive duplicate rejection, symlink rejection, the 4 GiB declared
//! total and the platform/component allowlists. Names containing any byte
//! >= 0x80 make the whole archive `Delegate`: the Swift side handles it so
//! Unicode case folding and canonical equivalence stay Swift's.

use std::collections::HashSet;
use std::io::{Cursor, Read, Seek, SeekFrom};

use crate::limits::{check_archive_size, check_entries, KernelError, MAX_EXPANDED_BYTES};

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;
/// Largest EOCD record plus its maximum comment length (22 + 65,535).
const MAX_TAIL_BYTES: u64 = 65_557;

/// One validated central-directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    pub name: String,
    pub local_offset: u64,
    pub data_offset: u64,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub crc32: u32,
    pub method: u16,
    pub flags: u16,
    pub external_attrs: u32,
}

/// Platforms whose package rules are known to `PackageZIP.validate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipPlatform {
    MacOsArm64,
    MacOsX86_64,
    WindowsX86_64,
}

impl ZipPlatform {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "macos_arm64" => Some(Self::MacOsArm64),
            "macos_x86_64" => Some(Self::MacOsX86_64),
            "windows_x86_64" => Some(Self::WindowsX86_64),
            _ => None,
        }
    }

    pub fn is_macos(self) -> bool {
        !matches!(self, Self::WindowsX86_64)
    }
}

/// Optional helper component (`DesktopHelperComponent`); `None` in the outer
/// `Option` means the Castor app itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperComponent {
    NeuralTts,
    Feelings,
    SeeThrough,
    Depth,
}

impl HelperComponent {
    /// C ABI code: 0 = app, 1 = NeuralTTS, 2 = Feelings, 3 = SeeThrough,
    /// 4 = Depth. Returns `None` for an unknown code.
    pub fn from_code(code: u32) -> Option<Option<Self>> {
        match code {
            0 => Some(None),
            1 => Some(Some(Self::NeuralTts)),
            2 => Some(Some(Self::Feelings)),
            3 => Some(Some(Self::SeeThrough)),
            4 => Some(Some(Self::Depth)),
            _ => None,
        }
    }

    pub fn stem(self) -> &'static str {
        match self {
            Self::NeuralTts => "CastorNeuralTTS",
            Self::Feelings => "CastorFeelings",
            Self::SeeThrough => "CastorSeeThrough",
            Self::Depth => "CastorDepth",
        }
    }
}

fn le16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_at<R: Read + Seek>(reader: &mut R, offset: u64, buffer: &mut [u8]) -> Result<(), KernelError> {
    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|_| KernelError::Invalid)?;
    reader.read_exact(buffer).map_err(|_| KernelError::Invalid)
}

fn invalid_segments(name: &[u8]) -> bool {
    let trimmed = if name.ends_with(b"/") {
        &name[..name.len() - 1]
    } else {
        name
    };
    trimmed
        .split(|&byte| byte == b'/')
        .any(|segment| segment.is_empty() || segment == b"." || segment == b"..")
}

fn is_windows_reserved(segment: &[u8]) -> bool {
    let stem = segment
        .split(|&byte| byte == b'.')
        .find(|piece| !piece.is_empty())
        .unwrap_or(b"");
    if stem.len() > 4 {
        return false;
    }
    let mut upper = [0u8; 4];
    for (slot, &byte) in upper.iter_mut().zip(stem.iter()) {
        *slot = byte.to_ascii_uppercase();
    }
    let upper = &upper[..stem.len()];
    if matches!(upper, b"CON" | b"PRN" | b"AUX" | b"NUL") {
        return true;
    }
    upper.len() == 4
        && (upper.starts_with(b"COM") || upper.starts_with(b"LPT"))
        && matches!(upper[3], b'1'..=b'9')
}

fn windows_name_allowed(name: &[u8]) -> bool {
    for segment in name.split(|&byte| byte == b'/').filter(|piece| !piece.is_empty()) {
        if is_windows_reserved(segment)
            || segment.ends_with(b".")
            || segment.ends_with(b" ")
            || segment
                .iter()
                .any(|byte| matches!(byte, b'<' | b'>' | b'"' | b'|' | b'?' | b'*'))
        {
            return false;
        }
    }
    true
}

fn validate_name_bytes(name: &[u8], enforce_windows: bool) -> Result<(), KernelError> {
    if name.is_empty()
        || name.starts_with(b"/")
        || name.contains(&b'\\')
        || name.contains(&b':')
        || name.iter().any(|&byte| byte < 32)
        || invalid_segments(name)
        || (enforce_windows && !windows_name_allowed(name))
    {
        return Err(KernelError::Invalid);
    }
    Ok(())
}

/// Scans and validates the EOCD, central directory and local headers.
///
/// Returns `KernelError::Delegate` as soon as any central or local filename
/// contains a byte outside ASCII so the Swift side validates the whole archive
/// with its own Unicode rules.
pub fn scan_zip<R: Read + Seek>(
    reader: &mut R,
    size: u64,
    enforce_windows_names: bool,
) -> Result<Vec<ZipEntry>, KernelError> {
    check_archive_size(size)?;
    if size < 22 {
        return Err(KernelError::Invalid);
    }
    let tail_length = size.min(MAX_TAIL_BYTES) as usize;
    let tail_start = size - tail_length as u64;
    let mut tail: Vec<u8> = Vec::new();
    tail.try_reserve_exact(tail_length).map_err(|_| KernelError::Allocation)?;
    tail.resize(tail_length, 0);
    read_at(reader, tail_start, &mut tail)?;

    let mut eocd_index = None;
    for index in (0..=tail_length - 22).rev() {
        if le32(&tail, index) == EOCD_SIGNATURE {
            eocd_index = Some(index);
            break;
        }
    }
    let index = eocd_index.ok_or(KernelError::Invalid)?;
    let eocd_offset = tail_start + index as u64;
    if le16(&tail, index + 4) != 0 || le16(&tail, index + 6) != 0 {
        return Err(KernelError::Invalid);
    }
    let entries_here = le16(&tail, index + 8);
    let total_entries = le16(&tail, index + 10);
    if entries_here != total_entries || total_entries == 0 || total_entries >= 65_535 {
        return Err(KernelError::Invalid);
    }
    let comment_length = le16(&tail, index + 20) as u64;
    if eocd_offset + 22 + comment_length != size {
        return Err(KernelError::Invalid);
    }
    let central_size = u64::from(le32(&tail, index + 12));
    let central_offset = u64::from(le32(&tail, index + 16));
    if central_offset.checked_add(central_size) != Some(eocd_offset) {
        return Err(KernelError::Invalid);
    }
    let total = total_entries as usize;
    check_entries(total)?;

    let mut entries: Vec<ZipEntry> = Vec::new();
    entries.try_reserve_exact(total).map_err(|_| KernelError::Allocation)?;
    let mut names: HashSet<String> = HashSet::new();
    names.try_reserve(total).map_err(|_| KernelError::Allocation)?;

    let mut raw_name: Vec<u8> = Vec::new();
    let mut local_name: Vec<u8> = Vec::new();
    let mut cursor = central_offset;
    let mut expanded: u64 = 0;

    for _ in 0..total {
        let header_end = cursor.checked_add(46).ok_or(KernelError::Invalid)?;
        if header_end > eocd_offset {
            return Err(KernelError::Invalid);
        }
        let mut header = [0u8; 46];
        read_at(reader, cursor, &mut header)?;
        if le32(&header, 0) != CENTRAL_SIGNATURE {
            return Err(KernelError::Invalid);
        }
        let flags = le16(&header, 8);
        let method = le16(&header, 10);
        let compressed = u32::from(le32(&header, 20));
        let uncompressed = u32::from(le32(&header, 24));
        let name_length = usize::from(le16(&header, 28));
        let extra_length = usize::from(le16(&header, 30));
        let comment_length = usize::from(le16(&header, 32));
        let external_attrs = le32(&header, 38);
        let local_offset = u64::from(le32(&header, 42));

        if flags & 1 != 0
            || !(method == 0 || method == 8)
            || compressed == u32::MAX
            || uncompressed == u32::MAX
        {
            return Err(KernelError::Invalid);
        }
        let entry_bytes = 46u64
            .checked_add(name_length as u64)
            .and_then(|value| value.checked_add(extra_length as u64))
            .and_then(|value| value.checked_add(comment_length as u64))
            .ok_or(KernelError::Invalid)?;
        let next_cursor = cursor.checked_add(entry_bytes).ok_or(KernelError::Invalid)?;
        if next_cursor > eocd_offset {
            return Err(KernelError::Invalid);
        }
        if local_offset.checked_add(30).map_or(true, |end| end >= central_offset) {
            return Err(KernelError::Invalid);
        }
        let mut local_header = [0u8; 30];
        read_at(reader, local_offset, &mut local_header)?;
        if le32(&local_header, 0) != LOCAL_SIGNATURE
            || le16(&local_header, 6) != flags
            || le16(&local_header, 8) != method
        {
            return Err(KernelError::Invalid);
        }

        raw_name.clear();
        raw_name
            .try_reserve_exact(name_length)
            .map_err(|_| KernelError::Allocation)?;
        raw_name.resize(name_length, 0);
        read_at(reader, cursor + 46, &mut raw_name)?;
        if raw_name.iter().any(|&byte| byte >= 0x80) {
            return Err(KernelError::Delegate);
        }
        validate_name_bytes(&raw_name, enforce_windows_names)?;
        if (external_attrs >> 16) & 0xF000 == 0xA000 {
            return Err(KernelError::Invalid);
        }

        let mut key = String::new();
        key.try_reserve_exact(raw_name.len()).map_err(|_| KernelError::Allocation)?;
        for &byte in &raw_name {
            key.push(byte.to_ascii_lowercase() as char);
        }
        names.try_reserve(1).map_err(|_| KernelError::Allocation)?;
        if !names.insert(key) {
            return Err(KernelError::Invalid);
        }

        let local_name_length = usize::from(le16(&local_header, 26));
        let local_extra_length = usize::from(le16(&local_header, 28));
        let data_offset = local_offset
            .checked_add(30)
            .and_then(|value| value.checked_add(local_name_length as u64))
            .and_then(|value| value.checked_add(local_extra_length as u64))
            .ok_or(KernelError::Invalid)?;
        let data_end = data_offset
            .checked_add(u64::from(compressed))
            .ok_or(KernelError::Invalid)?;
        if data_end > central_offset {
            return Err(KernelError::Invalid);
        }
        local_name.clear();
        local_name
            .try_reserve_exact(local_name_length)
            .map_err(|_| KernelError::Allocation)?;
        local_name.resize(local_name_length, 0);
        read_at(reader, local_offset + 30, &mut local_name)?;
        if local_name.iter().any(|&byte| byte >= 0x80) {
            return Err(KernelError::Delegate);
        }
        if local_name != raw_name {
            return Err(KernelError::Invalid);
        }

        let mut name = String::new();
        name.try_reserve_exact(raw_name.len()).map_err(|_| KernelError::Allocation)?;
        name.push_str(core::str::from_utf8(&raw_name).map_err(|_| KernelError::Invalid)?);
        expanded = expanded
            .checked_add(u64::from(uncompressed))
            .ok_or(KernelError::Invalid)?;
        if expanded > MAX_EXPANDED_BYTES {
            return Err(KernelError::Invalid);
        }
        entries.push(ZipEntry {
            name,
            local_offset,
            data_offset,
            compressed_size: u64::from(compressed),
            uncompressed_size: u64::from(uncompressed),
            crc32: le32(&header, 16),
            method,
            flags,
            external_attrs,
        });
        cursor = next_cursor;
    }
    if cursor != eocd_offset {
        return Err(KernelError::Invalid);
    }
    Ok(entries)
}

fn lowercase_ends_with(name: &str, suffix: &str) -> bool {
    name.len() >= suffix.len()
        && name.as_bytes()[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

fn starts_with_stem_and_tail(name: &str, stem: &str, tail: &str) -> bool {
    match name.strip_prefix(stem) {
        Some(rest) => rest.starts_with(tail),
        None => false,
    }
}

fn windows_app_entry(name: &str) -> bool {
    let mut parts = name.split('/');
    let first = parts.next().unwrap_or("");
    let second = parts.next();
    let third = parts.next();
    match (second, third) {
        (None, _) => {
            matches!(
                first,
                "CastorPet.exe"
                    | "CastorSetup.exe"
                    | "Castor.ico"
                    | "LICENSE"
                    | "THIRD_PARTY_NOTICES.md"
                    | "Start-Castor.cmd"
                    | "Start-Castor.ps1"
            ) || lowercase_ends_with(first, ".dll")
        }
        (Some(second), None) => {
            if second.is_empty() {
                return matches!(first, "UI" | "SetupUI" | "models" | "licenses");
            }
            if first == "licenses" {
                return lowercase_ends_with(second, ".txt");
            }
            match first {
                "UI" => matches!(second, "index.html" | "app.css" | "app.js"),
                "SetupUI" => matches!(second, "index.html" | "setup.css" | "setup.js"),
                "models" => matches!(
                    second,
                    "AnimeFaceFeatures.onnx"
                        | "AnimeFaceBoxHead.onnx"
                        | "AnimeFaceLandmarks.onnx"
                        | "AnimeSegmentation.onnx"
                ),
                _ => false,
            }
        }
        _ => false,
    }
}

/// Platform/component allowlist from `PackageZIP.validate`.
pub fn allowed_entry(
    name: &str,
    platform: ZipPlatform,
    component: Option<HelperComponent>,
) -> bool {
    let mac = platform.is_macos();
    let notice = name == "LICENSE" || name == "THIRD_PARTY_NOTICES.md";
    let license = name.starts_with("licenses/") && (name.ends_with(".txt") || name == "licenses/");
    match component {
        Some(HelperComponent::Feelings) => {
            let model = if mac {
                name.starts_with("CastorFeelings.mlmodelc/")
            } else {
                name == "CastorFeelings.onnx"
            };
            model
                || matches!(name, "feelings.json" | "tokenizer.json" | "LICENSE" | "THIRD_PARTY_NOTICES.md")
                || license
        }
        Some(HelperComponent::SeeThrough) => {
            const MODELS: [&str; 3] = ["PartsBody", "PartsHead", "PartsRefiner"];
            let model = if mac {
                MODELS
                    .iter()
                    .any(|model| starts_with_stem_and_tail(name, model, ".mlmodelc/"))
            } else {
                MODELS
                    .iter()
                    .any(|model| starts_with_stem_and_tail(name, model, ".onnx") && name.len() == model.len() + 5)
            };
            model
                || matches!(name, "parts.json" | "LICENSE" | "THIRD_PARTY_NOTICES.md")
                || license
        }
        Some(HelperComponent::Depth) => {
            let model = if mac {
                name.starts_with("PartsDepth.mlmodelc/")
            } else {
                name == "PartsDepth.onnx"
            };
            model
                || matches!(name, "depth.json" | "LICENSE" | "THIRD_PARTY_NOTICES.md")
                || license
        }
        Some(component) => {
            if mac {
                starts_with_stem_and_tail(name, component.stem(), ".app/") || notice
            } else {
                let mut executable = [0u8; 32];
                let stem = component.stem().as_bytes();
                executable[..stem.len()].copy_from_slice(stem);
                executable[stem.len()..stem.len() + 4].copy_from_slice(b".exe");
                let executable = &executable[..stem.len() + 4];
                name.as_bytes() == executable
                    || name.starts_with("_internal/")
                    || name.starts_with("licenses/")
                    || notice
            }
        }
        None => {
            if mac {
                name.starts_with("Castor.app/") || notice
            } else {
                windows_app_entry(name)
            }
        }
    }
}

fn validate_allowed(
    entries: &[ZipEntry],
    platform: ZipPlatform,
    component: Option<HelperComponent>,
) -> Result<(), KernelError> {
    for entry in entries {
        if !allowed_entry(&entry.name, platform, component) {
            return Err(KernelError::Invalid);
        }
    }
    Ok(())
}

/// B-1 `PackageZIP.validate` kernel: scans one in-memory archive and checks the
/// platform/component payload allowlist.
pub fn validate_zip(
    data: &[u8],
    platform: &str,
    component_code: u32,
) -> Result<(), KernelError> {
    let platform = ZipPlatform::parse(platform).ok_or(KernelError::Invalid)?;
    let component = HelperComponent::from_code(component_code).ok_or(KernelError::InvalidArgument)?;
    let mut cursor = Cursor::new(data);
    let entries = scan_zip(
        &mut cursor,
        data.len() as u64,
        matches!(platform, ZipPlatform::WindowsX86_64),
    )?;
    validate_allowed(&entries, platform, component)
}

/// Same validation as `validate_zip` but reads headers from the archive file
/// without mapping or loading the whole ZIP into memory. Used by the install
/// flow after a download completes.
pub fn validate_zip_file(
    archive: &std::path::Path,
    platform: &str,
    component_code: u32,
) -> Result<(), KernelError> {
    let platform = ZipPlatform::parse(platform).ok_or(KernelError::Invalid)?;
    let component = HelperComponent::from_code(component_code).ok_or(KernelError::InvalidArgument)?;
    let mut file = std::fs::File::open(archive).map_err(|_| KernelError::Invalid)?;
    let size = file.metadata().map_err(|_| KernelError::Invalid)?.len();
    let entries = scan_zip(
        &mut file,
        size,
        matches!(platform, ZipPlatform::WindowsX86_64),
    )?;
    validate_allowed(&entries, platform, component)
}
