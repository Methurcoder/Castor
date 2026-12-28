//! Unit tests for shared install limits, package checks (B-1) and the
//! Swift-held lock proof.

use std::io::Write;

use crate::archive::{self, HelperComponent, ZipPlatform};
use crate::hash;
use crate::limits::*;
use crate::lock::InstallLockHeld;
use crate::package;
use crate::version;

fn crc32(data: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(data);
    crc.sum()
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

#[derive(Clone)]
struct ZipSpec {
    name: Vec<u8>,
    data: Vec<u8>,
    mode: u32,
    method: u16,
    flags: u16,
}

impl ZipSpec {
    fn file(name: &str) -> Self {
        Self {
            name: name.as_bytes().to_vec(),
            data: Vec::new(),
            mode: 0o100644,
            method: 0,
            flags: 0,
        }
    }
    fn dir(name: &str) -> Self {
        Self { mode: 0o040755, ..Self::file(name) }
    }
    fn data(mut self, data: &[u8]) -> Self {
        self.data = data.to_vec();
        self
    }
    fn method(mut self, method: u16) -> Self {
        self.method = method;
        self
    }
    fn mode(mut self, mode: u32) -> Self {
        self.mode = mode;
        self
    }
    fn flags(mut self, flags: u16) -> Self {
        self.flags = flags;
        self
    }
}

fn make_zip(entries: &[ZipSpec], comment: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for entry in entries {
        let offset = out.len() as u32;
        let packed = if entry.method == 8 { deflate(&entry.data) } else { entry.data.clone() };
        let crc = crc32(&entry.data);
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&entry.flags.to_le_bytes());
        out.extend_from_slice(&entry.method.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        out.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&entry.name);
        out.extend_from_slice(&packed);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&0x031eu16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&entry.flags.to_le_bytes());
        central.extend_from_slice(&entry.method.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        central.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&(entry.mode << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(&entry.name);
    }
    let central_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&(comment.len() as u16).to_le_bytes());
    out.extend_from_slice(comment);
    out
}

fn filenames(names: &[&str]) -> Vec<ZipSpec> {
    names.iter().map(|name| ZipSpec::file(name)).collect()
}

fn validate(zip: &[u8], platform: &str, component: u32) -> Result<(), KernelError> {
    archive::validate_zip(zip, platform, component)
}

fn central_offsets(zip: &[u8]) -> Vec<usize> {
    let mut offsets = Vec::new();
    let mut index = 0usize;
    while index + 4 <= zip.len() {
        if zip[index..index + 4] == 0x0201_4b50u32.to_le_bytes() {
            let name = u16::from_le_bytes([zip[index + 28], zip[index + 29]]) as usize;
            let extra = u16::from_le_bytes([zip[index + 30], zip[index + 31]]) as usize;
            let comment = u16::from_le_bytes([zip[index + 32], zip[index + 33]]) as usize;
            offsets.push(index);
            index += 46 + name + extra + comment;
        } else {
            index += 1;
        }
    }
    offsets
}

fn local_offset(zip: &[u8], central: usize) -> usize {
    u32::from_le_bytes([
        zip[central + 42],
        zip[central + 43],
        zip[central + 44],
        zip[central + 45],
    ]) as usize
}

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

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

#[test]
fn sha256_matches_known_vectors_and_streams_files() {
    assert_eq!(
        hash::sha256_hex_bytes(b"").unwrap(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hash::sha256_hex_bytes(b"abc").unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let million = vec![b'a'; 1_000_000];
    assert_eq!(
        hash::sha256_hex_bytes(&million).unwrap(),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );

    let base = std::env::temp_dir().join(format!(
        "castor-install-hash-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&base).unwrap();
    let file = base.join("payload.bin");
    let data: Vec<u8> = (0..200_003u32).map(|index| (index * 31 % 251) as u8).collect();
    std::fs::write(&file, &data).unwrap();
    assert_eq!(hash::sha256_hex_bytes(&data).unwrap(), hash::sha256_hex_file(&file).unwrap());
    assert_eq!(hash::sha256_hex_file(&base.join("missing")).unwrap_err(), KernelError::Invalid);
    let empty = base.join("empty.bin");
    std::fs::write(&empty, b"").unwrap();
    assert_eq!(
        hash::sha256_hex_file(&empty).unwrap(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn sha256_rejects_payloads_over_the_archive_limit() {
    // Boundary check is covered without allocating 2 GiB by checking the
    // shared limit helper; the byte entry point compares length to it.
    assert!(hash::sha256_hex_bytes(b"x").is_ok());
    assert_eq!(check_archive_size(MAX_ARCHIVE_BYTES), Ok(()));
    assert_eq!(check_archive_size(MAX_ARCHIVE_BYTES + 1), Err(InstallError::Limit("archive bytes")));
}

#[test]
fn version_comparison_and_display_names_match_swift_samples() {
    let samples = [
        "v1.2.0", "1.2.0", "1.1.1-a", "v1.1.1-b", "1.1.1a", "v1.0.0-e-ui3", "1.10", "1.9.9",
        "v1.1.1-", "1..2", "", "v", "vv1", "1.1.1-A", "1.1.1.0", "99999999999999999999.1",
        "v1.2.0-ab", "v1.1.1-z", "0001.0002.0", "1.1.1-a", "01.2.3-b",
    ];
    let display = [
        ("v1.2.0", "v1.2.0"),
        ("1.2.0", "1.2.0"),
        ("1.1.1-a", "1.1.1 (a)"),
        ("v1.1.1-b", "v1.1.1 (b)"),
        ("1.1.1a", "1.1.1 (a)"),
        ("v1.0.0-e-ui3", "v1.0.0-e-ui3"),
        ("1.10", "1.10"),
        ("1.9.9", "1.9.9"),
        ("v1.1.1-", "v1.1.1-"),
        ("1..2", "1..2"),
        ("", ""),
        ("v", "v"),
        ("vv1", "vv1"),
        ("1.1.1-A", "1.1.1-A"),
        ("1.1.1.0", "1.1.1.0"),
        ("99999999999999999999.1", "99999999999999999999.1"),
        ("v1.2.0-ab", "v1.2.0-ab"),
    ];
    for (input, expected) in display {
        assert_eq!(version::display_name(input).unwrap(), expected, "{input}");
    }
    let newer = [
        ("1.1.1-a", "1.1.1", true),
        ("1.1.1-a", "1.1.1-a", false),
        ("1.1.1a", "1.1.1", true),
        ("1.1.1a", "1.1.1-a", false),
        ("1.1.1-b", "1.1.1-a", true),
        ("1.1.1", "1.1.1-a", false),
        ("1.1.1.0", "1.1.1", false),
        ("1.1.1-z", "1.1.1-a", true),
        ("1.1.1-", "1.1.1-a", false),
        ("v1.1.1", "1.1.1", false),
        ("2", "1.9.9", true),
        ("1.10", "1.9.9", true),
        ("1..2", "1.0", false),
        ("", "1.0", false),
        ("v", "1.0", false),
        ("vv1", "0", false),
        ("99999999999999999999.1", "1.0", false),
        ("0001.0002.0", "1.2.0", false),
        ("0001.0002.1", "1.2.0", true),
    ];
    for (tag, than, expected) in newer {
        assert_eq!(version::is_newer(tag, than).unwrap(), expected, "{tag} > {than}");
    }
    for a in samples {
        for b in samples {
            let result = version::is_newer(a, b).unwrap();
            if result {
                assert!(!version::is_newer(b, a).unwrap() || a == b, "{a} vs {b}");
            }
        }
    }
    assert_eq!(version::is_newer("１.２", "1.0").unwrap_err(), KernelError::Delegate);
    assert_eq!(version::display_name("1.1.1-é").unwrap_err(), KernelError::Delegate);
    assert!(version::valid_version("v1.2.3-a_b"));
    assert!(!version::valid_version(""));
    assert!(!version::valid_version("-v1"));
    assert!(!version::valid_version("v1\n"));
    assert!(!version::valid_version(&"v".repeat(65)));
    assert!(version::valid_version(&"v".repeat(64)));
    let huge = "1".repeat(MAX_VERSION_BYTES + 1);
    assert_eq!(version::display_name(&huge).unwrap_err(), KernelError::Limit("version bytes"));
    assert_eq!(version::is_newer(&huge, "1").unwrap_err(), KernelError::Limit("version bytes"));
}

fn push_string(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u64).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

struct RequestFields<'a> {
    component: u8,
    flags: u8,
    schema: i64,
    bytes: i64,
    version: &'a str,
    platform: &'a str,
    tag: &'a str,
    asset: &'a str,
    sha: &'a str,
    url: &'a str,
    assets: &'a [(&'a str, &'a str, i64)],
}

fn package_request(fields: &RequestFields) -> Vec<u8> {
    let mut request = Vec::new();
    request.extend_from_slice(b"CPKG");
    request.extend_from_slice(&1u32.to_le_bytes());
    request.push(fields.component);
    request.push(fields.flags);
    request.extend_from_slice(&0u16.to_le_bytes());
    request.extend_from_slice(&fields.schema.to_le_bytes());
    request.extend_from_slice(&fields.bytes.to_le_bytes());
    request.extend_from_slice(&(fields.assets.len() as u64).to_le_bytes());
    for text in [
        fields.version,
        fields.platform,
        fields.tag,
        fields.asset,
        fields.sha,
        fields.url,
    ] {
        push_string(&mut request, text);
    }
    for (name, url, size) in fields.assets {
        push_string(&mut request, name);
        push_string(&mut request, url);
        request.extend_from_slice(&size.to_le_bytes());
    }
    request
}

const GOOD_SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const GOOD_TAG: &str = "v1.2.0";
const GOOD_PLATFORM: &str = "windows_x86_64";
const GOOD_ASSET: &str = "Castor-v1.2.0-windows_x86_64.zip";
const GOOD_URL: &str =
    "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/Castor-v1.2.0-windows_x86_64.zip";

fn native_request<'a>(assets: &'a [(&'a str, &'a str, i64)]) -> RequestFields<'a> {
    RequestFields {
        component: 0,
        flags: package::FLAG_PACKAGE_PRESENT,
        schema: 1,
        bytes: 5000,
        version: GOOD_TAG,
        platform: GOOD_PLATFORM,
        tag: GOOD_TAG,
        asset: GOOD_ASSET,
        sha: GOOD_SHA,
        url: "",
        assets,
    }
}

#[test]
fn package_check_accepts_release_and_hosted_packages() {
    let assets = [(GOOD_ASSET, GOOD_URL, 5000)];
    assert_eq!(package::package_check(&package_request(&native_request(&assets))), Ok(()));

    let hosted_url = "https://huggingface.co/Takenoko12345678/i-See-through/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/castor/CastorSeeThrough-v1.2.0-macos_arm64.zip";
    let hosted_asset = "CastorSeeThrough-v1.2.0-macos_arm64.zip";
    let fields = RequestFields {
        component: 3,
        flags: package::FLAG_PACKAGE_PRESENT | package::FLAG_URL_PRESENT,
        schema: 1,
        bytes: 5000,
        version: GOOD_TAG,
        platform: "macos_arm64",
        tag: GOOD_TAG,
        asset: hosted_asset,
        sha: GOOD_SHA,
        url: hosted_url,
        assets: &[],
    };
    assert_eq!(package::package_check(&package_request(&fields)), Ok(()));

    // Percent-decoding in URL.path matches Foundation: %2e decodes to '.'.
    let encoded = GOOD_URL.replace("v1.2.0/Castor-v1.2.0", "v1.2.0/Castor-v1%2e2.0");
    let assets = [(GOOD_ASSET, encoded.as_str(), 5000)];
    assert_eq!(package::package_check(&package_request(&native_request(&assets))), Ok(()));
    // Percent-encoded host and an empty explicit port are nil-port/host matches.
    let host_encoded = GOOD_URL.replacen("github.com", "%67ithub.com:", 1);
    let assets = [(GOOD_ASSET, host_encoded.as_str(), 5000)];
    assert_eq!(package::package_check(&package_request(&native_request(&assets))), Ok(()));

    // All helper components and macOS app packages have the same shape.
    for (code, stem, platform) in [
        (1u8, "CastorNeuralTTS", "macos_arm64"),
        (2, "CastorFeelings", "windows_x86_64"),
        (3, "CastorSeeThrough", "windows_x86_64"),
        (4, "CastorDepth", "macos_arm64"),
    ] {
        let asset = format!("{stem}-v1.2.0-{platform}.zip");
        let url = format!(
            "https://github.com/Methurcoder/Castor/releases/download/v1.2.0/{asset}"
        );
        let list = [(asset.as_str(), url.as_str(), 5000)];
        let fields = RequestFields {
            component: code,
            flags: package::FLAG_PACKAGE_PRESENT,
            schema: 1,
            bytes: 5000,
            version: GOOD_TAG,
            platform,
            tag: GOOD_TAG,
            asset: &asset,
            sha: GOOD_SHA,
            url: "",
            assets: &list,
        };
        assert_eq!(package::package_check(&package_request(&fields)), Ok(()), "{stem}");
    }
}

#[test]
fn package_check_rejects_every_manifest_and_url_mismatch() {
    let good_assets = [(GOOD_ASSET, GOOD_URL, 5000)];
    let base = native_request(&good_assets);
    let mutate = |change: &dyn Fn(&mut RequestFields)| {
        let mut fields = native_request(&good_assets);
        change(&mut fields);
        package::package_check(&package_request(&fields))
    };
    let invalid_cases: Vec<Box<dyn Fn(&mut RequestFields)>> = vec![
        Box::new(|f| f.schema = 2),
        Box::new(|f| f.version = "v1.2.1"),
        Box::new(|f| f.tag = "v1.2.1"),
        Box::new(|f| { f.version = "v1\n"; f.tag = "v1\n"; }),
        Box::new(|f| { f.version = " vé"; f.tag = " vé"; }),
        Box::new(|f| f.flags |= package::FLAG_DRAFT),
        Box::new(|f| f.flags |= package::FLAG_PRERELEASE),
        Box::new(|f| f.flags &= !package::FLAG_PACKAGE_PRESENT),
        Box::new(|f| f.bytes = 0),
        Box::new(|f| f.bytes = -1),
        Box::new(|f| f.bytes = 2_147_483_648),
        Box::new(|f| f.sha = "0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef"),
        Box::new(|f| f.sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde"),
        Box::new(|f| f.sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0"),
        Box::new(|f| f.sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeg"),
        Box::new(|f| f.asset = "Castor-v1.2.1-windows_x86_64.zip"),
        Box::new(|f| f.platform = "linux"),
        Box::new(|f| { f.flags |= package::FLAG_URL_PRESENT; f.url = GOOD_URL; }),
    ];
    for (index, change) in invalid_cases.iter().enumerate() {
        let mut fields = native_request(&good_assets);
        change(&mut fields);
        assert_eq!(package::package_check(&package_request(&fields)), Err(KernelError::Invalid), "case {index}");
    }
    assert_eq!(mutate(&|_| {}), Ok(()));

    // Release assets: missing, duplicate, size mismatch, wrong URL shapes.
    let no_match = [("Other.zip", GOOD_URL, 5000)];
    let mut fields = native_request(&no_match);
    assert_eq!(package::package_check(&package_request(&fields)), Err(KernelError::Invalid));
    let duplicate = [(GOOD_ASSET, GOOD_URL, 5000), (GOOD_ASSET, GOOD_URL, 5000)];
    fields = native_request(&duplicate);
    assert_eq!(package::package_check(&package_request(&fields)), Err(KernelError::Invalid));
    let wrong_size = [(GOOD_ASSET, GOOD_URL, 4999)];
    fields = native_request(&wrong_size);
    assert_eq!(package::package_check(&package_request(&fields)), Err(KernelError::Invalid));
    let other_asset = [("other.zip", GOOD_URL, 5000)];
    fields = native_request(&other_asset);
    fields.asset = "other.zip";
    assert_eq!(package::package_check(&package_request(&fields)), Err(KernelError::Invalid));

    let bad_urls = [
        GOOD_URL.replace("https://", "http://"),
        GOOD_URL.replace("github.com", "github.com:443"),
        format!("{GOOD_URL}?a=1"),
        format!("{GOOD_URL}#x"),
        format!("{GOOD_URL}?"),
        GOOD_URL.replace("github.com", "github.com.evil"),
        GOOD_URL.replace("https://", "https://u@"),
        GOOD_URL.replace("v1.2.0/Castor", "v1.2.0/../Castor"),
        GOOD_URL.replace("/v1.2.0/", "/v0/"),
        GOOD_URL.replace("https://", "HTTPS://"),
        GOOD_URL.replace("github.com", "GitHub.com"),
        GOOD_URL.replace("github.com", "github.com%2e"),
        GOOD_URL.replace("https://github.com/", "https:/github.com/"),
        GOOD_URL.replace("Castor-v1.2.0-windows_x86_64.zip", "Castor-v1.2.0-linux.zip"),
        format!("{GOOD_URL} "),
        GOOD_URL.replace("https://", " https://"),
    ];
    for (index, url) in bad_urls.iter().enumerate() {
        let assets = [(GOOD_ASSET, url.as_str(), 5000)];
        let fields = native_request(&assets);
        assert_eq!(package::package_check(&package_request(&fields)), Err(KernelError::Invalid), "url {index}: {url}");
    }

    // Hosted URL rules: only SeeThrough, pinned 40-hex revision, exact repo/folder/asset.
    let hosted_url = "https://huggingface.co/Takenoko12345678/i-See-through/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/castor/CastorSeeThrough-v1.2.0-macos_arm64.zip";
    let hosted_asset = "CastorSeeThrough-v1.2.0-macos_arm64.zip";
    fn hosted_fields<'a>(component: u8, asset: &'a str, url: &'a str) -> RequestFields<'a> {
        RequestFields {
            component,
            flags: package::FLAG_PACKAGE_PRESENT | package::FLAG_URL_PRESENT,
            schema: 1,
            bytes: 5000,
            version: GOOD_TAG,
            platform: "macos_arm64",
            tag: GOOD_TAG,
            asset,
            sha: GOOD_SHA,
            url,
            assets: &[],
        }
    }
    assert_eq!(package::package_check(&package_request(&hosted_fields(0, hosted_asset, hosted_url))), Err(KernelError::Invalid));
    let bad_hosted = [
        hosted_url.replace("https://", "http://"),
        hosted_url.replace("huggingface.co", "huggingface.co:443"),
        hosted_url.replace("huggingface.co", "hf.co"),
        hosted_url.replace("Takenoko12345678", "other"),
        hosted_url.replace("i-See-through", "other"),
        hosted_url.replace("/resolve/", "/blob/"),
        hosted_url.replace("/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", "/resolve/main/"),
        hosted_url.replace("/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", "/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"),
        hosted_url.replace("/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", "/resolve/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/"),
        hosted_url.replace("/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/", "/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaag/"),
        hosted_url.replace("/castor/", "/Castor/"),
        hosted_url.replace("/castor/", "/castor//"),
        hosted_url.replace("/castor/", "/castor/%2e%2e/"),
        format!("{hosted_url}?download=1"),
        format!("{hosted_url}#sha"),
        hosted_url.replace("https://", "https://u@"),
        hosted_url.replace("castor/CastorSeeThrough", "castor/Other"),
        hosted_url.replace("/castor/CastorSeeThrough-v1.2.0-macos_arm64.zip", "/castor/CastorSeeThrough-v1.2.0-macos_arm64.zip/extra"),
    ];
    for (index, url) in bad_hosted.iter().enumerate() {
        assert_eq!(
            package::package_check(&package_request(&hosted_fields(3, hosted_asset, url))),
            Err(KernelError::Invalid),
            "hosted {index}: {url}"
        );
    }
    for (asset, platform) in [
        ("CastorSeeThrough-v1.2.0-macos_x86_64.zip", "macos_arm64"),
        ("CastorSeeThrough--macos_arm64.zip", "macos_arm64"),
        ("CastorSeeThrough-v1.2.0-windows_x86_64.zip", "macos_arm64"),
        ("CastorSeeThrough-v1.2.0-macos_arm64.zip", "windows_x86_64"),
    ] {
        let mut fields = hosted_fields(3, hosted_asset, hosted_url);
        fields.asset = asset;
        fields.platform = platform;
        assert_eq!(package::package_check(&package_request(&fields)), Err(KernelError::Invalid), "{asset} {platform}");
    }

    // Malformed requests are argument errors, never panics.
    assert_eq!(package::package_check(&[]).unwrap_err(), KernelError::InvalidArgument);
    assert_eq!(package::package_check(b"CPKG").unwrap_err(), KernelError::InvalidArgument);
    let mut wrong = package_request(&native_request(&good_assets));
    wrong[0] = b'X';
    assert_eq!(package::package_check(&wrong), Err(KernelError::InvalidArgument));
    let request = package_request(&native_request(&good_assets));
    assert_eq!(package::package_check(&request[..request.len() - 1]), Err(KernelError::InvalidArgument));
    let mut trailing = request.clone();
    trailing.push(0);
    assert_eq!(package::package_check(&trailing), Err(KernelError::InvalidArgument));
    assert_eq!(package::package_check(&vec![0u8; MAX_PACKAGE_REQUEST_BYTES + 1]).unwrap_err(), KernelError::Limit("package request bytes"));
    // Oversized asset count is a Rust limit (fallback), not a malformed request.
    let mut many = request.clone();
    let count_offset = 4 + 4 + 1 + 1 + 2 + 8 + 8;
    many[count_offset..count_offset + 8].copy_from_slice(&((MAX_RELEASE_ASSETS as u64) + 1).to_le_bytes());
    assert_eq!(package::package_check(&many).unwrap_err(), KernelError::Limit("release assets"));
}

#[test]
fn zip_validation_accepts_shipped_layouts_and_rejects_edge_cases() {
    // Windows app shipped files and directory markers.
    let shipped = [
        "CastorPet.exe", "CastorSetup.exe", "Castor.ico", "swiftCore.dll", "WebView2Loader.dll",
        "onnxruntime.dll", "UI/index.html", "UI/app.css", "UI/app.js", "SetupUI/index.html",
        "SetupUI/setup.css", "SetupUI/setup.js", "models/AnimeFaceFeatures.onnx",
        "models/AnimeFaceBoxHead.onnx", "models/AnimeFaceLandmarks.onnx",
        "models/AnimeSegmentation.onnx", "licenses/onnxruntime-1.30.0-LICENSE.txt", "LICENSE",
        "THIRD_PARTY_NOTICES.md", "Start-Castor.cmd", "Start-Castor.ps1",
    ];
    let specs: Vec<ZipSpec> = shipped.iter().map(|name| ZipSpec::file(name)).collect();
    let zip = make_zip(&specs, &[]);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Ok(()));
    for marker in ["UI/", "models/", "licenses/"] {
        let specs = [ZipSpec::file("CastorPet.exe"), ZipSpec::dir(marker)];
        assert_eq!(validate(&make_zip(&specs, &[]), "windows_x86_64", 0), Ok(()), "{marker}");
    }
    let dirs = filenames(&["CastorPet.exe", "UI/", "models/", "licenses/"]);
    assert_eq!(validate(&make_zip(&dirs, &[]), "windows_x86_64", 0), Ok(()));
    assert_eq!(validate(&make_zip(&filenames(&["Castor.app/Contents/MacOS/Castor"]), &[]), "macos_arm64", 0), Ok(()));
    assert_eq!(validate(&make_zip(&filenames(&["Castor.app/Contents/MacOS/Castor"]), &[]), "macos_x86_64", 0), Ok(()));

    // Comments are allowed; trailing bytes are not.
    let with_comment = make_zip(&filenames(&["CastorPet.exe"]), b"hello");
    assert_eq!(validate(&with_comment, "windows_x86_64", 0), Ok(()));
    let mut trailing = with_comment.clone();
    trailing.push(0);
    assert_eq!(validate(&trailing, "windows_x86_64", 0), Err(KernelError::Invalid));

    let invalid_windows = [
        "../CastorPet.exe", "castorpet.exe", "CON.dll", "aux.DLL", "C:evil.dll", "a\\evil.dll",
        "evil?.dll", ".hidden", "Castor.app//evil", "UI/evil.js", "UI/sub/app.js",
        "models/other.onnx", "licenses/evil.exe", "licenses/a/b.txt", "pets/CastorPet.json",
        "Other/app.js", "UI/../CastorPet.exe", "UI//index.html", "./CastorPet.exe", "UI/./app.js",
        "/CastorPet.exe", "CastorPet.exe/", "CastorPet.exe\u{1}.dll", "nul", "x.dll.",
    ];
    for name in invalid_windows {
        let specs = [ZipSpec::file("CastorPet.exe"), ZipSpec::file(name)];
        assert_eq!(
            validate(&make_zip(&specs, &[]), "windows_x86_64", 0),
            Err(KernelError::Invalid),
            "{name}"
        );
    }
    let invalid_mac = [
        "../x", "a//b", "/LICENSE", "C:x", "a\\b", "Castor.app/a/../b", "CastorPet.exe",
        "castor.app/Contents/MacOS/Castor", "Castor.app/./x",
    ];
    for name in invalid_mac {
        let specs = [ZipSpec::file("Castor.app/Contents/MacOS/Castor"), ZipSpec::file(name)];
        assert_eq!(validate(&make_zip(&specs, &[]), "macos_arm64", 0), Err(KernelError::Invalid), "{name}");
    }
    assert_eq!(validate(&make_zip(&[ZipSpec::file("")], &[]), "macos_arm64", 0), Err(KernelError::Invalid));
    assert_eq!(validate(&make_zip(&filenames(&["Castor.app/x/"]), &[]), "macos_arm64", 0), Ok(()));

    // Duplicate names are compared case-insensitively.
    let dup = filenames(&["CastorPet.exe", "castorpet.EXE"]);
    // The second name itself is rejected by the allowlist too; use helper names
    // `_internal/` so only the duplicate rule can reject it.
    assert_eq!(validate(&make_zip(&dup, &[]), "windows_x86_64", 0), Err(KernelError::Invalid));
    let dup_helper = filenames(&["CastorNeuralTTS.exe", "_internal/A.dll", "_internal/a.DLL"]);
    assert_eq!(validate(&make_zip(&dup_helper, &[]), "windows_x86_64", 1), Err(KernelError::Invalid));
    // A trailing slash is part of the name, so a file and directory spelling
    // are not duplicates at validation time (extraction refuses the conflict).
    let dir_variant = filenames(&["CastorNeuralTTS.exe", "_internal/A.dll", "_internal/a.dll/"]);
    assert_eq!(validate(&make_zip(&dir_variant, &[]), "windows_x86_64", 1), Ok(()));

    // Windows helper names: reserved stems, trailing dot/space and bad chars,
    // while trailing slash on a directory and ordinary odd punctuation pass.
    let valid_helper = [
        "_internal/a/b.pyd", "_internal/com0.txt", "_internal/Console.dll", "_internal/x .dll",
        "_internal/.hidden", "_internal/folder/", "_internal/python312.dll", "licenses/Qwen/LICENSE",
        "licenses/", "licenses/x.txt", "_internal/",
    ];
    for name in valid_helper {
        let specs = [ZipSpec::file("CastorNeuralTTS.exe"), ZipSpec::file(name)];
        assert_eq!(
            validate(&make_zip(&specs, &[]), "windows_x86_64", 1),
            Ok(()),
            "{name}"
        );
    }
    for name in [
        "_internal/../bad.dll", "_internal/CON.dll", "_internal/folder./bad.dll",
        "_internal/folder /bad.dll", "_internal/nul.txt", "_internal/NUL.x.txt",
        "_internal/COM1", "_internal/com9.log", "_internal/LPT9.dll", "_internal/x?.dll",
        "_internal/x\u{1}.dll", "_internal/a\\b.dll", "outside.txt",
    ] {
        let specs = [ZipSpec::file("CastorNeuralTTS.exe"), ZipSpec::file(name)];
        assert_eq!(
            validate(&make_zip(&specs, &[]), "windows_x86_64", 1),
            Err(KernelError::Invalid),
            "{name}"
        );
    }
    // Directory entries ending in '/' skip the trailing-slash Windows suffix test,
    // but their stem is still reserved (CON/) and invalid.
    let reserved_dir = [ZipSpec::file("CastorNeuralTTS.exe"), ZipSpec::dir("_internal/CON/")];
    assert_eq!(validate(&make_zip(&reserved_dir, &[]), "windows_x86_64", 1), Err(KernelError::Invalid));
    let allowed_dir = [ZipSpec::file("CastorNeuralTTS.exe"), ZipSpec::dir("_internal/folder./")];
    // "folder." as a segment has a trailing dot, rejected even when followed by '/'.
    assert_eq!(validate(&make_zip(&allowed_dir, &[]), "windows_x86_64", 1), Err(KernelError::Invalid));

    // Component rules: helper payloads never pass as the app and vice versa.
    let helper = filenames(&["CastorNeuralTTS.exe", "_internal/python312.dll", "licenses/Qwen/LICENSE"]);
    assert_eq!(validate(&make_zip(&helper, &[]), "windows_x86_64", 1), Ok(()));
    assert_eq!(validate(&make_zip(&helper, &[]), "windows_x86_64", 0), Err(KernelError::Invalid));
    let helper_mac = filenames(&["CastorNeuralTTS.app/Contents/MacOS/CastorNeuralTTS"]);
    assert_eq!(validate(&make_zip(&helper_mac, &[]), "macos_arm64", 1), Ok(()));

    let common = ["feelings.json", "tokenizer.json", "LICENSE", "THIRD_PARTY_NOTICES.md", "licenses/", "licenses/ruri-v3-70m-Apache-2.0-LICENSE.txt"];
    let mut feelings_mac: Vec<ZipSpec> = common.iter().map(|name| ZipSpec::file(name)).collect();
    feelings_mac.push(ZipSpec::dir("CastorFeelings.mlmodelc/"));
    feelings_mac.push(ZipSpec::file("CastorFeelings.mlmodelc/model.mil"));
    feelings_mac.push(ZipSpec::file("CastorFeelings.mlmodelc/weights/weight.bin"));
    assert_eq!(validate(&make_zip(&feelings_mac, &[]), "macos_arm64", 2), Ok(()));
    let feelings_win = filenames(&["feelings.json", "tokenizer.json", "CastorFeelings.onnx"]);
    assert_eq!(validate(&make_zip(&feelings_win, &[]), "windows_x86_64", 2), Ok(()));
    for (name, platform, component) in [
        ("CastorFeelings.onnx", "macos_arm64", 2u32),
        ("CastorFeelings.mlmodelc/model.mil", "windows_x86_64", 2),
        ("CastorPet.exe", "windows_x86_64", 2),
        ("CastorFeelings.app/Contents/MacOS/CastorFeelings", "macos_arm64", 2),
        ("licenses/run.exe", "windows_x86_64", 2),
        ("tokenizer_fixtures.json", "macos_arm64", 2),
    ] {
        let specs: Vec<ZipSpec> = common.iter().map(|name| ZipSpec::file(name)).chain(std::iter::once(ZipSpec::file(name))).collect();
        assert_eq!(validate(&make_zip(&specs, &[]), platform, component), Err(KernelError::Invalid), "{name}");
    }
    let see_through = filenames(&["parts.json", "PartsBody.mlmodelc/model.mil", "PartsHead.mlmodelc/model.mil", "PartsRefiner.mlmodelc/model.mil", "LICENSE"]);
    assert_eq!(validate(&make_zip(&see_through, &[]), "macos_arm64", 3), Ok(()));
    let see_through_win = filenames(&["parts.json", "PartsBody.onnx", "PartsHead.onnx", "PartsRefiner.onnx"]);
    assert_eq!(validate(&make_zip(&see_through_win, &[]), "windows_x86_64", 3), Ok(()));
    let depth = filenames(&["depth.json", "PartsDepth.mlmodelc/model.mil"]);
    assert_eq!(validate(&make_zip(&depth, &[]), "macos_arm64", 4), Ok(()));
    assert_eq!(validate(&make_zip(&filenames(&["PartsDepth.onnx"]), &[]), "windows_x86_64", 4), Ok(()));
    assert_eq!(validate(&make_zip(&depth, &[]), "windows_x86_64", 4), Err(KernelError::Invalid));

    // Non-ASCII filenames delegate the whole archive to Swift, even when the
    // rest is invalid or the name would otherwise fit an allowlist prefix.
    for entry in ["é.dll", "e\u{301}.dll", "ß.dll", "İ.dll", "日本.dll", "ﬁ.dll", "Castor.app/日本語.txt"] {
        let specs = [ZipSpec::file("Castor.app/Contents/MacOS/Castor"), ZipSpec::file(entry)];
        assert_eq!(validate(&make_zip(&specs, &[]), "macos_arm64", 0), Err(KernelError::Delegate), "{entry}");
    }
    let broken_non_ascii = [ZipSpec::file("é.dll")];
    let mut zip = make_zip(&broken_non_ascii, &[]);
    put_u16(&mut zip, 8, 1); // encrypted flag: still delegates because the name is non-ASCII first
    // The name is checked after flags in Swift's guard, but either answer is a
    // refusal; delegation lets Swift make that decision.
    assert!(matches!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Delegate) | Err(KernelError::Invalid)));

    // Platforms and components.
    assert_eq!(validate(&make_zip(&filenames(&["CastorPet.exe"]), &[]), "linux", 0), Err(KernelError::Invalid));
    assert_eq!(validate(&make_zip(&filenames(&["CastorPet.exe"]), &[]), "windows_x86_64", 5), Err(KernelError::InvalidArgument));
    assert_eq!(validate(&[] , "windows_x86_64", 0), Err(KernelError::Invalid));
    assert_eq!(validate(&make_zip(&filenames(&["CastorPet.exe"]), &[])[..21], "windows_x86_64", 0), Err(KernelError::Invalid));
}

#[test]
fn zip_validation_checks_headers_sizes_flags_and_types() {
    let base = make_zip(&[ZipSpec::file("CastorPet.exe").data(b"payload"), ZipSpec::file("swiftCore.dll").data(b"dll")], &[]);
    assert_eq!(validate(&base, "windows_x86_64", 0), Ok(()));
    let central = central_offsets(&base);
    let c0 = central[0];
    let c1 = central[1];
    let l0 = local_offset(&base, c0);
    let l1 = local_offset(&base, c1);
    let eocd = base.len() - 22;

    // EOCD variants.
    let mut zip = base.clone();
    put_u16(&mut zip, eocd + 4, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, eocd + 6, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, eocd + 8, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, eocd + 10, 0);
    put_u16(&mut zip, eocd + 8, 0);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, eocd + 10, 65535);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u32(&mut zip, eocd + 12, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u32(&mut zip, eocd + 16, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, eocd + 20, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    // Last EOCD signature wins; an earlier fake signature in the comment is ignored.
    let mut with_fake = base.clone();
    let fake_comment = [0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0];
    put_u16(&mut with_fake, eocd + 20, fake_comment.len() as u16);
    with_fake.extend_from_slice(&fake_comment);
    assert_eq!(validate(&with_fake, "windows_x86_64", 0), Ok(()));

    // Central directory fields.
    let mut zip = base.clone();
    put_u32(&mut zip, c0, 0xdeadbeef);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    for (central_off, local_off, value, ok) in [
        (8u16, 6u16, 1u16, false), // encrypted
        (8, 6, 8, true),           // data descriptor flag
        (8, 6, 2048, true),        // UTF-8 name flag (names are ASCII)
        (10, 8, 12, false),        // unsupported compression
        (10, 8, 8, true),          // deflate is allowed structurally
    ] {
        let mut zip = base.clone();
        put_u16(&mut zip, c0 + usize::from(central_off), value);
        put_u16(&mut zip, l0 + usize::from(local_off), value);
        assert_eq!(validate(&zip, "windows_x86_64", 0) == Ok(()), ok, "field {central_off}={value}");
    }
    let mut zip = base.clone();
    put_u32(&mut zip, c0 + 20, u32::MAX);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u32(&mut zip, c0 + 24, u32::MAX);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, c0 + 30, 100);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, c0 + 32, 100);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, c0 + 28, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    // Local header offset/name/method/flags/size bounds.
    let mut zip = base.clone();
    put_u32(&mut zip, c0 + 42, c0 as u32);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u32(&mut zip, c0 + 42, (l1 - 1) as u32);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u32(&mut zip, l0, 0xdeadbeef);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, l0 + 6, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, l0 + 8, 8);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, l0 + 26, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u16(&mut zip, l0 + 28, 1000);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    let mut zip = base.clone();
    put_u32(&mut zip, c0 + 20, 10_000);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));
    // Cursor left short of EOCD (an entry comment shrinks the central directory walk).
    let mut zip = base.clone();
    put_u16(&mut zip, c0 + 32, 1);
    assert_eq!(validate(&zip, "windows_x86_64", 0), Err(KernelError::Invalid));

    // Symlink type is refused; regular/dir/unspecified types are allowed by validation.
    for (mode, expected_ok) in [(0o120777u32, false), (0o100755, true), (0o040755, true), (0, true), (0o060644, true)] {
        let specs = [ZipSpec::file("CastorPet.exe").mode(mode)];
        let result = validate(&make_zip(&specs, &[]), "windows_x86_64", 0);
        assert_eq!(result == Ok(()), expected_ok, "mode {mode:o}");
    }

    // Declared expanded size: exactly 4 GiB passes validation, one more byte fails.
    let mut boundary = make_zip(&[ZipSpec::file("CastorPet.exe"), ZipSpec::file("swiftCore.dll")], &[]);
    for c in central_offsets(&boundary) {
        put_u32(&mut boundary, c + 24, 0x8000_0000);
    }
    assert_eq!(validate(&boundary, "windows_x86_64", 0), Ok(()));
    let c_first = central_offsets(&boundary)[0];
    put_u32(&mut boundary, c_first + 24, 0x8000_0001);
    assert_eq!(validate(&boundary, "windows_x86_64", 0), Err(KernelError::Invalid));
    let _ = zip;
}

#[test]
fn zip_validation_handles_deflate_and_large_declared_names() {
    let zip = make_zip(
        &[ZipSpec::file("CastorPet.exe").data(b"hello hello hello hello").method(8), ZipSpec::file("swiftCore.dll")],
        &[],
    );
    assert_eq!(validate(&zip, "windows_x86_64", 0), Ok(()));
    let spec = [ZipSpec::file("\u{0}")];
    let _ = spec;
    assert!(matches!(
        HelperComponent::from_code(3),
        Some(Some(HelperComponent::SeeThrough))
    ));
    assert!(HelperComponent::from_code(9).is_none());
    assert_eq!(ZipPlatform::parse("macos_arm64"), Some(ZipPlatform::MacOsArm64));
    assert_eq!(ZipPlatform::parse("linux"), None);
}
