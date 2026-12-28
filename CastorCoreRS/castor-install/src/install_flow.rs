//! B-3 install flow: the step state machine behind `DesktopInstaller.install`,
//! `pruneOldVersions` and `uninstall`.
//!
//! Rust owns every decision and every local file operation (selection records,
//! staging, copying, fingerprinting, modes, durable selection writes, cleanup).
//! Swift performs only the network download, extraction (its `extract`
//! callback), stamping, progress UI and Trash callback; after every action the
//! Swift wrapper checks cancellation before replying. Actions are encoded in
//! one versioned `CACT` blob so the C ABI stays small.
//!
//! Safety invariants:
//! - the current selection is untouched until the new version is complete,
//!   validated, stamped, fingerprinted and moved into place;
//! - selection records are written with temp file + fsync + rename;
//! - staging work is removed by a drop guard on every error, abort or panic;
//! - files outside the managed target/selection/stage are never deleted;
//! - mutating entry points require Swift's `InstallLockHeld` proof.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use castor_format::json::JsonValue;

use crate::archive::{self, ZipPlatform};
use crate::fsutil::{self, DurableError};
use crate::hash;
use crate::json_support as js;
use crate::limits::{self, KernelError, MAX_PATH_BYTES};
use crate::package;
use crate::record::{self, Component, InstalledApp, RecordError};

pub const ACTION_MAGIC: &[u8; 4] = b"CACT";
pub const ACTION_VERSION: u32 = 1;

pub const ACTION_DONE_INSTALL: u8 = 1;
pub const ACTION_DONE_COUNT: u8 = 2;
pub const ACTION_DONE_VOID: u8 = 3;
pub const ACTION_DONE_SELECTED: u8 = 4;
pub const ACTION_DONE_BOOL: u8 = 5;
pub const ACTION_ERROR: u8 = 6;
pub const ACTION_CANCELLED: u8 = 7;
pub const ACTION_CHECK_CANCELLATION: u8 = 8;
pub const ACTION_DOWNLOAD: u8 = 9;
pub const ACTION_EXTRACT: u8 = 10;
pub const ACTION_STAMP: u8 = 11;
pub const ACTION_PROGRESS: u8 = 12;
pub const ACTION_VALIDATE_ZIP: u8 = 13;
pub const ACTION_TRASH: u8 = 14;
pub const ACTION_DELEGATE: u8 = 15;

pub const ERROR_INVALID_MANIFEST: u8 = 0;
pub const ERROR_INTEGRITY: u8 = 1;
pub const ERROR_MISSING_APP: u8 = 2;
pub const ERROR_EXISTING: u8 = 3;
pub const ERROR_BUSY: u8 = 4;
pub const ERROR_ZIP_INVALID: u8 = 5;
pub const ERROR_CALLBACK: u8 = 6;
pub const ERROR_NOT_SELECTED: u8 = 7;
pub const ERROR_OCCUPIED: u8 = 8;

pub const PROGRESS_DOWNLOADING: u8 = 0;
pub const PROGRESS_VERIFYING: u8 = 1;
pub const PROGRESS_EXTRACTING: u8 = 2;
pub const PROGRESS_REUSING: u8 = 3;
pub const PROGRESS_FINISHING: u8 = 4;
/// Swift calls `progress(.downloading(received: total, total: total))` then
/// `progress(.verifying)` (the two notifications at the end of `fetch`).
pub const PROGRESS_FETCH_COMPLETE: u8 = 5;

/// Event codes Swift passes when resuming a flow.
pub const EVENT_OK: u32 = 0;
pub const EVENT_CANCELLED: u32 = 1;
pub const EVENT_URL_CANCELLED: u32 = 2;
pub const EVENT_DOWNLOAD_FAILED_0: u32 = 3;
pub const EVENT_DOWNLOAD_FAILED_HTTP: u32 = 4;
pub const EVENT_URL_FAILURE: u32 = 5;
pub const EVENT_OTHER_ERROR: u32 = 6;

/// One step the Swift host must perform. Blobs are `CACT` v1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    DoneInstall(InstalledApp),
    DoneCount(u64),
    DoneVoid,
    DoneSelected(Option<InstalledApp>),
    DoneBool(bool),
    Error(u8),
    Cancelled,
    CheckCancellation,
    Download { url: String, destination: PathBuf },
    Extract { archive: PathBuf, destination: PathBuf },
    Stamp { path: PathBuf },
    Progress { code: u8, received: i64, total: i64 },
    ValidateZip { archive: PathBuf, platform: String, component: u8 },
    Trash(PathBuf),
    Delegate,
}

struct BlobWriter {
    bytes: Vec<u8>,
}

impl BlobWriter {
    fn new(tag: u8, capacity: usize) -> Result<Self, KernelError> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(9usize.checked_add(capacity).ok_or(KernelError::Allocation)?)
            .map_err(|_| KernelError::Allocation)?;
        bytes.extend_from_slice(ACTION_MAGIC);
        bytes.extend_from_slice(&ACTION_VERSION.to_le_bytes());
        bytes.push(tag);
        Ok(Self { bytes })
    }
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }
    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
    fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
    fn i64(&mut self, value: i64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
    fn text(&mut self, text: &str) -> Result<(), KernelError> {
        let length = u32::try_from(text.len()).map_err(|_| KernelError::Limit("action text"))?;
        self.u32(length);
        self.bytes.extend_from_slice(text.as_bytes());
        Ok(())
    }
    fn path(&mut self, path: &Path) -> Result<(), KernelError> {
        let text = path_text(path)?;
        self.text(&text)
    }
}

fn path_text(path: &Path) -> Result<String, KernelError> {
    let text = path.to_str().ok_or(KernelError::InvalidArgument)?;
    if text.is_empty() {
        return Err(KernelError::InvalidArgument);
    }
    Ok(text.to_string())
}

impl Action {
    pub fn encode(&self) -> Result<Vec<u8>, KernelError> {
        let capacity = match self {
            Action::DoneInstall(app) => app.files.as_ref().map(|f| f.len() * 80).unwrap_or(128),
            Action::Download { url, destination } => url.len() + destination.as_os_str().len() + 16,
            Action::Extract { archive, destination } => {
                archive.as_os_str().len() + destination.as_os_str().len() + 16
            }
            Action::Stamp { path } | Action::Trash(path) => path.as_os_str().len() + 8,
            Action::ValidateZip { archive, platform, .. } => {
                archive.as_os_str().len() + platform.len() + 16
            }
            _ => 32,
        };
        match self {
            Action::DoneInstall(app) => {
                let encoded = app.encode().map_err(|_| KernelError::Allocation)?;
                let mut writer = BlobWriter::new(ACTION_DONE_INSTALL, encoded.len() + 8)?;
                writer.u32(u32::try_from(encoded.len()).map_err(|_| KernelError::Limit("record"))?);
                writer.bytes.extend_from_slice(&encoded);
                Ok(writer.bytes)
            }
            Action::DoneCount(count) => {
                let mut w = BlobWriter::new(ACTION_DONE_COUNT, 8)?;
                w.u64(*count);
                Ok(w.bytes)
            }
            Action::DoneVoid => Ok(BlobWriter::new(ACTION_DONE_VOID, 0)?.bytes),
            Action::DoneSelected(app) => {
                let encoded = match app {
                    Some(app) => Some(app.encode().map_err(|_| KernelError::Allocation)?),
                    None => None,
                };
                let length = encoded.as_ref().map(|v| v.len()).unwrap_or(0);
                let mut w = BlobWriter::new(ACTION_DONE_SELECTED, length + 8)?;
                w.u8(if encoded.is_some() { 1 } else { 0 });
                if let Some(bytes) = encoded {
                    w.u32(u32::try_from(bytes.len()).map_err(|_| KernelError::Limit("record"))?);
                    w.bytes.extend_from_slice(&bytes);
                }
                Ok(w.bytes)
            }
            Action::DoneBool(value) => {
                let mut w = BlobWriter::new(ACTION_DONE_BOOL, 1)?;
                w.u8(if *value { 1 } else { 0 });
                Ok(w.bytes)
            }
            Action::Error(kind) => {
                let mut w = BlobWriter::new(ACTION_ERROR, 1)?;
                w.u8(*kind);
                Ok(w.bytes)
            }
            Action::Cancelled => Ok(BlobWriter::new(ACTION_CANCELLED, 0)?.bytes),
            Action::CheckCancellation => Ok(BlobWriter::new(ACTION_CHECK_CANCELLATION, 0)?.bytes),
            Action::Download { url, destination } => {
                let mut w = BlobWriter::new(ACTION_DOWNLOAD, capacity)?;
                w.text(url)?;
                w.path(destination)?;
                Ok(w.bytes)
            }
            Action::Extract { archive, destination } => {
                let mut w = BlobWriter::new(ACTION_EXTRACT, capacity)?;
                w.path(archive)?;
                w.path(destination)?;
                Ok(w.bytes)
            }
            Action::Stamp { path } => {
                let mut w = BlobWriter::new(ACTION_STAMP, capacity)?;
                w.path(path)?;
                Ok(w.bytes)
            }
            Action::Progress { code, received, total } => {
                let mut w = BlobWriter::new(ACTION_PROGRESS, 17)?;
                w.u8(*code);
                w.i64(*received);
                w.i64(*total);
                Ok(w.bytes)
            }
            Action::ValidateZip { archive, platform, component } => {
                let mut w = BlobWriter::new(ACTION_VALIDATE_ZIP, capacity)?;
                w.path(archive)?;
                w.text(platform)?;
                w.u8(*component);
                Ok(w.bytes)
            }
            Action::Trash(path) => {
                let mut w = BlobWriter::new(ACTION_TRASH, capacity)?;
                w.path(path)?;
                Ok(w.bytes)
            }
            Action::Delegate => Ok(BlobWriter::new(ACTION_DELEGATE, 0)?.bytes),
        }
    }
}

// ------------------------------------------------------------ requests ---

#[derive(Debug, Clone)]
pub struct UpdateFile {
    pub asset: String,
    pub sha256: String,
    pub bytes: i64,
}

#[derive(Debug, Clone)]
pub struct RequestAsset {
    pub name: String,
    pub url: String,
    pub size: i64,
}

#[derive(Debug, Clone)]
pub struct InstallRequest {
    pub root: PathBuf,
    pub platform: String,
    pub component: Option<Component>,
    pub repair: bool,
    pub manifest_version: String,
    pub package_asset: String,
    pub package_sha256: String,
    pub package_bytes: i64,
    pub package_url: Option<String>,
    pub package_inventory: Option<UpdateFile>,
    pub package_patch: Option<UpdateFile>,
    pub release_tag: String,
    pub release_draft: bool,
    pub release_prerelease: bool,
    pub release_assets: Vec<RequestAsset>,
    pub resolved_url: String,
}

fn parse_update_file(value: &JsonValue) -> Result<UpdateFile, ()> {
    if !matches!(value, JsonValue::Object(_)) {
        return Err(());
    }
    Ok(UpdateFile {
        asset: js::required_string(value, "asset")?,
        sha256: js::required_string(value, "sha256")?,
        bytes: js::required_i64(value, "bytes")?,
    })
}

fn parse_optional_update_file(value: &JsonValue, key: &str) -> Result<Option<UpdateFile>, ()> {
    match js::get(value, key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(item) => Ok(Some(parse_update_file(item)?)),
    }
}

pub fn parse_install_request(data: &[u8]) -> Result<InstallRequest, KernelError> {
    if data.len() > 8 * 1024 * 1024 {
        return Err(KernelError::Limit("install request bytes"));
    }
    let value = js::parse(data).map_err(|_| KernelError::InvalidArgument)?;
    if !matches!(value, JsonValue::Object(_)) {
        return Err(KernelError::InvalidArgument);
    }
    let root_text = js::required_string(&value, "root").map_err(|_| KernelError::InvalidArgument)?;
    if root_text.is_empty() || root_text.len() > MAX_PATH_BYTES * 1024 {
        return Err(KernelError::InvalidArgument);
    }
    #[cfg(unix)]
    let root = {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(root_text.as_bytes()))
    };
    #[cfg(not(unix))]
    let root = PathBuf::from(&root_text);

    let platform = js::required_string(&value, "platform").map_err(|_| KernelError::InvalidArgument)?;
    if !record::platform_valid(&platform) {
        return Err(KernelError::InvalidArgument);
    }
    let component_code = js::required_u64(&value, "component").map_err(|_| KernelError::InvalidArgument)?;
    let component = if component_code <= 4 {
        Component::from_code(component_code as u8).ok_or(KernelError::InvalidArgument)?
    } else {
        return Err(KernelError::InvalidArgument);
    };
    let repair = js::required_bool(&value, "repair").map_err(|_| KernelError::InvalidArgument)?;
    let manifest_version =
        js::required_string(&value, "manifest_version").map_err(|_| KernelError::InvalidArgument)?;
    let package = js::required_object(&value, "package").map_err(|_| KernelError::InvalidArgument)?;
    let package_asset =
        js::required_string(package, "asset").map_err(|_| KernelError::InvalidArgument)?;
    let package_sha256 =
        js::required_string(package, "sha256").map_err(|_| KernelError::InvalidArgument)?;
    let package_bytes = js::required_i64(package, "bytes").map_err(|_| KernelError::InvalidArgument)?;
    let package_url =
        js::optional_string(package, "url").map_err(|_| KernelError::InvalidArgument)?;
    let package_inventory = parse_optional_update_file(package, "inventory")
        .map_err(|_| KernelError::InvalidArgument)?;
    let package_patch =
        parse_optional_update_file(package, "patch").map_err(|_| KernelError::InvalidArgument)?;
    let release = js::required_object(&value, "release").map_err(|_| KernelError::InvalidArgument)?;
    let release_tag =
        js::required_string(release, "tag_name").map_err(|_| KernelError::InvalidArgument)?;
    let release_draft =
        js::required_bool(release, "draft").map_err(|_| KernelError::InvalidArgument)?;
    let release_prerelease =
        js::required_bool(release, "prerelease").map_err(|_| KernelError::InvalidArgument)?;
    let asset_values =
        js::required_array(release, "assets").map_err(|_| KernelError::InvalidArgument)?;
    if asset_values.len() > limits::MAX_RELEASE_ASSETS {
        return Err(KernelError::Limit("release assets"));
    }
    let mut release_assets: Vec<RequestAsset> = Vec::new();
    release_assets
        .try_reserve_exact(asset_values.len())
        .map_err(|_| KernelError::Allocation)?;
    for asset in asset_values {
        if !matches!(asset, JsonValue::Object(_)) {
            return Err(KernelError::InvalidArgument);
        }
        release_assets.push(RequestAsset {
            name: js::required_string(asset, "name").map_err(|_| KernelError::InvalidArgument)?,
            url: js::required_string(asset, "url").map_err(|_| KernelError::InvalidArgument)?,
            size: js::required_i64(asset, "size").map_err(|_| KernelError::InvalidArgument)?,
        });
    }
    let resolved_url =
        js::required_string(&value, "resolved_url").map_err(|_| KernelError::InvalidArgument)?;
    Ok(InstallRequest {
        root,
        platform,
        component,
        repair,
        manifest_version,
        package_asset,
        package_sha256,
        package_bytes,
        package_url,
        package_inventory,
        package_patch,
        release_tag,
        release_draft,
        release_prerelease,
        release_assets,
        resolved_url,
    })
}

fn valid_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn checked_update_file(
    request: &InstallRequest,
    file: Option<&UpdateFile>,
    expected_name: &str,
    limit: i64,
) -> Option<(UpdateFile, String)> {
    let file = file?;
    if file.asset != expected_name || !valid_sha256(&file.sha256) || file.bytes <= 0 || file.bytes >= limit {
        return None;
    }
    let mut matching = 0usize;
    let mut matched: Option<&RequestAsset> = None;
    for asset in &request.release_assets {
        if asset.name == file.asset {
            matching += 1;
            if matching == 1 {
                matched = Some(asset);
            }
        }
    }
    if matching != 1 {
        return None;
    }
    let asset = matched?;
    if asset.size != file.bytes {
        return None;
    }
    match package::release_url_matches(&asset.url, &request.release_tag, &file.asset) {
        Ok(true) => Some((file.clone(), asset.url.clone())),
        _ => None,
    }
}

fn update_files(request: &InstallRequest) -> Option<(UpdateFile, String, Option<(UpdateFile, String)>)> {
    if request.package_url.is_some() {
        return None;
    }
    let stem = format!(
        "{}-{}-{}",
        request.component.map(Component::stem).unwrap_or("Castor"),
        request.manifest_version,
        request.platform
    );
    let inventory_name = format!("{}.files.json", stem);
    let (inventory, inventory_url) =
        checked_update_file(request, request.package_inventory.as_ref(), &inventory_name, 16_777_216)?;
    let patch_name = format!("{}-patch.zip", stem);
    let patch = checked_update_file(request, request.package_patch.as_ref(), &patch_name, 2_147_483_648);
    Some((inventory, inventory_url, patch))
}

// -------------------------------------------------------- inventory ---

#[derive(Debug, Clone)]
struct InventoryEntry {
    sha256: String,
    bytes: i64,
    executable: Option<bool>,
}

#[derive(Debug, Clone)]
struct UpdateInventory {
    schema: i64,
    files: BTreeMap<String, InventoryEntry>,
    patch: Option<Vec<String>>,
}

impl UpdateInventory {
    fn hashes(&self) -> BTreeMap<String, String> {
        self.files
            .iter()
            .map(|(path, entry)| (path.clone(), entry.sha256.clone()))
            .collect()
    }
}

fn parse_inventory(data: &[u8]) -> Option<UpdateInventory> {
    let value = js::parse(data).ok()?;
    if !matches!(value, JsonValue::Object(_)) {
        return None;
    }
    let schema = js::required_i64(&value, "schema").ok()?;
    let files_value = js::required_object(&value, "files").ok()?;
    let entries = js::object(files_value).ok()?;
    if entries.len() > limits::MAX_FILES {
        return None;
    }
    let mut files = BTreeMap::new();
    for (path, item) in entries {
        if !matches!(item, JsonValue::Object(_)) {
            return None;
        }
        let sha256 = js::required_string(item, "sha256").ok()?;
        let bytes = js::required_i64(item, "bytes").ok()?;
        let executable = js::optional_bool(item, "executable").ok()?;
        files.insert(
            path.clone(),
            InventoryEntry { sha256, bytes, executable },
        );
    }
    let patch = match js::get(&value, "patch") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::Array(items)) => {
            let mut list = Vec::new();
            list.try_reserve_exact(items.len()).ok()?;
            for item in items {
                match item {
                    JsonValue::String(text) => list.push(text.clone()),
                    _ => return None,
                }
            }
            Some(list)
        }
        _ => return None,
    };
    // Mirrors UpdateInventory.validate().
    if schema != 1 || files.is_empty() || files.len() > limits::MAX_FILES {
        return None;
    }
    let mut folded: BTreeSet<String> = BTreeSet::new();
    for (path, entry) in &files {
        if !safe_relative_path(path)
            || !folded.insert(path.to_lowercase())
            || entry.bytes < 0
            || !valid_sha256(&entry.sha256)
        {
            return None;
        }
    }
    if let Some(patch_list) = &patch {
        for path in patch_list {
            if !files.contains_key(path) {
                return None;
            }
        }
    }
    Some(UpdateInventory { schema, files, patch })
}

fn safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.len() > limits::MAX_PATH_BYTES {
        return false;
    }
    if path.contains('\\') || path.contains(':') {
        return false;
    }
    if path.chars().any(|ch| (ch as u32) < 32) {
        return false;
    }
    !path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
}

// ------------------------------------------------------------- helpers ---

fn metadata_size(path: &Path) -> i64 {
    fs::metadata(path)
        .map(|meta| meta.len() as i64)
        .unwrap_or(-1)
}

fn fingerprint(folder: &Path) -> Result<BTreeMap<String, String>, FingerprintFailure> {
    let mut files = BTreeMap::new();
    fingerprint_walk(folder, "", &mut files)?;
    Ok(files)
}

enum FingerprintFailure {
    InvalidManifest,
    Kernel(KernelError),
}

fn fingerprint_walk(
    base: &Path,
    prefix: &str,
    files: &mut BTreeMap<String, String>,
) -> Result<(), FingerprintFailure> {
    let entries = fs::read_dir(base).map_err(|_| FingerprintFailure::Kernel(KernelError::Invalid))?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| FingerprintFailure::Kernel(KernelError::Invalid))?;
        match entry.file_name().into_string() {
            Ok(name) => names.push(name),
            Err(_) => return Err(FingerprintFailure::InvalidManifest),
        }
    }
    names.sort();
    for name in names {
        let path = base.join(&name);
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| FingerprintFailure::Kernel(KernelError::Invalid))?;
        if meta.file_type().is_symlink() {
            return Err(FingerprintFailure::InvalidManifest);
        }
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{}/{}", prefix, name)
        };
        if meta.file_type().is_dir() {
            fingerprint_walk(&path, &relative, files)?;
        } else if meta.file_type().is_file() {
            if relative == "CastorInstall.json" || relative == ".DS_Store" {
                continue;
            }
            if files.len() >= limits::MAX_FILES {
                return Err(FingerprintFailure::InvalidManifest);
            }
            match hash::sha256_hex_file(&path) {
                Ok(sha) => {
                    files.insert(relative, sha);
                }
                Err(KernelError::Allocation) => return Err(FingerprintFailure::Kernel(KernelError::Allocation)),
                Err(error) => return Err(FingerprintFailure::Kernel(error)),
            }
        }
    }
    Ok(())
}

fn apply_and_check_modes(
    inventory: &UpdateInventory,
    payload: &Path,
    platform: &str,
    component: Option<Component>,
) -> bool {
    #[cfg(not(windows))]
    {
        for (path, entry) in &inventory.files {
            if let Some(executable) = entry.executable {
                if fsutil::set_mode(&payload.join(path), if executable { 0o755 } else { 0o644 }).is_err() {
                    return false;
                }
            }
        }
        let mut runnable: Vec<String> = inventory
            .files
            .iter()
            .filter(|(_, entry)| entry.executable == Some(true))
            .map(|(path, _)| path.clone())
            .collect();
        if platform.starts_with("macos") && component.map(Component::is_app).unwrap_or(true) {
            runnable.push(
                component
                    .map(|value| value.executable(platform))
                    .unwrap_or_else(|| "Castor.app/Contents/MacOS/Castor".to_string()),
            );
        }
        for path in runnable {
            let full = payload.join(&path);
            let meta = match fs::metadata(&full) {
                Ok(meta) => meta,
                Err(_) => return false,
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
                    return false;
                }
            }
            #[cfg(not(unix))]
            {
                if !meta.is_file() {
                    return false;
                }
            }
        }
        true
    }
    #[cfg(windows)]
    {
        let _ = (inventory, payload, platform, component);
        true
    }
}

fn check_unpacked(unpacked: &Path, platform: &str, component: Option<Component>) -> bool {
    let executable = component
        .map(|value| value.executable(platform))
        .unwrap_or_else(|| {
            if platform.starts_with("macos") {
                "Castor.app/Contents/MacOS/Castor".to_string()
            } else {
                "CastorPet.exe".to_string()
            }
        });
    let executable_path = unpacked.join(&executable);
    if !fsutil::exists(&executable_path) {
        return false;
    }
    let app_component = component.map(Component::is_app).unwrap_or(true);
    if platform.starts_with("macos") && app_component {
        let meta = match fs::metadata(&executable_path) {
            Ok(meta) => meta,
            Err(_) => return false,
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return false;
            }
        }
        let _ = meta;
    }
    if component.is_none() && !platform.starts_with("macos") && !fsutil::exists(&unpacked.join("swiftCore.dll")) {
        return false;
    }
    if component == Some(Component::NeuralTts) && platform == "windows_x86_64" {
        let runtime = unpacked.join("_internal");
        if !fsutil::exists(&runtime.join("base_library.zip")) {
            return false;
        }
        let mut python_dll = false;
        if let Ok(entries) = fs::read_dir(&runtime) {
            for entry in entries.flatten() {
                if let Ok(name) = entry.file_name().into_string() {
                    let lower = name.to_lowercase();
                    if lower.starts_with("python") && lower.ends_with(".dll") {
                        python_dll = true;
                        break;
                    }
                }
            }
        }
        if !python_dll {
            return false;
        }
    }
    true
}

/// Stage cleanup guard. Dropping it removes the stage folder (also on unwind
/// during a panic caught at the FFI boundary).
struct StageGuard {
    path: PathBuf,
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        fsutil::remove_tree_best_effort(&self.path);
    }
}

/// Removes interrupted work folders before a new install starts (under the
/// install lock held by Swift).
fn remove_stale_work(root: &Path) {
    let metadata = root.join(".CastorInstaller");
    if let Ok(entries) = fs::read_dir(root) {
        let mut stale: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with(".castor-stage-") {
                    stale.push(entry.path());
                }
            }
        }
        for path in stale {
            fsutil::remove_tree_best_effort(&path);
        }
    }
    if let Ok(entries) = fs::read_dir(&metadata) {
        let mut stale: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with(".tmp-") {
                    stale.push(entry.path());
                }
            }
        }
        for path in stale {
            fsutil::remove_tree_best_effort(&path);
        }
    }
}

/// Returns `(is_patch, zip_error)`; `None` means the archive needs Swift's
/// Unicode validation (non-ASCII names).
fn validate_archive_file(
    archive: &Path,
    platform: &str,
    component: Option<Component>,
) -> Result<Option<bool>, KernelError> {
    if ZipPlatform::parse(platform).is_none() {
        return Ok(Some(false));
    }
    let component_code = component.map(Component::code).unwrap_or(0);
    match archive::validate_zip_file(archive, platform, u32::from(component_code)) {
        Ok(()) => Ok(Some(true)),
        Err(KernelError::Invalid) => Ok(Some(false)),
        Err(KernelError::Delegate) => Ok(None),
        Err(error) => Err(error),
    }
}

// ---------------------------------------------------------- install flow ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FetchPurpose {
    Patch,
    Full,
}

#[derive(Clone)]
struct ResolvedFetch {
    file: UpdateFile,
    url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Start,
    PlacedProgressWait,
    RecoveryCheckWait,
    InventoryWait,
    AfterInventory,
    FetchPrepare(FetchPurpose),
    FetchWaitDownload(FetchPurpose),
    FetchWaitProgress(FetchPurpose),
    FetchErrorProgress(FetchPurpose),
    FetchSuccessCheck(FetchPurpose),
    FetchValidateWait(FetchPurpose),
    PatchExtractSetup,
    PatchExtractProgressWait,
    PatchExtractWait,
    AssemblePreReuseCheck,
    AssemblePreReuseCheckWait,
    AssembleReuseProgressWait,
    AssembleCopyNext,
    AssembleCopyCheck,
    AssembleVerifyProgressWait,
    FullExtractSetup,
    FullExtractProgressWait,
    FullExtractWait,
    AfterBuildCheck,
    AfterBuildCheckWait,
    FinishingProgressWait,
    StampWait,
    AfterStamp,
    PreMoveCheckWait,
    PostMoveCheckWait,
}

pub struct InstallFlow {
    request: InstallRequest,
    previous: Option<InstalledApp>,
    folder: String,
    target: PathBuf,
    stage: Option<StageGuard>,
    unpacked: PathBuf,
    inventory_candidate: Option<(UpdateFile, String)>,
    inventory: Option<UpdateInventory>,
    patch_file: Option<(UpdateFile, String)>,
    verified_files: Option<BTreeMap<String, String>>,
    pending_missing: Vec<String>,
    sources: Vec<(String, PathBuf)>,
    copy_index: usize,
    fetch: Option<ResolvedFetch>,
    fetched_part: Option<PathBuf>,
    fetched_patch_part: Option<PathBuf>,
    pending_fetch_error: u32,
    phase: Phase,
}

impl InstallFlow {
    pub fn new(request: InstallRequest) -> Result<Self, KernelError> {
        let base = format!(
            "{}-{}-{}",
            request.component.map(Component::stem).unwrap_or("Castor"),
            request.manifest_version,
            request.platform
        );
        let folder = if request.repair {
            format!("{}-repair-{}", base, fsutil::random_uuid()?)
        } else {
            base
        };
        let target = request.root.join(&folder);
        let computed = update_files(&request);
        let inventory_candidate = computed.as_ref().map(|(list, url, _)| (list.clone(), url.clone()));
        let patch_file = computed.and_then(|(_, _, patch)| patch);
        Ok(Self {
            request,
            previous: None,
            folder,
            target,
            stage: None,
            unpacked: PathBuf::new(),
            inventory_candidate,
            inventory: None,
            patch_file,
            verified_files: None,
            pending_missing: Vec::new(),
            sources: Vec::new(),
            copy_index: 0,
            fetch: None,
            fetched_part: None,
            fetched_patch_part: None,
            pending_fetch_error: 0,
            phase: Phase::Start,
        })
    }

    fn stage_path(&self) -> PathBuf {
        self.stage
            .as_ref()
            .map(|guard| guard.path.clone())
            .unwrap_or_default()
    }

    fn metadata_root(&self) -> PathBuf {
        self.request.root.join(".CastorInstaller")
    }

    fn downloads_root(&self) -> PathBuf {
        self.metadata_root().join("Downloads")
    }

    fn selection_file(&self) -> PathBuf {
        self.metadata_root().join("CurrentInstall.json")
    }

    fn previous_file(&self) -> PathBuf {
        self.metadata_root().join("PreviousInstall.json")
    }

    fn finish_select(&mut self, installed: &InstalledApp) -> Result<Result<(), u8>, KernelError> {
        if let Some(previous) = &self.previous {
            if previous.folder != installed.folder {
                let data = previous.encode().map_err(|_| KernelError::Allocation)?;
                match fsutil::durable_write(&data, &self.previous_file()) {
                    Ok(()) => {}
                    Err(DurableError::Replace) => return Ok(Err(ERROR_MISSING_APP)),
                    Err(DurableError::Allocation) => return Err(KernelError::Allocation),
                    Err(DurableError::Write) => return Err(KernelError::InvalidState),
                }
            }
        }
        let data = installed.encode().map_err(|_| KernelError::Allocation)?;
        match fsutil::durable_write(&data, &self.selection_file()) {
            Ok(()) => {}
            Err(DurableError::Replace) => return Ok(Err(ERROR_MISSING_APP)),
            Err(DurableError::Allocation) => return Err(KernelError::Allocation),
            Err(DurableError::Write) => return Err(KernelError::InvalidState),
        }
        let legacy = self.request.root.join("CurrentInstall.json");
        if let Ok(Some(old)) = record::read_record(&legacy) {
            if let Some(previous) = &self.previous {
                if old.folder == previous.folder
                    && old.platform == previous.platform
                    && old.component == previous.component
                {
                    let _ = fsutil::remove_path(&legacy);
                }
            }
        }
        Ok(Ok(()))
    }

    fn select_recovery(&mut self, placed: InstalledApp) -> Result<Vec<u8>, KernelError> {
        match self.finish_select(&placed)? {
            Ok(()) => Action::DoneInstall(placed).encode(),
            Err(kind) => Action::Error(kind).encode(),
        }
    }

    fn select_final(&mut self, installed: InstalledApp) -> Result<Vec<u8>, KernelError> {
        match self.finish_select(&installed)? {
            Ok(()) => {
                fsutil::remove_tree_best_effort(&self.downloads_root());
                Action::DoneInstall(installed).encode()
            }
            Err(kind) => Action::Error(kind).encode(),
        }
    }

    fn assembly_failed(&mut self) {
        let _ = fsutil::remove_path(&self.unpacked);
        self.verified_files = None;
        self.start_fetch_full();
    }

    fn start_fetch(&mut self, purpose: FetchPurpose, resolved: ResolvedFetch) {
        self.fetch = Some(resolved);
        self.phase = Phase::FetchPrepare(purpose);
    }

    fn emit_progress(&mut self, code: u8, received: i64, total: i64, next: Phase) -> Result<Vec<u8>, KernelError> {
        self.phase = next;
        Action::Progress { code, received, total }.encode()
    }

    fn emit_check(&mut self, next: Phase) -> Result<Vec<u8>, KernelError> {
        self.phase = next;
        Action::CheckCancellation.encode()
    }

    /// Handles one resume event. `EVENT_OK` for actions that completed; error
    /// event codes are classified by Swift (cancellation, URL cancellation,
    /// downloadFailed(0), HTTP/other failure, other error).
    pub fn advance(&mut self, event: u32) -> Result<Vec<u8>, KernelError> {
        loop {
            match self.phase {
                Phase::Start => {
                    remove_stale_work(&self.request.root);
                    self.previous = record::selected(&self.request.root).ok().flatten();
                    if fsutil::exists(&self.target) {
                        if self.previous.as_ref().map(|app| app.folder.as_str()) == Some(self.folder.as_str()) {
                            return Action::Error(ERROR_EXISTING).encode();
                        }
                        self.phase = Phase::PlacedProgressWait;
                        return Action::Progress {
                            code: PROGRESS_VERIFYING,
                            received: 0,
                            total: 0,
                        }
                        .encode();
                    }
                    self.begin_stage()?;
                    if let Some(candidate) = self.inventory_candidate.clone() {
                        self.inventory_candidate = Some(candidate.clone());
                        self.phase = Phase::InventoryWait;
                        let destination = self.stage_path().join("files.json");
                        return Action::Download {
                            url: candidate.1,
                            destination,
                        }
                        .encode();
                    }
                    self.phase = Phase::AfterInventory;
                }
                Phase::PlacedProgressWait => {
                    if event == EVENT_CANCELLED || event == EVENT_URL_CANCELLED {
                        return Action::Cancelled.encode();
                    }
                    let placed = self.completed_install_of(&self.target.clone(), &self.folder.clone());
                    if let Some(placed) = placed {
                        self.phase = Phase::RecoveryCheckWait;
                        return Action::CheckCancellation.encode();
                    }
                    self.folder = self.new_repair_folder()?;
                    self.target = self.request.root.join(&self.folder);
                    self.begin_stage()?;
                    if let Some(candidate) = self.inventory_candidate.clone() {
                        self.inventory_candidate = Some(candidate.clone());
                        self.phase = Phase::InventoryWait;
                        let destination = self.stage_path().join("files.json");
                        return Action::Download {
                            url: candidate.1,
                            destination,
                        }
                        .encode();
                    }
                    self.phase = Phase::AfterInventory;
                }
                Phase::RecoveryCheckWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    let placed = self
                        .completed_install_of(&self.target.clone(), &self.folder.clone())
                        .ok_or(KernelError::InvalidState)?;
                    return self.select_recovery(placed);
                }
                Phase::InventoryWait => {
                    if event == EVENT_CANCELLED || event == EVENT_URL_CANCELLED {
                        return Action::Cancelled.encode();
                    }
                    if event == EVENT_OK {
                        if let Some((listed, _)) = self.inventory_candidate.clone() {
                            let file = self.stage_path().join("files.json");
                            let size = metadata_size(&file);
                            let sha = hash::sha256_hex_file(&file);
                            if size == listed.bytes {
                                if let Ok(sha) = sha {
                                    if sha == listed.sha256 {
                                        if let Some(data) = fsutil::read_limited(&file, 64 * 1024 * 1024) {
                                            self.inventory = parse_inventory(&data);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    self.phase = Phase::AfterInventory;
                }
                Phase::AfterInventory => {
                    if !self.request.repair && self.inventory.is_some() && self.previous.is_some() {
                        match self.prepare_assemble()? {
                            Some(action) => return Ok(action),
                            None => {}
                        }
                        // prepare_assemble sets the phase (patch fetch or reusing check)
                    } else {
                        self.start_fetch(
                            FetchPurpose::Full,
                            ResolvedFetch {
                                file: UpdateFile {
                                    asset: self.request.package_asset.clone(),
                                    sha256: self.request.package_sha256.clone(),
                                    bytes: self.request.package_bytes,
                                },
                                url: self.request.resolved_url.clone(),
                            },
                        );
                    }
                }
                Phase::FetchPrepare(purpose) => {
                    let fetch = match self.fetch.clone() {
                        Some(fetch) => fetch,
                        None => return Err(KernelError::InvalidState),
                    };
                    let downloads = self.downloads_root();
                    if fs::create_dir_all(&downloads).is_err() {
                        return Err(KernelError::InvalidState);
                    }
                    if fsutil::is_symlink(&downloads) {
                        match purpose {
                            FetchPurpose::Full => return Action::Error(ERROR_INVALID_MANIFEST).encode(),
                            FetchPurpose::Patch => {
                                self.assembly_failed();
                                continue;
                            }
                        }
                    }
                    let part = downloads.join(format!("{}.zip", fetch.file.sha256));
                    if let Ok(entries) = fs::read_dir(&downloads) {
                        let mut others: Vec<PathBuf> = Vec::new();
                        for entry in entries.flatten() {
                            if entry.file_name() != part.file_name().unwrap_or_default() {
                                others.push(entry.path());
                            }
                        }
                        for other in others {
                            fsutil::remove_tree_best_effort(&other);
                        }
                    }
                    let mut size = metadata_size(&part);
                    if size > fetch.file.bytes {
                        if fsutil::remove_path(&part).is_err() {
                            return Err(KernelError::InvalidState);
                        }
                        size = -1;
                    }
                    if size < fetch.file.bytes {
                        self.fetched_part = Some(part.clone());
                        self.phase = Phase::FetchWaitDownload(purpose);
                        return Action::Download {
                            url: fetch.url,
                            destination: part,
                        }
                        .encode();
                    }
                    self.fetched_part = Some(part);
                    self.phase = Phase::FetchWaitProgress(purpose);
                    return Action::Progress {
                        code: PROGRESS_FETCH_COMPLETE,
                        received: fetch.file.bytes,
                        total: fetch.file.bytes,
                    }
                    .encode();
                }
                Phase::FetchWaitDownload(purpose) => {
                    let fetch = self.fetch.clone().ok_or(KernelError::InvalidState)?;
                    if event == EVENT_OK {
                        self.phase = Phase::FetchWaitProgress(purpose);
                        return Action::Progress {
                            code: PROGRESS_FETCH_COMPLETE,
                            received: fetch.file.bytes,
                            total: fetch.file.bytes,
                        }
                        .encode();
                    }
                    self.pending_fetch_error = event;
                    self.phase = Phase::FetchErrorProgress(purpose);
                    return Action::Progress {
                        code: PROGRESS_DOWNLOADING,
                        received: 0,
                        total: fetch.file.bytes,
                    }
                    .encode();
                }
                Phase::FetchWaitProgress(purpose) => {
                    if event == EVENT_CANCELLED || event == EVENT_URL_CANCELLED {
                        return Action::Cancelled.encode();
                    }
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    let fetch = self.fetch.clone().ok_or(KernelError::InvalidState)?;
                    let part = self.fetched_part.clone().ok_or(KernelError::InvalidState)?;
                    let size = metadata_size(&part);
                    let sha = hash::sha256_hex_file(&part);
                    if matches!(sha, Err(KernelError::Allocation)) {
                        return Err(KernelError::Allocation);
                    }
                    let matches = size == fetch.file.bytes
                        && matches!(&sha, Ok(value) if value == &fetch.file.sha256);
                    if !matches {
                        let _ = fsutil::remove_path(&part);
                        match purpose {
                            FetchPurpose::Full => return Action::Error(ERROR_INTEGRITY).encode(),
                            FetchPurpose::Patch => {
                                self.assembly_failed();
                                continue;
                            }
                        }
                    }
                    self.phase = Phase::FetchSuccessCheck(purpose);
                    return Action::CheckCancellation.encode();
                }
                Phase::FetchErrorProgress(purpose) => {
                    if event == EVENT_CANCELLED || event == EVENT_URL_CANCELLED {
                        return Action::Cancelled.encode();
                    }
                    let code = self.pending_fetch_error;
                    if code == EVENT_CANCELLED || code == EVENT_URL_CANCELLED {
                        return Action::Cancelled.encode();
                    }
                    match purpose {
                        FetchPurpose::Full => return Action::Error(ERROR_CALLBACK).encode(),
                        FetchPurpose::Patch => {
                            self.assembly_failed();
                            continue;
                        }
                    }
                }
                Phase::FetchSuccessCheck(purpose) => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    let part = self.fetched_part.clone().ok_or(KernelError::InvalidState)?;
                    let component_code = self.request.component.map(Component::code).unwrap_or(0);
                    match validate_archive_file(&part, &self.request.platform, self.request.component) {
                        Err(KernelError::Allocation) => return Err(KernelError::Allocation),
                        Err(error) => return Err(error),
                        Ok(None) => {
                            self.phase = Phase::FetchValidateWait(purpose);
                            return Action::ValidateZip {
                                archive: part,
                                platform: self.request.platform.clone(),
                                component: component_code,
                            }
                            .encode();
                        }
                        Ok(Some(true)) => {
                            self.fetch_validated(purpose)?;
                        }
                        Ok(Some(false)) => match purpose {
                            FetchPurpose::Full => return Action::Error(ERROR_ZIP_INVALID).encode(),
                            FetchPurpose::Patch => {
                                self.assembly_failed();
                                continue;
                            }
                        },
                    }
                }
                Phase::FetchValidateWait(purpose) => {
                    if event == 0 {
                        self.fetch_validated(purpose)?;
                    } else if event == 1 {
                        match purpose {
                            FetchPurpose::Full => return Action::Error(ERROR_ZIP_INVALID).encode(),
                            FetchPurpose::Patch => {
                                self.assembly_failed();
                                continue;
                            }
                        }
                    } else {
                        return Action::Error(ERROR_CALLBACK).encode();
                    }
                }
                Phase::PatchExtractSetup => {
                    let stage = self.stage_path();
                    let unpacked = stage.join("patch");
                    if fs::create_dir(&unpacked).is_err() {
                        self.assembly_failed();
                        continue;
                    }
                    self.phase = Phase::PatchExtractProgressWait;
                    return Action::Progress {
                        code: PROGRESS_EXTRACTING,
                        received: 0,
                        total: 0,
                    }
                    .encode();
                }
                Phase::PatchExtractProgressWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    let archive = self.fetched_part.clone().ok_or(KernelError::InvalidState)?;
                    let destination = self.stage_path().join("patch");
                    self.phase = Phase::PatchExtractWait;
                    return Action::Extract { archive, destination }.encode();
                }
                Phase::PatchExtractWait => {
                    if event == EVENT_OK {
                        let unpacked = self.stage_path().join("patch");
                        for path in &self.pending_missing {
                            self.sources.push((path.clone(), unpacked.join(path)));
                        }
                        self.pending_missing.clear();
                        self.phase = Phase::AssemblePreReuseCheck;
                    } else if event == EVENT_CANCELLED || event == EVENT_URL_CANCELLED {
                        return Action::Cancelled.encode();
                    } else {
                        self.assembly_failed();
                        continue;
                    }
                }
                Phase::AssemblePreReuseCheck => {
                    self.phase = Phase::AssemblePreReuseCheckWait;
                    return Action::CheckCancellation.encode();
                }
                Phase::AssemblePreReuseCheckWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    self.phase = Phase::AssembleReuseProgressWait;
                    return Action::Progress {
                        code: PROGRESS_REUSING,
                        received: 0,
                        total: 0,
                    }
                    .encode();
                }
                Phase::AssembleReuseProgressWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    if fs::create_dir(&self.unpacked).is_err() {
                        self.assembly_failed();
                        continue;
                    }
                    self.sources.sort_by(|a, b| a.0.cmp(&b.0));
                    self.copy_index = 0;
                    self.phase = Phase::AssembleCopyNext;
                }
                Phase::AssembleCopyNext => {
                    if self.copy_index >= self.sources.len() {
                        self.phase = Phase::AssembleVerifyProgressWait;
                        return Action::Progress {
                            code: PROGRESS_VERIFYING,
                            received: 0,
                            total: 0,
                        }
                        .encode();
                    }
                    let (relative, source) = self.sources[self.copy_index].clone();
                    let meta = fs::symlink_metadata(&source);
                    let ok = matches!(&meta, Ok(meta) if meta.file_type().is_file() && !meta.file_type().is_symlink());
                    if !ok {
                        self.assembly_failed();
                        continue;
                    }
                    let target = self.unpacked.join(&relative);
                    if let Some(parent) = target.parent() {
                        if fs::create_dir_all(parent).is_err() {
                            self.assembly_failed();
                            continue;
                        }
                    }
                    if fs::copy(&source, &target).is_err() {
                        self.assembly_failed();
                        continue;
                    }
                    self.copy_index += 1;
                    self.phase = Phase::AssembleCopyCheck;
                    return Action::CheckCancellation.encode();
                }
                Phase::AssembleCopyCheck => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    self.phase = Phase::AssembleCopyNext;
                }
                Phase::AssembleVerifyProgressWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    let inventory = match self.inventory.clone() {
                        Some(inventory) => inventory,
                        None => {
                            self.assembly_failed();
                            continue;
                        }
                    };
                    let assembled = match fingerprint(&self.unpacked) {
                        Ok(files) => files,
                        Err(_) => {
                            self.assembly_failed();
                            continue;
                        }
                    };
                    if assembled != inventory.hashes() {
                        self.assembly_failed();
                        continue;
                    }
                    if !apply_and_check_modes(&inventory, &self.unpacked, &self.request.platform, self.request.component) {
                        self.assembly_failed();
                        continue;
                    }
                    self.verified_files = Some(assembled);
                    self.phase = Phase::AfterBuildCheck;
                }
                Phase::FullExtractSetup => {
                    if fs::create_dir(&self.unpacked).is_err() {
                        return Err(KernelError::InvalidState);
                    }
                    self.phase = Phase::FullExtractProgressWait;
                    return Action::Progress {
                        code: PROGRESS_EXTRACTING,
                        received: 0,
                        total: 0,
                    }
                    .encode();
                }
                Phase::FullExtractProgressWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    let archive = self.fetched_part.clone().ok_or(KernelError::InvalidState)?;
                    let destination = self.unpacked.clone();
                    self.phase = Phase::FullExtractWait;
                    return Action::Extract { archive, destination }.encode();
                }
                Phase::FullExtractWait => {
                    if event == EVENT_OK {
                        self.phase = Phase::AfterBuildCheck;
                    } else {
                        return Action::Error(ERROR_CALLBACK).encode();
                    }
                }
                Phase::AfterBuildCheck => {
                    self.phase = Phase::AfterBuildCheckWait;
                    return Action::CheckCancellation.encode();
                }
                Phase::AfterBuildCheckWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    if !check_unpacked(&self.unpacked, &self.request.platform, self.request.component) {
                        return Action::Error(ERROR_MISSING_APP).encode();
                    }
                    self.phase = Phase::FinishingProgressWait;
                    return Action::Progress {
                        code: PROGRESS_FINISHING,
                        received: 0,
                        total: 0,
                    }
                    .encode();
                }
                Phase::FinishingProgressWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    let path = self.unpacked.clone();
                    self.phase = Phase::StampWait;
                    return Action::Stamp { path }.encode();
                }
                Phase::StampWait => {
                    if event != EVENT_OK {
                        return Action::Error(ERROR_CALLBACK).encode();
                    }
                    self.phase = Phase::AfterStamp;
                }
                Phase::AfterStamp => {
                    let files = match self.verified_files.clone() {
                        Some(files) => files,
                        None => match fingerprint(&self.unpacked) {
                            Ok(files) => files,
                            Err(FingerprintFailure::InvalidManifest) => {
                                return Action::Error(ERROR_INVALID_MANIFEST).encode();
                            }
                            Err(FingerprintFailure::Kernel(error)) => return Err(error),
                        },
                    };
                    if let Some(inventory) = &self.inventory {
                        if files != inventory.hashes() {
                            return Action::Error(ERROR_INTEGRITY).encode();
                        }
                    }
                    let installed = InstalledApp {
                        version: self.request.manifest_version.clone(),
                        platform: self.request.platform.clone(),
                        folder: self.folder.clone(),
                        component: self.request.component,
                        files: Some(files),
                    };
                    let metadata = installed.encode().map_err(|_| KernelError::Allocation)?;
                    let metadata_path = self.unpacked.join("CastorInstall.json");
                    if fsutil::write_new_file(&metadata_path, &metadata).is_err() {
                        return Err(KernelError::InvalidState);
                    }
                    fsutil::flush_tree(&self.unpacked);
                    self.phase = Phase::PreMoveCheckWait;
                    return Action::CheckCancellation.encode();
                }
                Phase::PreMoveCheckWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    if fs::rename(&self.unpacked, &self.target).is_err() {
                        return Err(KernelError::InvalidState);
                    }
                    let _ = fsutil::flush_path(&self.request.root);
                    self.phase = Phase::PostMoveCheckWait;
                    return Action::CheckCancellation.encode();
                }
                Phase::PostMoveCheckWait => {
                    if event != EVENT_OK {
                        return Action::Cancelled.encode();
                    }
                    let files = match self.verified_files.clone() {
                        Some(files) => files,
                        None => match fingerprint(&self.target) {
                            Ok(files) => files,
                            Err(FingerprintFailure::InvalidManifest) => {
                                return Action::Error(ERROR_INVALID_MANIFEST).encode();
                            }
                            Err(FingerprintFailure::Kernel(error)) => return Err(error),
                        },
                    };
                    let installed = InstalledApp {
                        version: self.request.manifest_version.clone(),
                        platform: self.request.platform.clone(),
                        folder: self.folder.clone(),
                        component: self.request.component,
                        files: Some(files),
                    };
                    return self.select_final(installed);
                }
            }
        }
    }

    fn begin_stage(&mut self) -> Result<(), KernelError> {
        let id = fsutil::random_uuid()?;
        let stage = self.request.root.join(format!(".castor-stage-{}", id));
        fs::create_dir(&stage).map_err(|_| KernelError::InvalidState)?;
        self.unpacked = stage.join("payload");
        self.stage = Some(StageGuard { path: stage });
        Ok(())
    }

    fn new_repair_folder(&mut self) -> Result<String, KernelError> {
        let base = format!(
            "{}-{}-{}",
            self.request.component.map(Component::stem).unwrap_or("Castor"),
            self.request.manifest_version,
            self.request.platform
        );
        let id = fsutil::random_uuid()?;
        Ok(format!("{}-repair-{}", base, id))
    }

    fn completed_install_of(&self, folder: &Path, name: &str) -> Option<InstalledApp> {
        if fsutil::is_symlink(folder) {
            return None;
        }
        let record = record::read_record(&folder.join("CastorInstall.json")).ok().flatten()?;
        if record.folder != name
            || record.version != self.request.manifest_version
            || record.platform != self.request.platform
            || record.component != self.request.component
        {
            return None;
        }
        let files = record.files.as_ref()?;
        if files.is_empty() {
            return None;
        }
        let actual = fingerprint(folder).ok()?;
        if &actual != files {
            return None;
        }
        Some(record)
    }

    /// Builds the reusable sources and decides whether the patch is needed.
    /// Returns `Some(action)` when a fetch download starts immediately.
    fn prepare_assemble(&mut self) -> Result<Option<Vec<u8>>, KernelError> {
        let inventory = match self.inventory.clone() {
            Some(inventory) => inventory,
            None => {
                self.start_fetch_full();
                return Ok(None);
            }
        };
        let previous = match self.previous.clone() {
            Some(previous) => previous,
            None => {
                self.start_fetch_full();
                return Ok(None);
            }
        };
        if previous.platform != self.request.platform
            || previous.component != self.request.component
            || previous.files.as_ref().map(|files| files.is_empty()).unwrap_or(true)
        {
            self.start_fetch_full();
            return Ok(None);
        }
        let installed = self.request.root.join(&previous.folder);
        if fsutil::is_symlink(&installed) {
            self.start_fetch_full();
            return Ok(None);
        }
        let known = previous.files.clone().unwrap_or_default();
        let mut local: BTreeMap<String, String> = BTreeMap::new();
        for (path, sha) in &known {
            if safe_relative_path(path) {
                local.entry(sha.clone()).or_insert_with(|| path.clone());
            }
        }
        let mut sources: Vec<(String, PathBuf)> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        for (path, entry) in &inventory.files {
            if let Some(found) = local.get(&entry.sha256) {
                sources.push((path.clone(), installed.join(found)));
            } else {
                missing.push(path.clone());
            }
        }
        if missing.is_empty() {
            self.sources = sources;
            self.pending_missing.clear();
            self.phase = Phase::AssemblePreReuseCheck;
            return Ok(None);
        }
        let patch = match &self.patch_file {
            Some(patch) => patch.clone(),
            None => {
                self.start_fetch_full();
                return Ok(None);
            }
        };
        let allowed: BTreeSet<&String> = inventory
            .patch
            .as_ref()
            .map(|list| list.iter().collect())
            .unwrap_or_default();
        if !missing.iter().all(|path| allowed.contains(path)) {
            self.start_fetch_full();
            return Ok(None);
        }
        self.sources = sources;
        self.pending_missing = missing;
        self.fetch = Some(ResolvedFetch { file: patch.0, url: patch.1 });
        self.phase = Phase::FetchPrepare(FetchPurpose::Patch);
        Ok(None)
    }

    fn start_fetch_full(&mut self) {
        self.fetch = Some(ResolvedFetch {
            file: UpdateFile {
                asset: self.request.package_asset.clone(),
                sha256: self.request.package_sha256.clone(),
                bytes: self.request.package_bytes,
            },
            url: self.request.resolved_url.clone(),
        });
        self.phase = Phase::FetchPrepare(FetchPurpose::Full);
    }

    fn fetch_validated(&mut self, purpose: FetchPurpose) -> Result<(), KernelError> {
        match purpose {
            FetchPurpose::Patch => {
                self.fetched_patch_part = self.fetched_part.clone();
                self.phase = Phase::PatchExtractSetup;
            }
            FetchPurpose::Full => {
                self.phase = Phase::FullExtractSetup;
            }
        }
        Ok(())
    }
}

/// Export for tests/inspection.
pub fn safe_relative_path_for_test(path: &str) -> bool {
    safe_relative_path(path)
}

// ------------------------------------------------------------- prune ---

pub struct PruneFlow {
    root: PathBuf,
    initialized: bool,
    current: InstalledApp,
    candidates: Vec<(PathBuf, String)>,
    index: usize,
    waiting_trash: Option<usize>,
    count: u64,
}

impl PruneFlow {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            initialized: false,
            current: InstalledApp {
                version: String::new(),
                platform: String::new(),
                folder: String::new(),
                component: None,
                files: None,
            },
            candidates: Vec::new(),
            index: 0,
            waiting_trash: None,
            count: 0,
        }
    }

    fn initialize(&mut self) -> Result<Option<Vec<u8>>, KernelError> {
        let current = match record::selected(&self.root) {
            Ok(Some(app)) => app,
            Ok(None) => return Action::DoneCount(0).encode().map(Some),
            Err(RecordError::InvalidManifest) => {
                return Action::Error(ERROR_INVALID_MANIFEST).encode().map(Some)
            }
            Err(RecordError::Decode) => return Action::Delegate.encode().map(Some),
        };
        let previous = match record::read_record(&self.root.join(".CastorInstaller").join("PreviousInstall.json"))
        {
            Ok(previous) => previous,
            Err(RecordError::InvalidManifest) => {
                return Action::Error(ERROR_INVALID_MANIFEST).encode().map(Some)
            }
            Err(RecordError::Decode) => return Action::Delegate.encode().map(Some),
        };
        let mut keep = BTreeSet::new();
        keep.insert(current.folder.clone());
        if let Some(previous) = &previous {
            keep.insert(previous.folder.clone());
        }
        let prefix = format!(
            "{}-",
            current.component.map(Component::stem).unwrap_or("Castor")
        );
        let mut names: Vec<String> = Vec::new();
        let entries = fs::read_dir(&self.root).map_err(|_| KernelError::Invalid)?;
        for entry in entries {
            let entry = entry.map_err(|_| KernelError::Invalid)?;
            if let Ok(name) = entry.file_name().into_string() {
                names.push(name);
            }
        }
        names.sort();
        let mut candidates: Vec<(PathBuf, String)> = Vec::new();
        for name in names {
            if keep.contains(&name) || !name.starts_with(&prefix) {
                continue;
            }
            let folder = self.root.join(&name);
            let meta = match fs::symlink_metadata(&folder) {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            let old = match record::read_record(&folder.join("CastorInstall.json")) {
                Ok(Some(old)) => old,
                _ => continue,
            };
            if old.folder != name
                || old.platform != current.platform
                || old.component != current.component
            {
                continue;
            }
            let inventory = match &old.files {
                Some(files) if !files.is_empty() => files.clone(),
                _ => continue,
            };
            let actual = match fingerprint(&folder) {
                Ok(actual) => actual,
                Err(_) => continue,
            };
            if actual == inventory {
                candidates.push((folder, name));
            }
        }
        self.current = current;
        self.candidates = candidates;
        self.index = 0;
        self.initialized = true;
        Ok(None)
    }

    pub fn advance(&mut self, event: u32) -> Result<Vec<u8>, KernelError> {
        if !self.initialized {
            if let Some(action) = self.initialize()? {
                return Ok(action);
            }
        } else if let Some(index) = self.waiting_trash.take() {
            if event != EVENT_OK {
                return Action::Error(ERROR_CALLBACK).encode();
            }
            let path = self.candidates[index].0.clone();
            if !fsutil::exists(&path) {
                self.count += 1;
            }
            self.index = index + 1;
        }
        loop {
            if self.index >= self.candidates.len() {
                return Action::DoneCount(self.count).encode();
            }
            let index = self.index;
            self.waiting_trash = Some(index);
            let path = self.candidates[index].0.clone();
            return Action::Trash(path).encode();
        }
    }
}

// ---------------------------------------------------------- uninstall ---

/// Returns `Ok(Some(action))` or `Ok(None)` when the input should be handed
/// to Swift's implementation (record decoding / missing marker read errors
/// keep Swift's exact error type without counting a fallback).
pub fn uninstall(root: &Path) -> Result<Option<Vec<u8>>, KernelError> {
    let app = match record::selected(root) {
        Ok(Some(app)) => app,
        Ok(None) => return Action::DoneVoid.encode().map(Some),
        Err(RecordError::InvalidManifest) => {
            return Action::Error(ERROR_INVALID_MANIFEST).encode().map(Some)
        }
        Err(RecordError::Decode) => return Ok(None),
    };
    let folder = root.join(&app.folder);
    let marker = folder.join("CastorInstall.json");
    let marker_data = match fsutil::read_limited(&marker, 64 * 1024 * 1024) {
        Some(data) => data,
        None => return Ok(None),
    };
    let marker_value = match js::parse(&marker_data) {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    let own = match record::decode_app(&marker_value) {
        Ok(own) => own,
        Err(_) => return Ok(None),
    };
    if own.folder != app.folder
        || own.platform != app.platform
        || own.version != app.version
        || own.component != app.component
        || fsutil::is_symlink(&folder)
    {
        return Action::Error(ERROR_INVALID_MANIFEST).encode().map(Some);
    }
    if fsutil::remove_path(&folder).is_err() {
        return Ok(None);
    }
    let metadata_record = root.join(".CastorInstaller").join("CurrentInstall.json");
    let record_path = if fsutil::exists(&metadata_record) {
        metadata_record
    } else {
        root.join("CurrentInstall.json")
    };
    if fsutil::remove_path(&record_path).is_err() {
        return Ok(None);
    }
    Action::DoneVoid.encode().map(Some)
}
