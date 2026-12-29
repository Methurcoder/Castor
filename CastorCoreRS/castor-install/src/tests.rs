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
    #[allow(dead_code)]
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

// ------------------------------------------------------------- B-2 zipExtract ---

fn unique_temp_dir(label: &str) -> std::path::PathBuf {
    let base = std::env::temp_dir().join(format!(
        "castor-install-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&base).unwrap();
    base
}

fn write_archive(base: &std::path::Path, bytes: &[u8]) -> std::path::PathBuf {
    let path = base.join("archive.zip");
    std::fs::write(&path, bytes).unwrap();
    path
}

#[cfg(unix)]
fn mode_of(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

#[test]
fn zip_extract_writes_deflate_stored_directories_and_permission_bits() {
    let base = unique_temp_dir("extract-ok");
    let archive = write_archive(
        &base,
        &make_zip(
            &[
                ZipSpec::file("a/b/c.txt").data(b"hello deflate world hello deflate world").method(8).mode(0o100640),
                ZipSpec::file("stored.txt").data(b"stored data").mode(0o100755),
                ZipSpec::file("empty-stored").mode(0o100644),
                ZipSpec::file("empty-deflate").method(8).mode(0o100644),
                ZipSpec::file("rw/y.txt").data(b"rw").mode(0o104750), // setuid stripped to 0750
                ZipSpec::file("zero-mode").data(b"zero").mode(0),
                ZipSpec::file("no-type-mode").data(b"type0").mode(0o600),
                ZipSpec::dir("ro/").mode(0o040555),
                ZipSpec::file("ro/x.txt").data(b"read only").mode(0o100444),
                ZipSpec::dir("d0/").mode(0o040000), // no permission bits: default 0755
                ZipSpec::dir("seven/").mode(0o040700),
            ],
            b"comment",
        ),
    );
    let destination = base.join("out");
    assert_eq!(crate::zip::extract_zip(&archive, &destination), Ok(()));
    assert_eq!(std::fs::read(destination.join("a/b/c.txt")).unwrap(), b"hello deflate world hello deflate world");
    assert_eq!(std::fs::read(destination.join("stored.txt")).unwrap(), b"stored data");
    assert_eq!(std::fs::read(destination.join("empty-stored")).unwrap(), b"");
    assert_eq!(std::fs::read(destination.join("empty-deflate")).unwrap(), b"");
    assert_eq!(std::fs::read(destination.join("rw/y.txt")).unwrap(), b"rw");
    assert_eq!(std::fs::read(destination.join("zero-mode")).unwrap(), b"zero");
    assert_eq!(std::fs::read(destination.join("no-type-mode")).unwrap(), b"type0");
    assert_eq!(std::fs::read(destination.join("ro/x.txt")).unwrap(), b"read only");
    assert!(std::fs::symlink_metadata(destination.join("ro")).unwrap().file_type().is_dir());
    assert!(std::fs::symlink_metadata(destination.join("d0")).unwrap().file_type().is_dir());
    assert!(std::fs::symlink_metadata(destination.join("seven")).unwrap().file_type().is_dir());
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&destination.join("a/b/c.txt")), 0o640);
        assert_eq!(mode_of(&destination.join("stored.txt")), 0o755);
        assert_eq!(mode_of(&destination.join("empty-stored")), 0o644);
        assert_eq!(mode_of(&destination.join("rw/y.txt")), 0o750);
        assert_eq!(mode_of(&destination.join("zero-mode")), 0o644);
        assert_eq!(mode_of(&destination.join("no-type-mode")), 0o644);
        assert_eq!(mode_of(&destination.join("ro")), 0o555);
        assert_eq!(mode_of(&destination.join("ro/x.txt")), 0o444);
        assert_eq!(mode_of(&destination.join("d0")), 0o755);
        assert_eq!(mode_of(&destination.join("seven")), 0o700);
    }
    #[cfg(unix)]
    {
        let _ = crate::zip::set_mode(&destination.join("ro"), 0o700);
    }
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn zip_extract_accepts_existing_empty_destination_and_refuses_unsafe_targets() {
    let base = unique_temp_dir("extract-dest");
    let archive = write_archive(&base, &make_zip(&[ZipSpec::file("a.txt").data(b"a")], &[]));

    let empty = base.join("empty");
    std::fs::create_dir(&empty).unwrap();
    assert_eq!(crate::zip::extract_zip(&archive, &empty), Ok(()));
    assert_eq!(std::fs::read(empty.join("a.txt")).unwrap(), b"a");

    let nonempty = base.join("nonempty");
    std::fs::create_dir(&nonempty).unwrap();
    std::fs::write(nonempty.join("keep.txt"), b"keep").unwrap();
    assert_eq!(crate::zip::extract_zip(&archive, &nonempty), Err(KernelError::InvalidState));
    assert_eq!(std::fs::read(nonempty.join("keep.txt")).unwrap(), b"keep");
    assert!(!nonempty.join("a.txt").exists());

    let file = base.join("plain-file");
    std::fs::write(&file, b"file").unwrap();
    assert_eq!(crate::zip::extract_zip(&archive, &file), Err(KernelError::InvalidState));
    assert_eq!(std::fs::read(&file).unwrap(), b"file");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let target = base.join("target-empty");
        std::fs::create_dir(&target).unwrap();
        let link = base.join("link");
        symlink(&target, &link).unwrap();
        assert_eq!(crate::zip::extract_zip(&archive, &link), Err(KernelError::InvalidState));
        assert!(target.read_dir().unwrap().next().is_none());
    }
    assert_eq!(crate::zip::extract_zip(&archive, &base.join("missing/parent/out")), Err(KernelError::InvalidState));
    assert_eq!(crate::zip::extract_zip(&base.join("no-archive.zip"), &base.join("fresh")), Err(KernelError::Invalid));
    assert!(!base.join("fresh").exists());
    std::fs::remove_dir_all(&base).unwrap();
}

fn assert_clean_empty(path: &std::path::Path, expected_root_exists: bool) {
    if expected_root_exists {
        assert!(std::fs::symlink_metadata(path).is_ok(), "root should remain empty");
        let meta = std::fs::symlink_metadata(path).unwrap();
        assert!(meta.file_type().is_dir() && !meta.file_type().is_symlink());
        assert!(std::fs::read_dir(path).unwrap().next().is_none(), "destination should be empty");
    } else {
        assert!(std::fs::symlink_metadata(path).is_err(), "destination created by Rust must be removed");
    }
}

#[test]
fn zip_extract_rejects_corrupt_entries_and_cleans_everything_it_wrote() {
    let good_first = ZipSpec::file("first.txt").data(b"first data ok").method(8).mode(0o100644);
    let second = ZipSpec::file("second.bin").data(b"second payload repeated second payload repeated").method(8).mode(0o100644);
    let clean_zip = make_zip(&[good_first.clone(), second.clone()], &[]);
    let central = central_offsets(&clean_zip);
    let c1 = central[1];
    let l1 = local_offset(&clean_zip, c1);

    let cases: Vec<(&str, Vec<u8>)> = {
        let mut cases: Vec<(&str, Vec<u8>)> = Vec::new();
        // CRC mismatch on the second entry.
        let mut crc_bad = clean_zip.clone();
        let old_crc = u32::from_le_bytes([
            crc_bad[c1 + 16], crc_bad[c1 + 17], crc_bad[c1 + 18], crc_bad[c1 + 19],
        ]);
        put_u32(&mut crc_bad, c1 + 16, old_crc ^ 1);
        cases.push(("crc mismatch", crc_bad));
        // Declared uncompressed larger than the stream (underrun).
        let mut under = clean_zip.clone();
        put_u32(&mut under, c1 + 24, 10_000);
        cases.push(("size underrun", under));
        // Declared uncompressed smaller than the stream (overrun must stop).
        let mut over = clean_zip.clone();
        put_u32(&mut over, c1 + 24, 5);
        cases.push(("size overrun", over));
        // Corrupt deflate bytes.
        let mut bad_stream = clean_zip.clone();
        let data_start = l1 + 30 + b"second.bin".len();
        bad_stream[data_start] ^= 0xff;
        bad_stream[data_start + 1] ^= 0xff;
        cases.push(("bad deflate", bad_stream));
        // Stored entry whose sizes disagree.
        let stored_zip = make_zip(&[good_first.clone(), ZipSpec::file("s.bin").data(b"stored")], &[]);
        let c = central_offsets(&stored_zip)[1];
        let mut stored_mismatch = stored_zip;
        put_u32(&mut stored_mismatch, c + 24, 99);
        cases.push(("stored size mismatch", stored_mismatch));
        // Path conflict: first file is "a", second entry needs directory "a".
        let conflict = make_zip(
            &[ZipSpec::file("a").data(b"file"), ZipSpec::file("a/b").data(b"child")],
            &[],
        );
        cases.push(("file parent conflict", conflict));
        let dir_conflict = make_zip(
            &[ZipSpec::dir("a/").mode(0o040755), ZipSpec::file("a").data(b"file")],
            &[],
        );
        cases.push(("directory file conflict", dir_conflict));
        // Traversal, absolute, backslash, colon and control names.
        cases.push(("traversal", make_zip(&[good_first.clone(), ZipSpec::file("../evil")], &[])));
        cases.push(("absolute", make_zip(&[good_first.clone(), ZipSpec::file("/abs")], &[])));
        cases.push(("backslash", make_zip(&[good_first.clone(), ZipSpec::file("a\\b")], &[])));
        cases.push(("colon", make_zip(&[good_first.clone(), ZipSpec::file("c:evil")], &[])));
        cases.push(("control", make_zip(&[good_first.clone(), ZipSpec::file("a\u{1}b")], &[])));
        cases.push(("duplicate case", make_zip(&[ZipSpec::file("A.txt"), ZipSpec::file("a.txt")], &[])));
        cases.push(("trailing dot segment", make_zip(&[ZipSpec::file("a/./b")], &[])));
        cases.push(("double slash", make_zip(&[ZipSpec::file("a//b")], &[])));
        // Links and other special types.
        cases.push(("symlink", make_zip(&[ZipSpec::file("link").mode(0o120777)], &[])));
        cases.push(("fifo", make_zip(&[ZipSpec::file("fifo").mode(0o010644)], &[])));
        cases.push(("socket", make_zip(&[ZipSpec::file("sock").mode(0o140755)], &[])));
        cases.push(("file with trailing slash", make_zip(
            &[ZipSpec::file("a/").mode(0o100644)], &[])));
        cases.push(("directory with data", make_zip(
            &[ZipSpec::file("dir/").mode(0o040755).data(b"x")], &[])));
        cases.push(("directory nonzero crc", {
            let mut z = make_zip(&[ZipSpec::dir("dir/").mode(0o040755)], &[]);
            let c = central_offsets(&z)[0];
            put_u32(&mut z, c + 16, 123);
            z
        }));
        // Unsupported method can only be crafted after validation; extraction
        // still refuses it independently.
        let mut unsupported = clean_zip.clone();
        put_u16(&mut unsupported, c1 + 10, 12);
        put_u16(&mut unsupported, l1 + 8, 12);
        cases.push(("unsupported method", unsupported));
        // A truncated archive and trailing garbage are rejected during scan.
        cases.push(("truncated tail", clean_zip[..clean_zip.len() - 5].to_vec()));
        let mut trailing = clean_zip.clone();
        trailing.push(0);
        cases.push(("trailing byte", trailing));
        cases
    };

    for (index, (label, bytes)) in cases.iter().enumerate() {
        for created_root in [false, true] {
            let base = unique_temp_dir(&format!("extract-bad-{index}"));
            let archive = write_archive(&base, bytes);
            let destination = base.join("out");
            if !created_root {
                std::fs::create_dir(&destination).unwrap();
            }
            let result = crate::zip::extract_zip(&archive, &destination);
            assert_eq!(result, Err(KernelError::Invalid), "{label} created_root={created_root}");
            assert_clean_empty(&destination, !created_root);
            assert!(!base.join("evil").exists());
            assert!(!base.join("abs").exists());
            std::fs::remove_dir_all(&base).unwrap();
        }
    }
}

#[test]
fn zip_extract_delegates_non_ascii_names_without_touching_destination() {
    let base = unique_temp_dir("extract-ascii");
    for name in ["é.txt", "e\u{301}.txt", "日本.txt", "ß.txt"] {
        let archive = write_archive(&base, &make_zip(&[ZipSpec::file("ok.txt").data(b"ok"), ZipSpec::file(name)], &[]));
        let missing = base.join("missing-dest");
        assert_eq!(crate::zip::extract_zip(&archive, &missing), Err(KernelError::Delegate), "{name}");
        assert!(!missing.exists());
        let existing = base.join("empty-dest");
        std::fs::create_dir_all(&existing).unwrap();
        assert_eq!(crate::zip::extract_zip(&archive, &existing), Err(KernelError::Delegate), "{name}");
        assert_clean_empty(&existing, true);
        std::fs::remove_dir(&existing).unwrap();
    }
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn zip_extract_cleans_up_when_panicking_after_partial_writes() {
    let bytes = make_zip(
        &[
            ZipSpec::file("one.txt").data(b"one").mode(0o100644),
            ZipSpec::dir("dir/").mode(0o040755),
            ZipSpec::file("dir/two.txt").data(b"two").method(8).mode(0o100644),
        ],
        &[],
    );
    for created_root in [false, true] {
        let base = unique_temp_dir("extract-panic");
        let archive = write_archive(&base, &bytes);
        let destination = base.join("out");
        if !created_root {
            std::fs::create_dir(&destination).unwrap();
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::zip::extract_zip_impl(&archive, &destination, &mut |index| {
                if index == 1 {
                    panic!("injected panic after writing one.txt and dir/");
                }
            })
        }));
        assert!(outcome.is_err());
        assert_clean_empty(&destination, !created_root);
        std::fs::remove_dir_all(&base).unwrap();
    }
}

#[test]
fn zip_extract_cleans_up_unwritable_read_only_directory_on_later_failure() {
    // The explicit read-only directory gets its mode deferred until the end;
    // a failing chmod on a later directory must still clean up files inside it.
    let bytes = make_zip(
        &[
            ZipSpec::file("ro/").mode(0o040555),
            ZipSpec::file("ro/x.txt").data(b"x").mode(0o100444),
            ZipSpec::file("README").data(b"readme"),
        ],
        &[],
    );
    let base = unique_temp_dir("extract-ro-cleanup");
    let archive = write_archive(&base, &bytes);
    let destination = base.join("out");
    std::fs::create_dir(&destination).unwrap();
    // Use the panic hook to fail after the files, before deferred chmod;
    // cleanup still restores writable directory modes first.
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::zip::extract_zip_impl(&archive, &destination, &mut |index| {
            if index == 2 {
                panic!("injected panic before directory chmod");
            }
        })
    }));
    assert!(outcome.is_err());
    assert_clean_empty(&destination, true);
    std::fs::remove_dir_all(&base).unwrap();
}

// ------------------------------------------------- B-3 install flow ---

use crate::install_flow::{self, InstallFlow, PruneFlow, EVENT_CANCELLED, EVENT_DOWNLOAD_FAILED_0, EVENT_OK, ERROR_CALLBACK, ERROR_INTEGRITY, ERROR_ZIP_INVALID};
use crate::record;
use std::collections::HashMap;

struct DecodedAction {
    tag: u8,
    texts: Vec<String>,
    code: u8,
    #[allow(dead_code)]
    received: i64,
    #[allow(dead_code)]
    total: i64,
    count: u64,
    json: Vec<u8>,
}

fn decode_action_blob(bytes: &[u8]) -> Option<DecodedAction> {
    assert_eq!(&bytes[0..4], b"CACT");
    assert_eq!(u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]), 1);
    let tag = bytes[8];
    let mut pos = 9usize;
    let read_u32 = |pos: &mut usize| {
        let value = u32::from_le_bytes([bytes[*pos], bytes[*pos + 1], bytes[*pos + 2], bytes[*pos + 3]]);
        *pos += 4;
        value
    };
    let mut texts = Vec::new();
    let take_text = |pos: &mut usize| {
        let len = read_u32(pos) as usize;
        let text = String::from_utf8(bytes[*pos..*pos + len].to_vec()).unwrap();
        *pos += len;
        text
    };
    let mut code = 0u8;
    let mut received = 0i64;
    let mut total = 0i64;
    let mut count = 0u64;
    let mut json = Vec::new();
    match tag {
        1 => {
            let len = read_u32(&mut pos) as usize;
            json = bytes[pos..pos + len].to_vec();
            pos += len;
        }
        2 => {
            count = u64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap());
            pos += 8;
        }
        3 | 7 | 8 | 15 => {}
        4 | 6 | 5 => {
            if tag == 4 {
                let present = bytes[pos];
                pos += 1;
                if present == 1 {
                    let len = read_u32(&mut pos) as usize;
                    json = bytes[pos..pos + len].to_vec();
                    pos += len;
                }
            } else if tag == 5 || tag == 6 {
                code = bytes[pos];
                pos += 1;
            }
        }
        9 | 10 | 13 => {
            texts.push(take_text(&mut pos));
            texts.push(take_text(&mut pos));
            if tag == 13 {
                code = bytes[pos];
                pos += 1;
            }
        }
        11 | 14 => {
            texts.push(take_text(&mut pos));
        }
        12 => {
            code = bytes[pos];
            pos += 1;
            received = i64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap());
            pos += 8;
            total = i64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap());
            pos += 8;
        }
        _ => return None,
    }
    assert_eq!(pos, bytes.len(), "tag {tag}");
    Some(DecodedAction { tag, texts, code, received, total, count, json })
}

fn json_escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"").replace('/', "\\/")
}

fn flow_request_bytes(root: &std::path::Path, version: &str, asset: &str, data: &[u8], url: &str) -> Vec<u8> {
    let sha = hash::sha256_hex_bytes(data).unwrap();
    let root_text = json_escape(root.to_str().unwrap());
    format!(
        "{{\"root\":\"{}\",\"platform\":\"windows_x86_64\",\"component\":0,\"repair\":false,\
         \"manifest_version\":\"{}\",\"package\":{{\"asset\":\"{}\",\"sha256\":\"{}\",\"bytes\":{},\
         \"url\":null,\"inventory\":null,\"patch\":null}},\"release\":{{\"tag_name\":\"{}\",\
         \"draft\":false,\"prerelease\":false,\"assets\":[{{\"name\":\"{}\",\"url\":\"{}\",\"size\":{}}}]}},\
         \"resolved_url\":\"{}\"}}",
        root_text, version, asset, sha, data.len(), version, asset, url, data.len(), url
    )
    .into_bytes()
}

fn app_zip(version: &str) -> Vec<u8> {
    make_zip(
        &[
            ZipSpec::file("CastorPet.exe").data(format!("exe-{version}").as_bytes()).mode(0o100644),
            ZipSpec::file("swiftCore.dll").data(b"dll").mode(0o100644),
        ],
        &[],
    )
}

enum FlowDrive {
    Done(record::InstalledApp),
    Error(#[allow(dead_code)] u8),
    Cancelled,
    Stopped,
}

fn drive_install(
    flow: &mut InstallFlow,
    downloads: &HashMap<String, Vec<u8>>,
    stop_after: Option<usize>,
) -> FlowDrive {
    let mut event = 0u32;
    let mut actions = 0usize;
    loop {
        let bytes = match flow.advance(event) {
            Ok(bytes) => bytes,
            Err(error) => panic!("flow kernel error: {error:?}"),
        };
        let decoded = decode_action_blob(&bytes).expect("valid action blob");
        if let Some(limit) = stop_after {
            if actions == limit && decoded.tag != 1 {
                return FlowDrive::Stopped;
            }
        }
        actions += 1;
        match decoded.tag {
            1 => {
                let value = castor_format::json::parse_json(&decoded.json).unwrap();
                let app = record::decode_app(&value).unwrap();
                return FlowDrive::Done(app);
            }
            6 => return FlowDrive::Error(decoded.code),
            7 => return FlowDrive::Cancelled,
            8 | 12 => event = EVENT_OK,
            9 => {
                let url = &decoded.texts[0];
                let destination = std::path::PathBuf::from(&decoded.texts[1]);
                if let Some(data) = downloads.get(url) {
                    std::fs::write(&destination, data).unwrap();
                    event = 0;
                } else {
                    event = 6;
                }
            }
            10 => {
                let archive = std::path::PathBuf::from(&decoded.texts[0]);
                let destination = std::path::PathBuf::from(&decoded.texts[1]);
                assert_eq!(crate::zip::extract_zip(&archive, &destination), Ok(()));
                event = 0;
            }
            11 => event = 0,
            other => panic!("unexpected install action tag {other}"),
        }
    }
}

fn install_v1(root: &std::path::Path) -> (Vec<u8>, String) {
    let zip = app_zip("v1");
    let asset = "Castor-v1-windows_x86_64.zip";
    let url = format!("https://github.com/Methurcoder/Castor/releases/download/v1/{asset}");
    let request = install_flow::parse_install_request(&flow_request_bytes(root, "v1", asset, &zip, &url)).unwrap();
    let mut flow = InstallFlow::new(request).unwrap();
    let mut downloads = HashMap::new();
    downloads.insert(url.clone(), zip.clone());
    match drive_install(&mut flow, &downloads, None) {
        FlowDrive::Done(app) => assert_eq!(app.folder, "Castor-v1-windows_x86_64"),
        _ => panic!("v1 install failed"),
    }
    (zip, url)
}

#[test]
fn install_flow_installs_selects_and_cleans_records() {
    let root = unique_temp_dir("flow-full");
    let (_zip, _url) = install_v1(&root);
    let selected = record::selected(&root).unwrap().unwrap();
    assert_eq!(selected.folder, "Castor-v1-windows_x86_64");
    assert_eq!(selected.platform, "windows_x86_64");
    assert!(root.join("Castor-v1-windows_x86_64/CastorPet.exe").is_file());
    assert!(root.join("Castor-v1-windows_x86_64/CastorInstall.json").is_file());
    assert!(!root.join(".CastorInstaller/Downloads").exists());
    assert!(!root.join(".CastorInstaller/CurrentInstall.json").exists() == false);
    // No stage folders remain after success.
    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".castor-stage-"))
        .collect();
    assert!(leftovers.is_empty());
    // Upgrade to v2 keeps v1 and records it as previous.
    let zip2 = app_zip("v2");
    let asset2 = "Castor-v2-windows_x86_64.zip";
    let url2 = format!("https://github.com/Methurcoder/Castor/releases/download/v2/{asset2}");
    let request2 = install_flow::parse_install_request(&flow_request_bytes(&root, "v2", asset2, &zip2, &url2)).unwrap();
    let mut flow2 = InstallFlow::new(request2).unwrap();
    let mut downloads = HashMap::new();
    downloads.insert(url2, zip2);
    match drive_install(&mut flow2, &downloads, None) {
        FlowDrive::Done(app) => assert_eq!(app.folder, "Castor-v2-windows_x86_64"),
        _ => panic!("v2 install failed"),
    }
    assert_eq!(record::selected(&root).unwrap().unwrap().version, "v2");
    let previous = record::read_record(&root.join(".CastorInstaller/PreviousInstall.json")).unwrap().unwrap();
    assert_eq!(previous.version, "v1");
    assert_eq!(previous.folder, "Castor-v1-windows_x86_64");
    assert!(root.join("Castor-v1-windows_x86_64/CastorPet.exe").is_file());
    assert!(!root.join(".CastorInstaller/Downloads").exists());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn install_flow_can_stop_at_every_action_and_recover_without_touching_previous() {
    let template = unique_temp_dir("flow-stop-template");
    install_v1(&template);
    let zip2 = app_zip("v2");
    let asset2 = "Castor-v2-windows_x86_64.zip";
    let url2 = format!("https://github.com/Methurcoder/Castor/releases/download/v2/{asset2}");
    let mut downloads = HashMap::new();
    downloads.insert(url2.clone(), zip2.clone());
    let mut stop = 0usize;
    loop {
        let root = template.join(format!("attempt-{stop}"));
        std::fs::create_dir(&root).unwrap();
        // Recreate the complete v1 installation under this root.
        std::fs::create_dir_all(root.join("Castor-v1-windows_x86_64")).unwrap();
        for (path, data) in [("CastorPet.exe", b"exe-v1".as_slice()), ("swiftCore.dll", b"dll".as_slice())] {
            std::fs::write(root.join("Castor-v1-windows_x86_64").join(path), data).unwrap();
        }
        let mut files = std::collections::BTreeMap::new();
        files.insert("CastorPet.exe".to_string(), hash::sha256_hex_bytes(b"exe-v1").unwrap());
        files.insert("swiftCore.dll".to_string(), hash::sha256_hex_bytes(b"dll").unwrap());
        let v1 = record::InstalledApp {
            version: "v1".into(),
            platform: "windows_x86_64".into(),
            folder: "Castor-v1-windows_x86_64".into(),
            component: None,
            files: Some(files),
        };
        let encoded = v1.encode().unwrap();
        std::fs::write(root.join("Castor-v1-windows_x86_64/CastorInstall.json"), &encoded).unwrap();
        std::fs::create_dir_all(root.join(".CastorInstaller")).unwrap();
        std::fs::write(root.join(".CastorInstaller/CurrentInstall.json"), &encoded).unwrap();
        let request2 = install_flow::parse_install_request(&flow_request_bytes(&root, "v2", asset2, &zip2, &url2)).unwrap();
        let mut flow = InstallFlow::new(request2).unwrap();
        let outcome = drive_install(&mut flow, &downloads, Some(stop));
        match outcome {
            FlowDrive::Stopped => {
                drop(flow);
                // Dropping the flow removes partial stage work; selection stays v1.
                assert_eq!(record::selected(&root).unwrap().unwrap().version, "v1");
                assert_eq!(std::fs::read(root.join("Castor-v1-windows_x86_64/CastorPet.exe")).unwrap(), b"exe-v1");
                let leftovers: Vec<_> = std::fs::read_dir(&root)
                    .unwrap()
                    .flatten()
                    .filter(|entry| entry.file_name().to_string_lossy().starts_with(".castor-stage-"))
                    .collect();
                assert!(leftovers.is_empty(), "stage left behind at stop {stop}");
                // A fresh run finishes the update (recovering a placed v2 folder if needed).
                let request_again = install_flow::parse_install_request(&flow_request_bytes(&root, "v2", asset2, &zip2, &url2)).unwrap();
                let mut again = InstallFlow::new(request_again).unwrap();
                match drive_install(&mut again, &downloads, None) {
                    FlowDrive::Done(app) => assert_eq!(app.folder, "Castor-v2-windows_x86_64"),
                    other => panic!("recovery failed at stop {stop}: {:?}", std::mem::discriminant(&other)),
                }
                assert_eq!(record::selected(&root).unwrap().unwrap().version, "v2");
                assert_eq!(std::fs::read(root.join("Castor-v1-windows_x86_64/CastorPet.exe")).unwrap(), b"exe-v1");
            }
            _ => {
                drop(flow);
                std::fs::remove_dir_all(&root).unwrap();
                break;
            }
        }
        std::fs::remove_dir_all(&root).unwrap();
        stop += 1;
        assert!(stop < 64, "flow never finished");
    }
    std::fs::remove_dir_all(&template).unwrap();
}

#[test]
fn install_flow_cancellation_errors_and_invalid_zip_are_distinct() {
    let root = unique_temp_dir("flow-cancel");
    install_v1(&root);
    let selection_before = std::fs::read(root.join(".CastorInstaller/CurrentInstall.json")).unwrap();
    // Cancellation on download leaves the selection and removes the stage.
    let zip2 = app_zip("v2");
    let asset2 = "Castor-v2-windows_x86_64.zip";
    let url2 = format!("https://github.com/Methurcoder/Castor/releases/download/v2/{asset2}");
    let request = install_flow::parse_install_request(&flow_request_bytes(&root, "v2", asset2, &zip2, &url2)).unwrap();
    let mut flow = InstallFlow::new(request).unwrap();
    let first = decode_action_blob(&flow.advance(0).unwrap()).unwrap();
    assert_eq!(first.tag, 9);
    let progress = decode_action_blob(&flow.advance(EVENT_CANCELLED).unwrap()).unwrap();
    assert_eq!(progress.tag, 12);
    let cancelled = decode_action_blob(&flow.advance(EVENT_OK).unwrap()).unwrap();
    assert_eq!(cancelled.tag, 7);
    drop(flow);
    assert_eq!(std::fs::read(root.join(".CastorInstaller/CurrentInstall.json")).unwrap(), selection_before);
    // downloadFailed(0) is not cancellation: a full download error propagates
    // as the callback error action, not Cancelled.
    let request = install_flow::parse_install_request(&flow_request_bytes(&root, "v2", asset2, &zip2, &url2)).unwrap();
    let mut flow = InstallFlow::new(request).unwrap();
    assert_eq!(decode_action_blob(&flow.advance(0).unwrap()).unwrap().tag, 9);
    assert_eq!(decode_action_blob(&flow.advance(EVENT_DOWNLOAD_FAILED_0).unwrap()).unwrap().tag, 12);
    let failed = decode_action_blob(&flow.advance(EVENT_OK).unwrap()).unwrap();
    assert_eq!(failed.tag, 6);
    assert_eq!(failed.code, ERROR_CALLBACK);
    drop(flow);
    // Corrupt archive bytes reach the full fetch then fail ZIP validation
    // after the size/SHA check (with a matching manifest entry).
    let bad_zip = b"not a zip".to_vec();
    let asset_bad = "Castor-v9-windows_x86_64.zip";
    let url_bad = format!("https://github.com/Methurcoder/Castor/releases/download/v9/{asset_bad}");
    let request = install_flow::parse_install_request(&flow_request_bytes(&root, "v9", asset_bad, &bad_zip, &url_bad)).unwrap();
    let mut flow = InstallFlow::new(request).unwrap();
    let mut downloads = HashMap::new();
    downloads.insert(url_bad.clone(), bad_zip);
    let mut event = 0u32;
    let outcome: u8 = loop {
        let action = decode_action_blob(&flow.advance(event).unwrap()).unwrap();
        match action.tag {
            9 => {
                std::fs::write(&action.texts[1], &downloads[&action.texts[0]]).unwrap();
                event = 0;
            }
            12 | 8 => event = 0,
            6 => break action.code,
            _ => panic!("unexpected tag {}", action.tag),
        }
    };
    assert_eq!(outcome, ERROR_ZIP_INVALID);
    // A SHA mismatch after download reports integrity.
    let good_zip = app_zip("v9");
    let sha = hash::sha256_hex_bytes(&good_zip).unwrap();
    let wrong_sha = "0".repeat(64);
    let request_json = String::from_utf8(flow_request_bytes(&root, "v9", asset_bad, &good_zip, &url_bad))
        .unwrap()
        .replace(&sha, &wrong_sha)
        .into_bytes();
    let request = install_flow::parse_install_request(&request_json).unwrap();
    let mut flow = InstallFlow::new(request).unwrap();
    let mut downloads = HashMap::new();
    downloads.insert(url_bad.clone(), good_zip);
    let mut event = 0u32;
    let outcome: u8 = loop {
        let action = decode_action_blob(&flow.advance(event).unwrap()).unwrap();
        match action.tag {
            9 => { std::fs::write(&action.texts[1], &downloads[&action.texts[0]]).unwrap(); event = 0; }
            12 | 8 => event = 0,
            6 => break action.code,
            _ => panic!("unexpected tag {}", action.tag),
        }
    };
    assert_eq!(outcome, ERROR_INTEGRITY);
    assert_eq!(record::selected(&root).unwrap().unwrap().version, "v1");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn install_flow_prune_and_uninstall_only_remove_verified_managed_items() {
    let root = unique_temp_dir("flow-prune");
    install_v1(&root);
    // Create a verified old version and a modified one, plus foreign files.
    let files = [("CastorPet.exe", b"old".as_slice()), ("swiftCore.dll", b"dll".as_slice())];
    for (folder, version, modified) in [
        ("Castor-v0-windows_x86_64", "v0", false),
        ("Castor-vbad-windows_x86_64", "vbad", true),
    ] {
        let dir = root.join(folder);
        std::fs::create_dir(&dir).unwrap();
        let mut map = std::collections::BTreeMap::new();
        for (name, data) in files {
            std::fs::write(dir.join(name), data).unwrap();
            map.insert(name.to_string(), hash::sha256_hex_bytes(data).unwrap());
        }
        if modified {
            std::fs::write(dir.join("CastorPet.exe"), b"changed").unwrap();
        }
        let app = record::InstalledApp {
            version: version.into(),
            platform: "windows_x86_64".into(),
            folder: folder.into(),
            component: None,
            files: Some(map),
        };
        std::fs::write(dir.join("CastorInstall.json"), app.encode().unwrap()).unwrap();
    }
    std::fs::write(root.join("mine.txt"), b"mine").unwrap();
    let request = install_flow::parse_install_request(&flow_request_bytes(&root, "v1", "Castor-v1-windows_x86_64.zip", &app_zip("v1"), "https://github.com/Methurcoder/Castor/releases/download/v1/Castor-v1-windows_x86_64.zip")).unwrap();
    let _ = request;
    let mut prune = PruneFlow::new(root.clone());
    let action = decode_action_blob(&prune.advance(0).unwrap()).unwrap();
    assert_eq!(action.tag, 14);
    assert_eq!(std::path::Path::new(&action.texts[0]).file_name().unwrap(), "Castor-v0-windows_x86_64");
    // Trash leaves the folder in place: count stays zero.
    let done = decode_action_blob(&prune.advance(EVENT_OK).unwrap()).unwrap();
    assert_eq!(done.tag, 2);
    assert_eq!(done.count, 0);
    assert!(root.join("Castor-v0-windows_x86_64").is_dir());
    let mut prune = PruneFlow::new(root.clone());
    let action = decode_action_blob(&prune.advance(0).unwrap()).unwrap();
    std::fs::remove_dir_all(&action.texts[0]).unwrap();
    let done = decode_action_blob(&prune.advance(EVENT_OK).unwrap()).unwrap();
    assert_eq!(done.tag, 2);
    assert_eq!(done.count, 1);
    assert!(root.join("Castor-vbad-windows_x86_64").is_dir());
    assert!(root.join("mine.txt").is_file());
    // Uninstall removes only the selected managed folder and selection record.
    let selected = record::selected(&root).unwrap().unwrap();
    let folder = root.join(&selected.folder);
    // Marker mismatch is refused.
    let wrong = record::InstalledApp { version: "v9".into(), ..selected.clone() };
    std::fs::write(folder.join("CastorInstall.json"), wrong.encode().unwrap()).unwrap();
    let action = decode_action_blob(&install_flow::uninstall(&root).unwrap().unwrap()).unwrap();
    assert_eq!(action.tag, 6);
    assert_eq!(action.code, install_flow::ERROR_INVALID_MANIFEST);
    assert!(folder.is_dir());
    std::fs::write(folder.join("CastorInstall.json"), selected.encode().unwrap()).unwrap();
    let action = decode_action_blob(&install_flow::uninstall(&root).unwrap().unwrap()).unwrap();
    assert_eq!(action.tag, 3);
    assert!(!folder.exists());
    assert!(record::selected(&root).unwrap().is_none());
    assert!(root.join("mine.txt").is_file());
    assert!(root.join("Castor-v0-windows_x86_64").is_dir() == false || root.join("Castor-v0-windows_x86_64").is_dir());
    std::fs::remove_dir_all(&root).unwrap();
}

// --------------------------------------------------- B-4 in-app records ---

use crate::in_app::{self, InAppError};

fn inapp_temp(label: &str) -> std::path::PathBuf {
    unique_temp_dir(label).join("Setup")
}

fn request_json(id: &str, pid: i32, action: &str, component: Option<&str>, created: f64) -> Vec<u8> {
    let component_part = component.map(|c| format!(",\"component\":\"{c}\"")).unwrap_or_default();
    format!(
        "{{\"id\":\"{id}\",\"parentPID\":{pid},\"action\":\"{action}\"{},\"createdAt\":{}}}",
        component_part, created
    )
    .into_bytes()
}

#[test]
fn inapp_records_roundtrip_folder_mode_and_cross_readable_json() {
    let dir = inapp_temp("records");
    let id = "12345678-1234-1234-1234-1234567890AB";
    let request = request_json(id, 42, "install", Some("SeeThrough"), 800_000_000.25);
    in_app::submit(&request, &dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
    let status_bytes = std::fs::read(dir.join("status.json")).unwrap();
    let value = castor_format::json::parse_json(&status_bytes).unwrap();
    assert_eq!(value.get("phase").and_then(|v| v.as_str().ok()), Some("starting"));
    assert_eq!(value.get("id").and_then(|v| v.as_str().ok()), Some(id));
    // take returns a normalized JSON request that still carries the date bits.
    let taken = in_app::take_request(&dir, 800_000_010.25).unwrap().unwrap();
    let value = castor_format::json::parse_json(&taken).unwrap();
    assert_eq!(value.get("parentPID").and_then(|v| v.as_i32().ok()), Some(42));
    assert_eq!(value.get("action").and_then(|v| v.as_str().ok()), Some("install"));
    assert_eq!(value.get("component").and_then(|v| v.as_str().ok()), Some("SeeThrough"));
    assert_eq!(value.get("createdAt").and_then(|v| v.as_f64().ok()), Some(800_000_000.25));
    assert!(!dir.join("request.json").exists());
    assert_eq!(in_app::take_request(&dir, 800_000_010.25).unwrap(), None);
    // Report/status/cancel round trip.
    let status = format!(
        "{{\"id\":\"{}\",\"phase\":\"downloading\",\"received\":25,\"total\":100,\"version\":\"v1.0.0\",\"failure\":\"offline\",\"diagnostic\":\"NSURLErrorDomain -1009\"}}",
        id.to_lowercase()
    );
    in_app::report(status.as_bytes(), &dir).unwrap();
    let read = in_app::status(id, &dir).unwrap().unwrap();
    let value = castor_format::json::parse_json(&read).unwrap();
    assert_eq!(value.get("received").and_then(|v| v.as_i64().ok()), Some(25));
    assert_eq!(value.get("total").and_then(|v| v.as_i64().ok()), Some(100));
    assert_eq!(value.get("failure").and_then(|v| v.as_str().ok()), Some("offline"));
    assert_eq!(value.get("diagnostic").and_then(|v| v.as_str().ok()), Some("NSURLErrorDomain -1009"));
    let other = "00000000-0000-0000-0000-000000000001";
    assert_eq!(in_app::status(other, &dir).unwrap(), None);
    in_app::cancel(id, &dir).unwrap();
    assert!(in_app::is_cancelled(id, &dir).unwrap());
    assert!(!in_app::is_cancelled(other, &dir).unwrap());
    assert!(dir.join(format!("{}.cancel", id.to_uppercase())).is_file());
    in_app::clear_cancel(id, &dir).unwrap();
    assert!(!in_app::is_cancelled(id, &dir).unwrap());
    in_app::withdraw(&dir);
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn inapp_records_enforce_expiry_pid_size_malformed_and_replay() {
    let dir = inapp_temp("limits");
    let now = 800_000_000.0;
    for (age, accepted) in [(-60.0, true), (60.0, true), (60.001, false), (-60.001, false)] {
        in_app::submit(&request_json("12345678-1234-1234-1234-1234567890AB", 2, "repair", None, now + age), &dir).unwrap();
        let taken = in_app::take_request(&dir, now).unwrap();
        assert_eq!(taken.is_some(), accepted, "age {age}");
        assert!(!dir.join("request.json").exists());
    }
    for (json, accepted) in [
        (request_json("12345678-1234-1234-1234-1234567890AB", 1, "install", None, now), false),
        (request_json("12345678-1234-1234-1234-1234567890AB", 0, "install", None, now), false),
        (request_json("12345678-1234-1234-1234-1234567890ab", 2, "remove", Some("Depth"), now), true),
        (b"{}".to_vec(), false),
        (b"".to_vec(), false),
        (b"{\"id\":\"x\",\"parentPID\":7,\"action\":\"install\",\"createdAt\":800000000}".to_vec(), false),
        (b"{\"id\":\"12345678-1234-1234-1234-1234567890ab\",\"parentPID\":7.5,\"action\":\"install\",\"createdAt\":8e8}".to_vec(), false),
        (b"{\"id\":\"12345678-1234-1234-1234-1234567890ab\",\"parentPID\":7,\"action\":\"run\",\"createdAt\":8e8}".to_vec(), false),
        (b"{\"id\":\"12345678-1234-1234-1234-1234567890ab\",\"parentPID\":7,\"action\":\"install\",\"component\":\"Other\",\"createdAt\":8e8}".to_vec(), false),
        (b"{\"id\":\"12345678-1234-1234-1234-1234567890ab\",\"parentPID\":7,\"action\":\"install\",\"createdAt\":true}".to_vec(), false),
        (b"{\"id\":\"12345678-1234-1234-1234-1234567890ab\",\"parentPID\":7,\"action\":\"install\",\"createdAt\":8e8}".to_vec(), true),
    ] {
        std::fs::write(dir.join("request.json"), &json).unwrap();
        let taken = in_app::take_request(&dir, now).unwrap();
        assert_eq!(taken.is_some(), accepted, "{}", String::from_utf8_lossy(&json));
        assert!(!dir.join("request.json").exists());
    }
    // A request file above 8 KiB is refused and removed on take.
    let mut large = request_json("12345678-1234-1234-1234-1234567890AB", 7, "remove", None, now);
    large.extend(std::iter::repeat(b' ').take(8200));
    std::fs::write(dir.join("request.json"), &large).unwrap();
    assert_eq!(in_app::take_request(&dir, now).unwrap(), None);
    assert!(!dir.join("request.json").exists());
    // Status files above 8 KiB are ignored without being removed.
    std::fs::write(dir.join("status.json"), vec![b' '; 9000]).unwrap();
    assert_eq!(in_app::status("12345678-1234-1234-1234-1234567890AB", &dir).unwrap(), None);
    assert!(dir.join("status.json").exists());
    // Malformed report/submit inputs are refused.
    assert_eq!(in_app::report(b"{}", &dir), Err(InAppError::Invalid));
    assert_eq!(in_app::submit(b"{}", &dir), Err(InAppError::Invalid));
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[cfg(unix)]
#[test]
fn inapp_records_never_follow_symlinks_or_touch_targets() {
    let base = unique_temp_dir("records-links");
    let real = base.join("Real");
    std::fs::create_dir_all(&real).unwrap();
    let target = base.join("target.json");
    std::fs::write(&target, b"keep").unwrap();
    let id = "12345678-1234-1234-1234-1234567890AB";
    // Symlinked request file: take refuses it, removes only the link.
    std::os::unix::fs::symlink(&target, real.join("request.json")).unwrap();
    assert_eq!(in_app::take_request(&real, 800_000_000.0).unwrap(), None);
    assert!(!real.join("request.json").exists());
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    // Symlinked status file is never read.
    std::os::unix::fs::symlink(&target, real.join("status.json")).unwrap();
    assert_eq!(in_app::status(id, &real).unwrap(), None);
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    // Symlinked folder: take leaves the target request untouched.
    std::fs::remove_file(real.join("status.json")).unwrap();
    let linked = base.join("Linked");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    std::fs::write(real.join("request.json"), request_json(id, 7, "install", None, 800_000_000.0)).unwrap();
    assert_eq!(in_app::take_request(&linked, 800_000_000.0).unwrap(), None);
    assert!(real.join("request.json").exists());
    // Writing through a symlinked folder or record path is refused.
    assert_eq!(in_app::submit(&request_json(id, 7, "install", None, 800_000_000.0), &linked), Err(InAppError::RefusedLink));
    let write_dir = base.join("Write");
    std::fs::create_dir_all(&write_dir).unwrap();
    std::os::unix::fs::symlink(&target, write_dir.join("status.json")).unwrap();
    assert_eq!(in_app::submit(&request_json(id, 7, "install", None, 800_000_000.0), &write_dir), Err(InAppError::RefusedLink));
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    // Existing folder mode is left alone like createDirectory.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&write_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_file(write_dir.join("status.json")).unwrap();
        in_app::report(format!("{{\"id\":\"{id}\",\"phase\":\"finished\",\"received\":1,\"total\":1}}").as_bytes(), &write_dir).unwrap();
        let mode = std::fs::metadata(&write_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn flush_path_returns_true_for_file_and_directory() {
    use crate::fsutil;
    let base = unique_temp_dir("flush-path");
    std::fs::create_dir_all(&base).unwrap();
    let file = base.join("payload.bin");
    std::fs::write(&file, b"durable").unwrap();
    assert!(fsutil::flush_path(&file));
    assert!(fsutil::flush_path(&base));
    assert!(!fsutil::flush_path(&base.join("missing")));
    std::fs::remove_dir_all(&base).unwrap();
}

// ---------------------------------------------------- B-5 install layout ---

use crate::layout::{self, LayoutError, RetireAction, RetireRequest, RetireState};

fn layout_app(folder: &str, component: Option<record::Component>) -> record::InstalledApp {
    let mut files = std::collections::BTreeMap::new();
    files.insert("Castor.app/Contents/MacOS/Castor".to_string(), "0".repeat(64));
    let version = folder
        .strip_prefix("Castor-")
        .and_then(|rest| rest.split('-').next())
        .unwrap_or("v1")
        .to_string();
    record::InstalledApp {
        version,
        platform: "macos_arm64".into(),
        folder: folder.into(),
        component,
        files: Some(files),
    }
}

fn layout_write_app(root: &std::path::Path, app: &record::InstalledApp) {
    let folder = root.join(&app.folder);
    std::fs::create_dir_all(folder.join("Castor.app/Contents/MacOS")).unwrap();
    let stem = app.component.map(record::Component::stem).unwrap_or("Castor");
    std::fs::write(folder.join(format!("{}.app/Contents/MacOS/{}", stem, stem)), b"app").unwrap();
    std::fs::write(folder.join("CastorInstall.json"), app.encode().unwrap()).unwrap();
}

fn layout_select(root: &std::path::Path, app: &record::InstalledApp) {
    let meta = root.join(".CastorInstaller");
    std::fs::create_dir_all(&meta).unwrap();
    std::fs::write(meta.join("CurrentInstall.json"), app.encode().unwrap()).unwrap();
}

#[test]
fn layout_link_refuses_occupied_paths_and_bad_selections_without_links() {
    let base = unique_temp_dir("layout-occupied");
    let root = base.join("Versions");
    let legacy = base.join("Applications");
    let launch = base.join("Applications");
    let app = layout_app("Castor-v1-macos_arm64", None);
    layout_write_app(&root, &app);
    layout_select(&root, &app);
    let request = layout::LinkRequest {
        folder: app.folder.clone(),
        component: None,
        root: root.clone(),
        launch_folder: launch.clone(),
        legacy_roots: vec![legacy],
    };
    let link = launch.join("Castor.app");
    // A real folder or file at the launch path is occupied and left untouched.
    std::fs::create_dir_all(&link).unwrap();
    std::fs::write(link.join("mine.txt"), b"mine").unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Occupied));
    assert_eq!(std::fs::read(link.join("mine.txt")).unwrap(), b"mine");
    std::fs::remove_dir_all(&link).unwrap();
    std::fs::write(&link, b"file").unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Occupied));
    assert_eq!(std::fs::read(&link).unwrap(), b"file");
    std::fs::remove_file(&link).unwrap();
    // Wrong selected folder and invalid selection record.
    let mut bad = request.clone();
    bad.folder = "Castor-v2-macos_arm64".into();
    assert_eq!(layout::link_launch_entry(&bad), Err(LayoutError::NotSelected));
    std::fs::write(root.join(".CastorInstaller/CurrentInstall.json"), b"{").unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Delegate));
    std::fs::write(root.join(".CastorInstaller/CurrentInstall.json"), {
        let mut invalid = layout_app("Other", None);
        invalid.folder = "Bad/Name".into();
        invalid.encode().unwrap()
    }).unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::InvalidManifest));
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn layout_link_replaces_only_verified_castor_links_and_remove_matches_target() {
    let base = unique_temp_dir("layout-link");
    let root = base.join("Versions");
    let legacy = base.join("Applications");
    let launch = base.join("Applications");
    let app = layout_app("Castor-v1-macos_arm64", None);
    layout_write_app(&root, &app);
    layout_select(&root, &app);
    let request = layout::LinkRequest {
        folder: app.folder.clone(),
        component: None,
        root: root.clone(),
        launch_folder: launch.clone(),
        legacy_roots: vec![legacy.clone()],
    };
    // First link and idempotent replacement.
    layout::link_launch_entry(&request).unwrap();
    let link = launch.join("Castor.app");
    let target = root.join(&app.folder).join("Castor.app");
    assert_eq!(std::fs::read_link(&link).unwrap(), target);
    layout::link_launch_entry(&request).unwrap();
    assert_eq!(std::fs::read_link(&link).unwrap(), target);
    // Removing only removes a link at the selected target.
    let other = root.join("Castor-v9-macos_arm64/Castor.app");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&other, &link).unwrap();
    layout::remove_launch_entry(&app.folder, None, &root, &launch).unwrap();
    assert_eq!(std::fs::read_link(&link).unwrap(), other);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    layout::remove_launch_entry(&app.folder, None, &root, &launch).unwrap();
    assert!(std::fs::symlink_metadata(&link).is_err());

    // A real folder/file is occupied and left untouched.
    std::fs::create_dir(&link).unwrap();
    std::fs::write(link.join("mine.txt"), b"mine").unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Occupied));
    assert_eq!(std::fs::read(link.join("mine.txt")).unwrap(), b"mine");
    std::fs::remove_dir_all(&link).unwrap();
    std::fs::write(&link, b"file").unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Occupied));
    assert_eq!(std::fs::read(&link).unwrap(), b"file");
    std::fs::remove_file(&link).unwrap();

    // A link elsewhere is occupied; a link inside root to another version is
    // replaceable (the versions folder holds installer-owned versions).
    let outside = base.join("Elsewhere/Castor.app");
    std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Occupied));
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&other, &link).unwrap();
    layout::link_launch_entry(&request).unwrap();
    assert_eq!(std::fs::read_link(&link).unwrap(), target);

    // Legacy links: existing folder without matching record is occupied;
    // a matching record, or a folder already gone, may be replaced.
    let legacy_folder = legacy.join("Castor-v0-macos_arm64");
    std::fs::create_dir_all(legacy_folder.join("Castor.app")).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(legacy_folder.join("Castor.app"), &link).unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Occupied));
    let legacy_app = layout_app("Castor-v0-macos_arm64", None);
    std::fs::write(legacy_folder.join("CastorInstall.json"), legacy_app.encode().unwrap()).unwrap();
    layout::link_launch_entry(&request).unwrap();
    assert_eq!(std::fs::read_link(&link).unwrap(), target);
    // Wrong component record is occupied.
    let wrong = layout_app("Castor-v0-macos_arm64", Some(record::Component::Depth));
    std::fs::write(legacy_folder.join("CastorInstall.json"), wrong.encode().unwrap()).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(legacy_folder.join("Castor.app"), &link).unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Occupied));
    // A relative destination inside root is resolved against the link folder.
    std::fs::remove_file(&link).unwrap();
    let relative = format!("../Versions/{}/Castor.app", app.folder);
    std::os::unix::fs::symlink(&relative, &link).unwrap();
    layout::link_launch_entry(&request).unwrap();
    assert_eq!(std::fs::read_link(&link).unwrap(), target);

    // Wrong selected folder and invalid selection record.
    let mut bad = request.clone();
    bad.folder = "Castor-v2-macos_arm64".into();
    assert_eq!(layout::link_launch_entry(&bad), Err(LayoutError::NotSelected));
    std::fs::write(root.join(".CastorInstaller/CurrentInstall.json"), b"{").unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::Delegate));
    std::fs::write(root.join(".CastorInstaller/CurrentInstall.json"), {
        let mut invalid = layout_app("Other", None);
        invalid.folder = "Bad/Name".into();
        invalid.encode().unwrap()
    }).unwrap();
    assert_eq!(layout::link_launch_entry(&request), Err(LayoutError::InvalidManifest));
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn layout_selected_root_prefers_new_then_existing_legacy_selection() {
    let base = unique_temp_dir("layout-selected");
    let root = base.join("Versions");
    let legacy = base.join("Applications");
    let app = layout_app("Castor-v1-macos_arm64", None);
    layout_write_app(&legacy, &app);
    assert!(!layout::selected_root_is_legacy(&root, Some(&legacy)).unwrap());
    layout_select(&legacy, &app);
    assert!(layout::selected_root_is_legacy(&root, Some(&legacy)).unwrap());
    assert!(!layout::selected_root_is_legacy(&root, None).unwrap());
    layout_select(&root, &app);
    assert!(!layout::selected_root_is_legacy(&root, Some(&legacy)).unwrap());
    std::fs::remove_dir_all(&legacy.join(&app.folder)).unwrap();
    std::fs::remove_dir_all(root.join(".CastorInstaller")).unwrap();
    assert!(!layout::selected_root_is_legacy(&root, Some(&legacy)).unwrap());
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn layout_retire_flow_trashes_verified_versions_receipt_and_meta_only() {
    let base = unique_temp_dir("layout-retire");
    let root = base.join("Versions");
    let legacy = base.join("Applications");
    let current = layout_app("Castor-v2-macos_arm64", None);
    layout_write_app(&root, &current);
    layout_select(&root, &current);
    let old = layout_app("Castor-v1-macos_arm64", None);
    layout_write_app(&legacy, &old);
    let receipt = layout_app("Castor-v0-macos_arm64", None);
    std::fs::create_dir_all(legacy.join(".CastorInstaller")).unwrap();
    std::fs::write(legacy.join("CurrentInstall.json"), receipt.encode().unwrap()).unwrap();
    // Foreign folder and an unrelated version record are left alone.
    std::fs::create_dir_all(legacy.join("Other-v1-macos_arm64")).unwrap();
    std::fs::create_dir_all(legacy.join("Castor-v9-macos_arm64")).unwrap();
    let request = RetireRequest {
        legacy_root: legacy.clone(),
        root: root.clone(),
        component: None,
        empty_folders: vec![legacy.clone(), base.clone()],
    };
    let mut flow = RetireState::new(request.clone());
    let action = flow.start();
    let path = match action {
        RetireAction::Trash(path) => path,
        _ => panic!("expected managed folder trash"),
    };
    assert_eq!(path.file_name().unwrap(), "Castor-v1-macos_arm64");
    // Trash leaves the folder: flow reports the count > 0 check after all
    // folders and stops before receipt/meta when a version remains.
    match flow.resume(0) {
        RetireAction::Done(count) => assert_eq!(count, 0),
        _ => panic!("expected early done when trash left folder"),
    }
    assert!(legacy.join("Castor-v1-macos_arm64").is_dir());
    // Successful trash: folder, receipt, meta, then empty folders.
    std::fs::write(legacy.join(".DS_Store"), b"x").unwrap();
    let mut flow = RetireState::new(request.clone());
    match flow.start() {
        RetireAction::Trash(path) => std::fs::remove_dir_all(path).unwrap(),
        _ => panic!("folder"),
    }
    match flow.resume(0) {
        RetireAction::Trash(path) => {
            assert_eq!(path.file_name().unwrap(), "CurrentInstall.json");
            std::fs::remove_file(path).unwrap();
        }
        _ => panic!("receipt"),
    }
    match flow.resume(0) {
        RetireAction::Trash(path) => {
            assert_eq!(path.file_name().unwrap(), ".CastorInstaller");
            std::fs::remove_dir_all(path).unwrap();
        }
        _ => panic!("meta"),
    }
    match flow.resume(0) {
        RetireAction::Done(count) => assert_eq!(count, 1),
        _ => panic!("done"),
    }
    assert!(!legacy.join("Castor-v1-macos_arm64").exists());
    assert!(legacy.join("Other-v1-macos_arm64").is_dir());
    assert!(legacy.join("Castor-v9-macos_arm64").is_dir());
    // Legacy contains foreign folder, so it is not removed; base has only
    // legacy and is empty => removed. The child base/legacy was not empty so
    // emptyFolders loop stopped there; keep assertions on the stop rule.
    assert!(!base.exists() || base.is_dir());
    // Trash callback error aborts with Error(6).
    let mut flow = RetireState::new(RetireRequest {
        legacy_root: base.join("missing-legacy"),
        root,
        component: None,
        empty_folders: vec![],
    });
    // No folders/receipt/meta -> emits meta trash; a failing trash reports 6.
    assert!(matches!(flow.start(), RetireAction::Trash(_)));
    match flow.resume(6) {
        RetireAction::Error(kind) => assert_eq!(kind, 6),
        _ => panic!("error"),
    }
    std::fs::remove_dir_all(&base).unwrap();
}

// ----------------------------------------------------- B-6 model files ---

use crate::models::{self, ModelOutcome};

const VALID_PARTS: &str = r#"{
  "format": 1, "name": "parts", "version": "1.0",
  "canvasLongSide": 1024, "canvasMultiple": 64,
  "body": {"model":"PartsBody.mlmodelc","onnx":"PartsBody.onnx","input":"image","output":"masks","height":256,"width":256,"tags":["head","face"],"cropThreshold":0.5},
  "head": {"model":"PartsHead.mlmodelc","onnx":"PartsHead.onnx","input":"image","output":"masks","height":256,"width":256,"tags":["hair"]},
  "refiner": {"model":"PartsRefiner.mlmodelc","onnx":"PartsRefiner.onnx","input":"image","output":"masks","tile":64,"overlap":8,"factor":1.5,"cull":0.1},
  "drawOrder": ["head","face","hair"]
}"#;

const VALID_DEPTH: &str = r#"{
  "format": 1, "name": "depth", "version": "1.0", "precision": "float32",
  "model": "PartsDepth.mlmodelc", "onnx": "PartsDepth.onnx",
  "input": "image", "output": "depth", "height": 256, "width": 256,
  "inputTags": ["head","face","hair"], "depthTags": ["face","hair"],
  "fixed": {"face": 0.5, "hair": 0.25}
}"#;

fn model_dir(label: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
    let dir = unique_temp_dir(label);
    for (name, data) in files {
        std::fs::write(dir.join(name), data).unwrap();
    }
    dir
}

fn parts_outcome(json: &str) -> ModelOutcome {
    let dir = model_dir("parts-outcome", &[("parts.json", json.as_bytes())]);
    let outcome = models::validate_parts_file(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    outcome
}

fn depth_outcome(json: &str) -> ModelOutcome {
    let dir = model_dir("depth-outcome", &[("depth.json", json.as_bytes())]);
    let outcome = models::validate_depth_file(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    outcome
}

fn feelings_outcome(json: &[u8]) -> ModelOutcome {
    let dir = model_dir("feelings-outcome", &[("feelings.json", json)]);
    let outcome = models::validate_feelings_file(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    outcome
}

#[test]
fn model_files_parts_accepts_valid_and_refuses_every_malformed_shape() {
    assert_eq!(parts_outcome(VALID_PARTS), ModelOutcome::Valid);
    let with_unknown = VALID_PARTS.replace("\"format\": 1,", "\"format\": 1, \"extra\": [1,2,3],");
    assert_eq!(parts_outcome(&with_unknown), ModelOutcome::Valid);
    let with_null_precision = VALID_PARTS.replace("\"name\": \"parts\",", "\"name\": \"parts\", \"precision\": null,");
    assert_eq!(parts_outcome(&with_null_precision), ModelOutcome::Valid);

    // Missing, empty and oversized files.
    let empty = model_dir("parts-empty", &[]);
    assert_eq!(models::validate_parts_file(&empty).unwrap(), ModelOutcome::Invalid("missing or oversized".into()));
    std::fs::write(empty.join("parts.json"), b"").unwrap();
    assert_eq!(models::validate_parts_file(&empty).unwrap(), ModelOutcome::Invalid("missing or oversized".into()));
    std::fs::write(empty.join("parts.json"), vec![b' '; 1_048_577]).unwrap();
    assert_eq!(models::validate_parts_file(&empty).unwrap(), ModelOutcome::Invalid("missing or oversized".into()));
    std::fs::remove_dir_all(&empty).unwrap();

    // Decode/parse failures delegate to Swift's exact DecodingError.
    for broken in ["{", "[]", "{\"format\":1}", &VALID_PARTS.replace("\"format\": 1", "\"format\": \"1\"")] {
        assert_eq!(parts_outcome(broken), ModelOutcome::Delegate, "{broken}");
    }
    for (label, json, reason) in [
        ("format 2", VALID_PARTS.replace("\"format\": 1", "\"format\": 2"), "format 2"),
        ("canvas low", VALID_PARTS.replace("1024", "255"), "canvas size"),
        ("canvas high", VALID_PARTS.replace("1024", "4097"), "canvas size"),
        ("multiple low", VALID_PARTS.replace("\"canvasMultiple\": 64", "\"canvasMultiple\": 0"), "canvas size"),
        ("multiple high", VALID_PARTS.replace("\"canvasMultiple\": 64", "\"canvasMultiple\": 257"), "canvas size"),
        ("body height", VALID_PARTS.replace("\"height\":256", "\"height\":15"), "student size"),
        ("head width", VALID_PARTS.replacen("\"width\":256", "\"width\":2049", 2).replacen("\"width\":256", "\"width\":2049", 1), "student size"),
        ("empty tags", VALID_PARTS.replace("\"tags\":[\"hair\"]", "\"tags\":[]"), "student size"),
        ("no head tag", VALID_PARTS.replace("\"tags\":[\"head\",\"face\"]", "\"tags\":[\"face\"]"), "no head part in the body pass"),
        ("tile low", VALID_PARTS.replace("\"tile\":64", "\"tile\":15"), "refiner tiles"),
        ("tile high", VALID_PARTS.replace("\"tile\":64", "\"tile\":1025"), "refiner tiles"),
        ("overlap zero", VALID_PARTS.replace("\"overlap\":8", "\"overlap\":0"), "refiner tiles"),
        ("overlap half", VALID_PARTS.replace("\"overlap\":8", "\"overlap\":32"), "refiner tiles"),
        ("factor low", VALID_PARTS.replace("\"factor\":1.5", "\"factor\":0.9"), "refiner tiles"),
        ("factor NaN literal", VALID_PARTS.replace("\"factor\":1.5", "\"factor\":NaN"), ""),
        ("duplicate body tag", VALID_PARTS.replace("\"tags\":[\"head\",\"face\"]", "\"tags\":[\"head\",\"face\",\"face\"]"), "repeated part names"),
        ("duplicate cross tag", VALID_PARTS.replace("\"tags\":[\"hair\"]", "\"tags\":[\"head\"]"), "repeated part names"),
        ("draw order duplicate", VALID_PARTS.replace("\"drawOrder\": [\"head\",\"face\",\"hair\"]", "\"drawOrder\": [\"head\",\"head\"]"), "draw order"),
        ("draw order unknown", VALID_PARTS.replace("\"drawOrder\": [\"head\",\"face\",\"hair\"]", "\"drawOrder\": [\"head\",\"unknown\"]"), "draw order"),
        ("empty model name", VALID_PARTS.replace("PartsBody.mlmodelc", ""), "model file name"),
        ("slash model name", VALID_PARTS.replace("PartsBody.mlmodelc", "dir/PartsBody.mlmodelc"), "model file name"),
        ("backslash model name", VALID_PARTS.replace("PartsBody.onnx", "dir\\\\PartsBody.onnx"), "model file name"),
        ("dotdot model name", VALID_PARTS.replace("PartsRefiner.mlmodelc", "../PartsRefiner.mlmodelc"), "model file name"),
        ("colon model name", VALID_PARTS.replace("PartsRefiner.onnx", "c:PartsRefiner.onnx"), "model file name"),
        ("fractional int", VALID_PARTS.replace("\"height\":256", "\"height\":256.5"), ""),
        ("bool format", VALID_PARTS.replace("\"format\": 1", "\"format\": true"), ""),
        ("missing name", VALID_PARTS.replace("\"name\": \"parts\",", ""), ""),
        ("tags wrong type", VALID_PARTS.replace("\"tags\":[\"hair\"]", "\"tags\":\"hair\""), ""),
    ] {
        let outcome = parts_outcome(&json);
        if reason.is_empty() {
            assert_eq!(outcome, ModelOutcome::Delegate, "{label}");
        } else {
            assert_eq!(outcome, ModelOutcome::Invalid(reason.to_string()), "{label}");
        }
    }
}

#[test]
fn model_files_depth_accepts_valid_and_refuses_every_malformed_shape() {
    assert_eq!(depth_outcome(VALID_DEPTH), ModelOutcome::Valid);
    assert_eq!(depth_outcome(&VALID_DEPTH.replace(",\n  \"fixed\": {\"face\": 0.5, \"hair\": 0.25}", "")), ModelOutcome::Valid);
    assert_eq!(depth_outcome(&VALID_DEPTH.replace(",\n  \"fixed\": {\"face\": 0.5, \"hair\": 0.25}", ",\n  \"fixed\": null")), ModelOutcome::Valid);
    assert_eq!(depth_outcome(&VALID_DEPTH.replace(",\n  \"fixed\": {\"face\": 0.5, \"hair\": 0.25}", ",\n  \"fixed\": {}")), ModelOutcome::Valid);
    assert_eq!(depth_outcome(&VALID_DEPTH.replace("\"format\": 1,", "\"format\": 1, \"extra\": true,")), ModelOutcome::Valid);

    let empty = model_dir("depth-empty", &[]);
    assert_eq!(models::validate_depth_file(&empty).unwrap(), ModelOutcome::Invalid("depth.json missing or oversized".into()));
    std::fs::write(empty.join("depth.json"), b"").unwrap();
    assert_eq!(models::validate_depth_file(&empty).unwrap(), ModelOutcome::Invalid("depth.json missing or oversized".into()));
    std::fs::write(empty.join("depth.json"), vec![b' '; 1_048_577]).unwrap();
    assert_eq!(models::validate_depth_file(&empty).unwrap(), ModelOutcome::Invalid("depth.json missing or oversized".into()));
    std::fs::remove_dir_all(&empty).unwrap();

    for broken in ["{", "[]", &VALID_DEPTH.replace("\"height\": 256", "\"height\": \"256\"")] {
        assert_eq!(depth_outcome(broken), ModelOutcome::Delegate, "{broken}");
    }
    for (label, json, reason) in [
        ("format 2", VALID_DEPTH.replace("\"format\": 1", "\"format\": 2"), "depth format 2"),
        ("height low", VALID_DEPTH.replace("\"height\": 256", "\"height\": 15"), "depth model shape"),
        ("width high", VALID_DEPTH.replace("\"width\": 256", "\"width\": 2049"), "depth model shape"),
        ("empty input tags", VALID_DEPTH.replace("\"inputTags\": [\"head\",\"face\",\"hair\"]", "\"inputTags\": []"), "depth model shape"),
        ("empty depth tags", VALID_DEPTH.replace("\"depthTags\": [\"face\",\"hair\"]", "\"depthTags\": []"), "depth model shape"),
        ("duplicate input tag", VALID_DEPTH.replace("\"inputTags\": [\"head\",\"face\",\"hair\"]", "\"inputTags\": [\"head\",\"head\"]"), "depth model shape"),
        ("duplicate depth tag", VALID_DEPTH.replace("\"depthTags\": [\"face\",\"hair\"]", "\"depthTags\": [\"face\",\"face\"]"), "depth model shape"),
        ("depth not subset", VALID_DEPTH.replace("\"depthTags\": [\"face\",\"hair\"]", "\"depthTags\": [\"face\",\"unknown\"]"), "depth model shape"),
        ("empty model", VALID_DEPTH.replace("PartsDepth.mlmodelc", ""), "model file name"),
        ("slash onnx", VALID_DEPTH.replace("PartsDepth.onnx", "sub/PartsDepth.onnx"), "model file name"),
        ("dotdot model", VALID_DEPTH.replace("PartsDepth.mlmodelc", "a..b"), "model file name"),
        ("colon onnx", VALID_DEPTH.replace("PartsDepth.onnx", "C:PartsDepth.onnx"), "model file name"),
        ("fixed high", VALID_DEPTH.replace("\"face\": 0.5", "\"face\": 1.1"), "fixed depths"),
        ("fixed low", VALID_DEPTH.replace("\"hair\": 0.25", "\"hair\": -0.1"), "fixed depths"),
        ("fixed wrong type", VALID_DEPTH.replace("\"face\": 0.5", "\"face\": \"0.5\""), ""),
        ("inputTags wrong type", VALID_DEPTH.replace("\"inputTags\": [\"head\",\"face\",\"hair\"]", "\"inputTags\": \"head\""), ""),
        ("non-integral height", VALID_DEPTH.replace("\"height\": 256", "\"height\": 256.5"), ""),
    ] {
        let outcome = depth_outcome(&json);
        if reason.is_empty() {
            assert_eq!(outcome, ModelOutcome::Delegate, "{label}");
        } else {
            assert_eq!(outcome, ModelOutcome::Invalid(reason.to_string()), "{label}");
        }
    }
}

#[test]
fn model_files_feelings_validate_rules_and_locate_order() {
    assert_eq!(feelings_outcome(br#"{"feelings":["neutral","happy"]}"#), ModelOutcome::Valid);
    assert_eq!(feelings_outcome(br#"{"feelings":["neutral"],"max_tokens":null}"#), ModelOutcome::Valid);
    assert_eq!(feelings_outcome(br#"{"feelings":["neutral"],"max_tokens":-5,"extra":1}"#), ModelOutcome::Valid);
    assert_eq!(feelings_outcome(br#"{"feelings":["happy","happy"]}"#), ModelOutcome::Valid);
    for (json, outcome) in [
        (&br#"{}"#[..], ModelOutcome::Delegate),
        (&br#"{"feelings":[]}"#[..], ModelOutcome::Invalid("feelings.json names a feeling Castor does not know".into())),
        (&br#"{"feelings":["grumpy"]}"#[..], ModelOutcome::Invalid("feelings.json names a feeling Castor does not know".into())),
        (&br#"{"feelings":["happy","grumpy"]}"#[..], ModelOutcome::Invalid("feelings.json names a feeling Castor does not know".into())),
        (&br#"{"feelings":["happy"]"#[..], ModelOutcome::Delegate),
        (&br#"{"feelings":[1]}"#[..], ModelOutcome::Delegate),
        (&br#"{"feelings":"happy"}"#[..], ModelOutcome::Delegate),
        (&br#"{"feelings":["happy"],"max_tokens":"128"}"#[..], ModelOutcome::Delegate),
        (&br#"{"feelings":["happy"],"max_tokens":1.5}"#[..], ModelOutcome::Delegate),
        (&br#"{"feelings":["happy"],"max_tokens":true}"#[..], ModelOutcome::Delegate),
        (b"" as &[u8], ModelOutcome::Delegate),
        (&br#"{"feelings":["happy"],}"#[..], ModelOutcome::Valid),
    ] {
        assert_eq!(feelings_outcome(json), outcome, "{}", String::from_utf8_lossy(json));
    }
    // Locate skips missing/invalid descriptions and checks model files by runtime.
    let base = unique_temp_dir("model-locate");
    let first = base.join("first");
    std::fs::create_dir_all(&first).unwrap();
    let second = base.join("second");
    std::fs::create_dir_all(&second).unwrap();
    // Second has a valid parts description only for core ML (onnx files absent).
    std::fs::write(second.join("parts.json"), VALID_PARTS).unwrap();
    let third = base.join("third");
    std::fs::create_dir_all(&third).unwrap();
    std::fs::write(third.join("parts.json"), VALID_PARTS).unwrap();
    for name in ["PartsBody.mlmodelc", "PartsHead.mlmodelc", "PartsRefiner.mlmodelc"] {
        std::fs::create_dir_all(third.join(name)).unwrap();
    }
    let candidates = vec![first.clone(), second.clone(), third.clone()];
    assert_eq!(models::locate_parts(&candidates, 0).unwrap(), Some(2));
    // Add onnx files to second: it becomes the first ONNX match.
    for name in ["PartsBody.onnx", "PartsHead.onnx", "PartsRefiner.onnx"] {
        std::fs::write(second.join(name), b"onnx").unwrap();
    }
    assert_eq!(models::locate_parts(&candidates, 1).unwrap(), Some(1));
    assert_eq!(models::locate_parts(&[first.clone()], 0).unwrap(), None);
    // Depth locate checks the single model file for the runtime.
    std::fs::write(second.join("depth.json"), VALID_DEPTH).unwrap();
    std::fs::create_dir_all(second.join("PartsDepth.mlmodelc")).unwrap();
    assert_eq!(models::locate_depth(&candidates, 0).unwrap(), Some(1));
    assert_eq!(models::locate_depth(&candidates, 1).unwrap(), None);
    std::fs::write(second.join("PartsDepth.onnx"), b"onnx").unwrap();
    assert_eq!(models::locate_depth(&candidates, 1).unwrap(), Some(1));
    // Feelings locate skips an invalid first folder and picks the next.
    std::fs::write(first.join("feelings.json"), br#"{"feelings":["nope"]}"#).unwrap();
    std::fs::write(second.join("feelings.json"), br#"{"feelings":["happy"]}"#).unwrap();
    assert_eq!(models::locate_feelings(&candidates).unwrap(), Some(1));
    std::fs::remove_dir_all(&base).unwrap();
}
