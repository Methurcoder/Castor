//! B-1 package verification kernels: manifest package selection, GitHub
//! Release and pinned Hugging Face URL checks.
//!
//! Swift sends a compact little-endian `CPKG` v1 request containing exactly
//! the fields `DesktopDownloadManifest.package(platform:release:component:)`
//! reads. All checks mirror the Swift guards in the same order, including
//! exact `https`/host spelling, nil user/password/port/query/fragment, the
//! percent-decoded path comparison `URL.path` performs, the pinned Hugging
//! Face repository/revision/folder, the 40-hex revision, `validVersion`, the
//! 64-lowercase-hex SHA-256, 0 < bytes < 2 GiB, and a unique Release asset
//! with the exact size.

use crate::archive::HelperComponent;
use crate::limits::{
    KernelError, MAX_PACKAGE_REQUEST_BYTES, MAX_RELEASE_ASSETS,
};
use crate::version::valid_version;

/// Request magic and version for `castor_install_package_check`.
pub const REQUEST_MAGIC: &[u8; 4] = b"CPKG";
pub const REQUEST_VERSION: u32 = 1;
pub const FLAG_PACKAGE_PRESENT: u8 = 0x01;
pub const FLAG_URL_PRESENT: u8 = 0x02;
pub const FLAG_DRAFT: u8 = 0x04;
pub const FLAG_PRERELEASE: u8 = 0x08;
const FLAGS_KNOWN: u8 = 0x0f;

const HOSTED_PREFIX: &[u8] = b"/Takenoko12345678/i-See-through/resolve/";
const HOSTED_FOLDER: &[u8] = b"castor";
const GITHUB_PREFIX: &str = "/Methurcoder/Castor/releases/download/";
const MAX_PACKAGE_BYTES_EXCLUSIVE: i64 = 2_147_483_648;

struct RequestReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> RequestReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], KernelError> {
        let end = self.position.checked_add(length).ok_or(KernelError::InvalidArgument)?;
        if end > self.data.len() {
            return Err(KernelError::InvalidArgument);
        }
        let slice = &self.data[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, KernelError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, KernelError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, KernelError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, KernelError> {
        let bytes = self.take(8)?;
        let mut array = [0u8; 8];
        array.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(array))
    }

    fn i64(&mut self) -> Result<i64, KernelError> {
        Ok(self.u64()? as i64)
    }

    fn string(&mut self) -> Result<&'a str, KernelError> {
        let length = self.u64()?;
        let length = usize::try_from(length).map_err(|_| KernelError::InvalidArgument)?;
        let bytes = self.take(length)?;
        core::str::from_utf8(bytes).map_err(|_| KernelError::InvalidArgument)
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Mirrors Foundation `URL.path` percent-decoding: valid `%HH` escapes decode
/// to one byte; a malformed escape keeps its literal `%` and continues.
fn percent_decode(raw: &[u8]) -> Result<Vec<u8>, KernelError> {
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(raw.len()).map_err(|_| KernelError::Allocation)?;
    let mut index = 0usize;
    while index < raw.len() {
        let byte = raw[index];
        if byte == b'%' && index + 2 < raw.len() {
            if let (Some(high), Some(low)) = (hex_value(raw[index + 1]), hex_value(raw[index + 2])) {
                out.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        out.push(byte);
        index += 1;
    }
    Ok(out)
}

/// Returns the percent-decoded `URL.path` when `url` is `https://<host>/...`
/// with no user, password, port, query or fragment, mirroring the Foundation
/// checks used by `releaseURL` and `hostedURL`.
fn url_path(url: &str, host: &str) -> Result<Option<Vec<u8>>, KernelError> {
    let bytes = url.as_bytes();
    let colon = match bytes.iter().position(|&byte| byte == b':') {
        Some(index) => index,
        None => return Ok(None),
    };
    if &bytes[..colon] != b"https" {
        return Ok(None);
    }
    let after_scheme = &bytes[colon + 1..];
    if !after_scheme.starts_with(b"//") {
        return Ok(None);
    }
    let after_authority_marker = &after_scheme[2..];
    let authority_end = after_authority_marker
        .iter()
        .position(|&byte| byte == b'/' || byte == b'?' || byte == b'#')
        .unwrap_or(after_authority_marker.len());
    let authority = &after_authority_marker[..authority_end];
    let rest = &after_authority_marker[authority_end..];
    if authority.contains(&b'@') || authority.contains(&b'\\') {
        return Ok(None);
    }
    let decoded_authority = percent_decode(authority)?;
    let host_bytes = host.as_bytes();
    let host_matches = decoded_authority == host_bytes
        || (decoded_authority.len() == host_bytes.len() + 1
            && decoded_authority.starts_with(host_bytes)
            && decoded_authority[host_bytes.len()] == b':');
    if !host_matches {
        return Ok(None);
    }
    // A literal '?' or '#' starts URL.query / URL.fragment (even when empty),
    // and both must be nil. A backslash is not part of any accepted path.
    if rest.iter().any(|&byte| byte == b'?' || byte == b'#' || byte == b'\\') {
        return Ok(None);
    }
    if !rest.starts_with(b"/") {
        return Ok(None);
    }
    Ok(Some(percent_decode(rest)?))
}

pub(crate) fn release_url_matches(url: &str, tag: &str, asset: &str) -> Result<bool, KernelError> {
    let length = GITHUB_PREFIX
        .len()
        .checked_add(tag.len())
        .and_then(|value| value.checked_add(1))
        .and_then(|value| value.checked_add(asset.len()))
        .ok_or(KernelError::Allocation)?;
    let mut expected: Vec<u8> = Vec::new();
    expected.try_reserve_exact(length).map_err(|_| KernelError::Allocation)?;
    expected.extend_from_slice(GITHUB_PREFIX.as_bytes());
    expected.extend_from_slice(tag.as_bytes());
    expected.push(b'/');
    expected.extend_from_slice(asset.as_bytes());
    match url_path(url, "github.com")? {
        Some(path) => Ok(path == expected),
        None => Ok(false),
    }
}

fn hosted_url_matches(url: &str, asset: &str) -> Result<bool, KernelError> {
    let path = match url_path(url, "huggingface.co")? {
        Some(path) => path,
        None => return Ok(false),
    };
    if !path.starts_with(HOSTED_PREFIX) {
        return Ok(false);
    }
    let rest = &path[HOSTED_PREFIX.len()..];
    let mut segments = rest.split(|&byte| byte == b'/');
    let revision = segments.next().unwrap_or(b"");
    let folder = match segments.next() {
        Some(value) => value,
        None => return Ok(false),
    };
    let name = match segments.next() {
        Some(value) => value,
        None => return Ok(false),
    };
    if segments.next().is_some() {
        return Ok(false);
    }
    Ok(revision.len() == 40
        && revision
            .iter()
            .all(|&byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && folder == HOSTED_FOLDER
        && name == asset.as_bytes())
}

/// `DesktopDownloadManifest.hostedAsset`: `<stem>-<version>-<platform>.zip`
/// with a `validVersion` in the middle.
fn hosted_asset_matches(asset: &str, stem: &str, platform: &str) -> bool {
    let rest = match asset.strip_prefix(stem).and_then(|value| value.strip_prefix('-')) {
        Some(value) => value,
        None => return false,
    };
    let rest = match rest.strip_suffix(".zip") {
        Some(value) => value,
        None => return false,
    };
    let rest = match rest.strip_suffix(platform) {
        Some(value) => value,
        None => return false,
    };
    let middle = match rest.strip_suffix('-') {
        Some(value) => value,
        None => return false,
    };
    !middle.is_empty() && middle.is_ascii() && valid_version(middle)
}

fn asset_name_matches(asset: &str, stem: &str, version: &str, platform: &str) -> bool {
    let mut rest = asset;
    for part in [stem, "-", version, "-", platform, ".zip"] {
        rest = match rest.strip_prefix(part) {
            Some(value) => value,
            None => return false,
        };
    }
    rest.is_empty()
}

/// B-1 package selection kernel. Request layout (all integers little-endian):
///
/// ```text
/// magic "CPKG" (4) | u32 version (1) | u8 component code | u8 flags
/// u16 reserved (0) | i64 schema | i64 package bytes | u64 asset count
/// string version | string platform | string release tag
/// string package asset | string package sha256 | string package url
/// asset count * (string name | string url | i64 size)
/// ```
///
/// Each string is a u64 byte length followed by UTF-8 bytes. A malformed
/// request returns `InvalidArgument` (Swift records a fallback and uses its
/// own values), never a panic.
pub fn package_check(request: &[u8]) -> Result<(), KernelError> {
    if request.len() > MAX_PACKAGE_REQUEST_BYTES {
        return Err(KernelError::Limit("package request bytes"));
    }
    let mut reader = RequestReader::new(request);
    if reader.take(4)? != REQUEST_MAGIC || reader.u32()? != REQUEST_VERSION {
        return Err(KernelError::InvalidArgument);
    }
    let component_code = u32::from(reader.u8()?);
    let component = HelperComponent::from_code(component_code).ok_or(KernelError::InvalidArgument)?;
    let flags = reader.u8()?;
    if reader.u16()? != 0 || flags & !FLAGS_KNOWN != 0 {
        return Err(KernelError::InvalidArgument);
    }
    let schema = reader.i64()?;
    let package_bytes = reader.i64()?;
    let asset_count = reader.u64()?;
    if asset_count > MAX_RELEASE_ASSETS as u64 {
        return Err(KernelError::Limit("release assets"));
    }
    let asset_count = asset_count as usize;
    let version = reader.string()?;
    let platform = reader.string()?;
    let release_tag = reader.string()?;
    let package_asset = reader.string()?;
    let package_sha256 = reader.string()?;
    let package_url = reader.string()?;

    let mut matching_assets = 0usize;
    let mut matched_size: Option<i64> = None;
    let mut matched_url: Option<&str> = None;
    for _ in 0..asset_count {
        let name = reader.string()?;
        let url = reader.string()?;
        let size = reader.i64()?;
        if name == package_asset {
            matching_assets = matching_assets.saturating_add(1);
            if matching_assets == 1 {
                matched_size = Some(size);
                matched_url = Some(url);
            }
        }
    }
    if reader.position != request.len() {
        return Err(KernelError::InvalidArgument);
    }

    if schema != 1
        || version != release_tag
        || !valid_version(version)
        || flags & FLAG_DRAFT != 0
        || flags & FLAG_PRERELEASE != 0
        || flags & FLAG_PACKAGE_PRESENT == 0
    {
        return Err(KernelError::Invalid);
    }
    if package_sha256.len() != 64
        || !package_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(KernelError::Invalid);
    }
    if package_bytes <= 0 || package_bytes >= MAX_PACKAGE_BYTES_EXCLUSIVE {
        return Err(KernelError::Invalid);
    }
    let stem = component.map(HelperComponent::stem).unwrap_or("Castor");
    if flags & FLAG_URL_PRESENT != 0 {
        if component != Some(HelperComponent::SeeThrough)
            || !hosted_asset_matches(package_asset, stem, platform)
            || !hosted_url_matches(package_url, package_asset)?
        {
            return Err(KernelError::Invalid);
        }
        return Ok(());
    }
    if !asset_name_matches(package_asset, stem, version, platform)
        || matching_assets != 1
        || matched_size != Some(package_bytes)
    {
        return Err(KernelError::Invalid);
    }
    let url = match matched_url {
        Some(url) => url,
        None => return Err(KernelError::Invalid),
    };
    if !release_url_matches(url, release_tag, package_asset)? {
        return Err(KernelError::Invalid);
    }
    Ok(())
}
