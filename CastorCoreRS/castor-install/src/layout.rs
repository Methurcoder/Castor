//! B-5 install layout: launch-folder links, link removal and legacy version
//! retirement (`DesktopInstallLayout`).
//!
//! A launch entry is replaced or removed only when it is a symlink pointing at
//! a Castor version path this installer could have made (inside the versions
//! root, or inside a legacy root at a version folder that is gone or carries
//! this installer's own `CastorInstall.json` record). Everything else is left
//! alone and `occupied` is thrown. Legacy folders and bookkeeping are only
//! sent to the caller's Trash after verification; Trash itself stays Swift.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Component as PathComponent, PathBuf};

use castor_format::json::JsonValue;

use crate::fsutil;
use crate::json_support as js;
use crate::limits::KernelError;
use crate::record::{self, Component, RecordError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutError {
    Kernel(KernelError),
    InvalidManifest,
    NotSelected,
    Occupied,
    /// Let Swift reproduce its exact decoding/Foundation error.
    Delegate,
}

impl From<KernelError> for LayoutError {
    fn from(error: KernelError) -> Self {
        LayoutError::Kernel(error)
    }
}

fn stem(component: Option<Component>) -> &'static str {
    component.map(Component::stem).unwrap_or("Castor")
}

/// Lexical path standardization (`URL.standardizedFileURL.path` without
/// resolving symlinks): removes `.` and duplicate separators, pops `..`.
/// Foundation `URL.standardizedFileURL.path` on this platform: lexical
/// standardization, plus (on macOS) `/private` is dropped for an existing
/// path because Foundation reports the `/private` firmlink spelling that
/// exists through `/tmp` or `/var`. Non-existing paths keep `/private`.
pub fn standardize(path: &std::path::Path) -> PathBuf {
    let lexical = lexical_standardize(path);
    #[cfg(target_os = "macos")]
    {
        if let Some(text) = lexical.to_str() {
            if let Some(rest) = text.strip_prefix("/private/") {
                if fsutil::exists(&lexical) {
                    let stripped = PathBuf::from(format!("/{}", rest));
                    if fsutil::exists(&stripped) {
                        return stripped;
                    }
                }
            }
        }
    }
    lexical
}

fn lexical_standardize(path: &std::path::Path) -> PathBuf {
    let mut absolute = false;
    let mut prefix: Option<OsString> = None;
    let mut parts: Vec<OsString> = Vec::new();
    for component in path.components() {
        match component {
            PathComponent::Prefix(value) => prefix = Some(value.as_os_str().to_os_string()),
            PathComponent::RootDir => absolute = true,
            PathComponent::CurDir => {}
            PathComponent::ParentDir => {
                if parts.pop().is_none() && !absolute {
                    parts.push(OsString::from(".."));
                }
            }
            PathComponent::Normal(value) => parts.push(value.to_os_string()),
        }
    }
    let mut out = PathBuf::new();
    if let Some(prefix) = prefix {
        out.push(prefix);
    }
    if absolute {
        out.push(std::path::MAIN_SEPARATOR.to_string());
    }
    for part in parts {
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

pub fn selected_root_is_legacy(root: &std::path::Path, legacy_root: Option<&std::path::Path>) -> Result<bool, KernelError> {
    if record::selected(root).ok().flatten().is_some() {
        return Ok(false);
    }
    if let Some(legacy) = legacy_root {
        if let Ok(Some(app)) = record::selected(legacy) {
            if fsutil::exists(&legacy.join(&app.folder)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[derive(Debug, Clone)]
pub struct LinkRequest {
    pub folder: String,
    pub component: Option<Component>,
    pub root: PathBuf,
    pub launch_folder: PathBuf,
    pub legacy_roots: Vec<PathBuf>,
}

fn path_field(value: &JsonValue, key: &str) -> Result<PathBuf, LayoutError> {
    let text = js::required_string(value, key).map_err(|_| LayoutError::Kernel(KernelError::InvalidArgument))?;
    if text.is_empty() {
        return Err(LayoutError::Kernel(KernelError::InvalidArgument));
    }
    Ok(PathBuf::from(text))
}

pub fn parse_link_request(data: &[u8]) -> Result<LinkRequest, KernelError> {
    if data.len() > 1024 * 1024 {
        return Err(KernelError::Limit("layout request bytes"));
    }
    let value = js::parse(data).map_err(|_| KernelError::InvalidArgument)?;
    if !matches!(value, JsonValue::Object(_)) {
        return Err(KernelError::InvalidArgument);
    }
    let app = js::get(&value, "app").ok_or(KernelError::InvalidArgument)?;
    let folder = js::required_string(app, "folder").map_err(|_| KernelError::InvalidArgument)?;
    let component_code = js::required_u64(app, "component").map_err(|_| KernelError::InvalidArgument)?;
    let component = if component_code <= 4 {
        Component::from_code(component_code as u8).ok_or(KernelError::InvalidArgument)?
    } else {
        return Err(KernelError::InvalidArgument);
    };
    let root = js::required_string(&value, "root").map_err(|_| KernelError::InvalidArgument)?;
    let launch_folder = js::required_string(&value, "launch_folder").map_err(|_| KernelError::InvalidArgument)?;
    if root.is_empty() || launch_folder.is_empty() || folder.is_empty() {
        return Err(KernelError::InvalidArgument);
    }
    let legacy_values = js::required_array(&value, "legacy_roots").map_err(|_| KernelError::InvalidArgument)?;
    let mut legacy_roots = Vec::new();
    legacy_roots.try_reserve_exact(legacy_values.len()).map_err(|_| KernelError::Allocation)?;
    for item in legacy_values {
        let text = item.as_str().map_err(|_| KernelError::InvalidArgument)?;
        if text.is_empty() {
            return Err(KernelError::InvalidArgument);
        }
        legacy_roots.push(PathBuf::from(text));
    }
    Ok(LinkRequest {
        folder,
        component,
        root: PathBuf::from(root),
        launch_folder: PathBuf::from(launch_folder),
        legacy_roots,
    })
}

fn is_executable_link_entry(link: &std::path::Path, destination: &std::path::Path, request: &LinkRequest) -> bool {
    let stem_name = stem(request.component);
    let old_raw = if destination.is_absolute() {
        destination.to_path_buf()
    } else {
        link.parent().unwrap_or(std::path::Path::new("")).join(destination)
    };
    let old = standardize(&old_raw);
    let folder = match old.parent() {
        Some(folder) => folder,
        None => return false,
    };
    let parent = match folder.parent() {
        Some(parent) => parent,
        None => return false,
    };
    let entry_name = format!("{}.app", stem_name);
    if old.file_name().and_then(|name| name.to_str()) != Some(entry_name.as_str()) {
        return false;
    }
    let folder_name = match folder.file_name().and_then(|name| name.to_str()) {
        Some(name) if name.starts_with(&format!("{}-", stem_name)) => name,
        _ => return false,
    };
    if parent == standardize(&request.root) {
        return true;
    }
    if !request.legacy_roots.iter().any(|legacy| standardize(legacy) == parent) {
        return false;
    }
    if !fsutil::exists(folder) {
        return true;
    }
    let record = match record::read_record(&folder.join("CastorInstall.json")) {
        Ok(Some(record)) => record,
        _ => return false,
    };
    record.component == request.component && record.folder == folder_name
}

struct StagedLink {
    path: PathBuf,
    armed: bool,
}

impl Drop for StagedLink {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn create_symlink(target: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "symlink"))
    }
}

pub fn link_launch_entry(request: &LinkRequest) -> Result<(), LayoutError> {
    let selected = match record::selected(&request.root) {
        Ok(selected) => selected,
        Err(RecordError::InvalidManifest) => return Err(LayoutError::InvalidManifest),
        Err(RecordError::Decode) => return Err(LayoutError::Delegate),
    };
    match selected {
        Some(app) if app.folder == request.folder => {}
        _ => return Err(LayoutError::NotSelected),
    }
    let stem_name = stem(request.component);
    let link = request.launch_folder.join(format!("{}.app", stem_name));
    let target = request
        .root
        .join(&request.folder)
        .join(format!("{}.app", stem_name));
    match fs::read_link(&link) {
        Ok(existing) => {
            if !is_executable_link_entry(&link, &existing, request) {
                return Err(LayoutError::Occupied);
            }
        }
        Err(_) => {
            if fsutil::exists(&link) {
                return Err(LayoutError::Occupied);
            }
        }
    }
    fs::create_dir_all(&request.launch_folder).map_err(|_| LayoutError::Delegate)?;
    let uuid = fsutil::random_uuid()?;
    let staged = request.launch_folder.join(format!(".castor-link-{}", uuid));
    create_symlink(&target, &staged).map_err(|_| LayoutError::Delegate)?;
    let mut guard = StagedLink { path: staged.clone(), armed: true };
    if fsutil::replace_file_atomic(&staged, &link).is_err() {
        return Err(LayoutError::Occupied);
    }
    guard.armed = false;
    Ok(())
}

pub fn remove_launch_entry(
    folder: &str,
    component: Option<Component>,
    root: &std::path::Path,
    launch_folder: &std::path::Path,
) -> Result<(), LayoutError> {
    let stem_name = stem(component);
    let link = launch_folder.join(format!("{}.app", stem_name));
    let target = root.join(folder).join(format!("{}.app", stem_name));
    if let Ok(destination) = fs::read_link(&link) {
        if destination == target {
            let _ = fsutil::remove_path(&link);
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct RetireRequest {
    pub legacy_root: PathBuf,
    pub root: PathBuf,
    pub component: Option<Component>,
    pub empty_folders: Vec<PathBuf>,
}

pub fn parse_retire_request(data: &[u8]) -> Result<RetireRequest, KernelError> {
    if data.len() > 1024 * 1024 {
        return Err(KernelError::Limit("layout request bytes"));
    }
    let value = js::parse(data).map_err(|_| KernelError::InvalidArgument)?;
    if !matches!(value, JsonValue::Object(_)) {
        return Err(KernelError::InvalidArgument);
    }
    let legacy_text = js::required_string(&value, "legacy_root").map_err(|_| KernelError::InvalidArgument)?;
    let root_text = js::required_string(&value, "root").map_err(|_| KernelError::InvalidArgument)?;
    let code = js::required_u64(&value, "component").map_err(|_| KernelError::InvalidArgument)?;
    let component = if code <= 4 {
        Component::from_code(code as u8).ok_or(KernelError::InvalidArgument)?
    } else {
        return Err(KernelError::InvalidArgument);
    };
    let folders = js::required_array(&value, "empty_folders").map_err(|_| KernelError::InvalidArgument)?;
    let mut empty_folders = Vec::new();
    empty_folders.try_reserve_exact(folders.len()).map_err(|_| KernelError::Allocation)?;
    for item in folders {
        let text = item.as_str().map_err(|_| KernelError::InvalidArgument)?;
        if text.is_empty() {
            return Err(KernelError::InvalidArgument);
        }
        empty_folders.push(PathBuf::from(text));
    }
    if legacy_text.is_empty() || root_text.is_empty() {
        return Err(KernelError::InvalidArgument);
    }
    Ok(RetireRequest {
        legacy_root: PathBuf::from(legacy_text),
        root: PathBuf::from(root_text),
        component,
        empty_folders,
    })
}

/// Verified managed version folders under `legacy_root`, sorted by name.
fn legacy_versions(legacy_root: &std::path::Path, component: Option<Component>) -> Vec<PathBuf> {
    let prefix = format!("{}-", stem(component));
    let entries = match fs::read_dir(legacy_root) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = match entry.file_name().into_string() {
            Ok(name) if name.starts_with(&prefix) => name,
            _ => continue,
        };
        let folder = entry.path();
        let meta = match fs::symlink_metadata(&folder) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let record = match record::read_record(&folder.join("CastorInstall.json")) {
            Ok(Some(record)) => record,
            _ => continue,
        };
        if record.folder == name && record.component == component {
            found.push((name, folder));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.into_iter().map(|(_, path)| path).collect()
}

pub enum RetireAction {
    Trash(PathBuf),
    Done(u64),
    Error(u8),
}

enum Waiting {
    Folder(usize),
    Receipt,
    Meta,
}

/// Sequential state driver for `retireLegacyVersions`: returns Trash actions
/// for verified legacy version folders, then the receipt and metadata folder
/// when no legacy version remains, and finally removes empty helper folders.
/// All decisions stay in Rust; Swift only executes the Trash callback.
pub struct RetireState {
    request: RetireRequest,
    folders: Vec<PathBuf>,
    initialized: bool,
    index: usize,
    count: u64,
    waiting: Option<Waiting>,
}

impl RetireState {
    pub fn new(request: RetireRequest) -> Self {
        Self {
            request,
            folders: Vec::new(),
            initialized: false,
            index: 0,
            count: 0,
            waiting: None,
        }
    }

    pub fn start(&mut self) -> RetireAction {
        if !self.initialized {
            self.folders = legacy_versions(&self.request.legacy_root, self.request.component);
            self.initialized = true;
            self.index = 0;
        }
        self.next_action()
    }

    pub fn resume(&mut self, event: u32) -> RetireAction {
        match self.waiting.take() {
            Some(Waiting::Folder(index)) => {
                if event != 0 {
                    return RetireAction::Error(6);
                }
                if !fsutil::exists(&self.folders[index]) {
                    self.count += 1;
                }
                self.index = index + 1;
                self.next_action()
            }
            Some(Waiting::Receipt) => {
                if event != 0 {
                    return RetireAction::Error(6);
                }
                let meta = self.request.legacy_root.join(".CastorInstaller");
                self.waiting = Some(Waiting::Meta);
                RetireAction::Trash(meta)
            }
            Some(Waiting::Meta) => {
                if event != 0 {
                    return RetireAction::Error(6);
                }
                for folder in &self.request.empty_folders {
                    let entries = match fs::read_dir(folder) {
                        Ok(entries) => entries,
                        Err(_) => break,
                    };
                    let mut only_store = true;
                    for entry in entries.flatten() {
                        if entry.file_name() != std::ffi::OsStr::new(".DS_Store") {
                            only_store = false;
                            break;
                        }
                    }
                    if !only_store {
                        break;
                    }
                    let _ = fsutil::remove_path(folder);
                }
                RetireAction::Done(self.count)
            }
            None => RetireAction::Error(2),
        }
    }

    fn next_action(&mut self) -> RetireAction {
        if self.index < self.folders.len() {
            let index = self.index;
            self.waiting = Some(Waiting::Folder(index));
            return RetireAction::Trash(self.folders[index].clone());
        }
        let remaining = legacy_versions(&self.request.legacy_root, self.request.component);
        if !remaining.is_empty() {
            return RetireAction::Done(self.count);
        }
        let receipt = self.request.legacy_root.join("CurrentInstall.json");
        if matches!(record::read_record(&receipt), Ok(Some(_))) {
            self.waiting = Some(Waiting::Receipt);
            return RetireAction::Trash(receipt);
        }
        let meta = self.request.legacy_root.join(".CastorInstaller");
        self.waiting = Some(Waiting::Meta);
        RetireAction::Trash(meta)
    }
}
