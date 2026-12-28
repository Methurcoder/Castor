//! Version tag comparison and display names matching `InAppSetup` in Swift.
//!
//! Only ASCII inputs are handled here: every manifest version is validated as
//! ASCII, and Swift's `Character` segmentation for arbitrary Unicode version
//! strings (grapheme clusters, `Character.isNumber`) is outside this crate's
//! approved dependencies. Any non-ASCII input returns `Delegate` so the Swift
//! wrapper runs the original implementation without counting a fallback.

use crate::limits::{KernelError, MAX_VERSION_BYTES};

struct ParsedVersion {
    numbers: Vec<i64>,
    revision: Option<u8>,
}

fn check_length(value: &str) -> Result<(), KernelError> {
    if value.len() > MAX_VERSION_BYTES {
        Err(KernelError::Limit("version bytes"))
    } else {
        Ok(())
    }
}

/// Matches `DesktopDownloadManifest.validVersion`:
/// `^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$` (ASCII, 1...64 bytes).
pub fn valid_version(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 || !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn parse(value: &str) -> Result<Option<ParsedVersion>, KernelError> {
    let text = value.strip_prefix('v').unwrap_or(value);
    let mut core_end = 0usize;
    for (index, &byte) in text.as_bytes().iter().enumerate() {
        if byte.is_ascii_digit() || byte == b'.' {
            core_end = index + 1;
        } else {
            break;
        }
    }
    let core = &text[..core_end];
    // Swift `"".split(separator: ".", omittingEmptySubsequences: false)` yields
    // one empty field, and `Int("")` is nil, so an empty core does not parse.
    let components = core.bytes().filter(|&byte| byte == b'.').count() + 1;
    let mut numbers: Vec<i64> = Vec::new();
    numbers
        .try_reserve_exact(components)
        .map_err(|_| KernelError::Allocation)?;
    for part in core.split('.') {
        if part.is_empty() {
            return Ok(None);
        }
        let mut value: i64 = 0;
        for &byte in part.as_bytes() {
            if !byte.is_ascii_digit() {
                return Ok(None);
            }
            let digit = i64::from(byte - b'0');
            match value.checked_mul(10).and_then(|current| current.checked_add(digit)) {
                Some(next) => value = next,
                None => return Ok(None),
            }
        }
        numbers.push(value);
    }
    let ending = &text[core_end..];
    let letter = ending.strip_prefix('-').unwrap_or(ending);
    let revision = if letter.len() == 1 && letter.as_bytes()[0].is_ascii_lowercase() {
        Some(letter.as_bytes()[0])
    } else {
        None
    };
    Ok(Some(ParsedVersion { numbers, revision }))
}

fn clone_text(text: &str) -> Result<String, KernelError> {
    let mut out = String::new();
    out.try_reserve_exact(text.len()).map_err(|_| KernelError::Allocation)?;
    out.push_str(text);
    Ok(out)
}

/// Matches `InAppSetup.isNewer(tag:than:)` for ASCII strings.
pub fn is_newer(tag: &str, than: &str) -> Result<bool, KernelError> {
    check_length(tag)?;
    check_length(than)?;
    if !tag.is_ascii() || !than.is_ascii() {
        return Err(KernelError::Delegate);
    }
    let new = match parse(tag)? {
        Some(parsed) => parsed,
        None => return Ok(false),
    };
    let old = match parse(than)? {
        Some(parsed) => parsed,
        None => return Ok(false),
    };
    let count = new.numbers.len().max(old.numbers.len());
    for index in 0..count {
        let a = new.numbers.get(index).copied().unwrap_or(0);
        let b = old.numbers.get(index).copied().unwrap_or(0);
        if a != b {
            return Ok(a > b);
        }
    }
    Ok(new.revision.unwrap_or(0) > old.revision.unwrap_or(0))
}

/// Matches `InAppSetup.displayName` for ASCII strings.
pub fn display_name(version: &str) -> Result<String, KernelError> {
    check_length(version)?;
    if !version.is_ascii() {
        return Err(KernelError::Delegate);
    }
    let parsed = match parse(version)? {
        Some(parsed) => parsed,
        None => return clone_text(version),
    };
    let revision = match parsed.revision {
        Some(revision) => revision,
        None => return clone_text(version),
    };
    let prefix_end = version
        .bytes()
        .position(|byte| !(byte == b'v' || byte.is_ascii_digit() || byte == b'.'))
        .unwrap_or(version.len());
    let prefix = &version[..prefix_end];
    let mut out = String::new();
    out.try_reserve_exact(prefix.len() + 4)
        .map_err(|_| KernelError::Allocation)?;
    out.push_str(prefix);
    out.push_str(" (");
    out.push(revision as char);
    out.push(')');
    Ok(out)
}
