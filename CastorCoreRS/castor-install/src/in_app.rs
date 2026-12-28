//! B-4 in-app setup records: `request.json`, `status.json` and per-request
//! `.cancel` files shared by the app and the bundled setup helper.
//!
//! Behaviour mirrors `InAppSetup` at Swift `14d2755`: request files expire
//! after 60 seconds, records are read only when the folder and the file are
//! not symlinks, are regular files of at most 8 KiB, and the folder is created
//! with mode 0700. `takeRequest` removes the request file after reading it,
//! even when the record is malformed or expired, unless the folder itself is
//! a symlink. JSON shapes and default dates match Swift's synthesized Codable
//! encoding (seconds since 2001-01-01), so either side can read the other's
//! files.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use castor_format::json::{JsonNumber, JsonValue};

use crate::fsutil;
use crate::json_support as js;
use crate::limits::{check_request_size, KernelError, MAX_REQUEST_BYTES, REQUEST_LIFETIME_SECONDS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InAppError {
    /// The target folder or record path is a symlink.
    RefusedLink,
    Invalid,
    /// Let Swift run its own implementation (keeps exact Foundation errors).
    Delegate,
    Kernel(KernelError),
}

impl From<KernelError> for InAppError {
    fn from(error: KernelError) -> Self {
        InAppError::Kernel(error)
    }
}

const ACTIONS: [&str; 3] = ["install", "repair", "remove"];
const COMPONENTS: [&str; 4] = ["NeuralTTS", "Feelings", "SeeThrough", "Depth"];
const PHASES: [&str; 10] = [
    "starting",
    "downloading",
    "verifying",
    "extracting",
    "reusing",
    "finishing",
    "readyToRestart",
    "finished",
    "failed",
    "cancelled",
];
const FAILURES: [&str; 11] = [
    "noRelease",
    "invalidManifest",
    "download",
    "offline",
    "integrity",
    "missingApp",
    "busy",
    "unsupported",
    "unpack",
    "noSpace",
    "other",
];

fn contains(list: &[&str], value: &str) -> bool {
    list.contains(&value)
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

fn canonical_uuid(text: &str) -> Option<String> {
    fsutil::uppercase_uuid(text)
}

fn request_path(directory: &Path) -> PathBuf {
    directory.join("request.json")
}

fn status_path(directory: &Path) -> PathBuf {
    directory.join("status.json")
}

fn cancel_path(directory: &Path, id: &str) -> PathBuf {
    directory.join(format!("{}.cancel", id))
}

fn write_atomic(directory: &Path, file: &Path, data: &[u8]) -> Result<(), InAppError> {
    // Swift creates the directory first, then refuses links, then writes
    // with .atomic (temp file, rename, mode 0644 under the default umask).
    if !fsutil::exists(directory) {
        // Foundation applies the 0700 attributes to every folder it creates,
        // including missing intermediate parents.
        let mut missing: Vec<PathBuf> = Vec::new();
        let mut current = Some(directory);
        while let Some(path) = current {
            if fsutil::exists(path) {
                break;
            }
            missing.push(path.to_path_buf());
            current = path.parent();
        }
        missing.reverse();
        for path in missing {
            match fs::create_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(InAppError::Delegate),
            }
            #[cfg(not(windows))]
            {
                if fsutil::set_mode(&path, 0o700).is_err() {
                    return Err(InAppError::Delegate);
                }
            }
        }
    }
    if is_link(directory) || is_link(file) {
        return Err(InAppError::RefusedLink);
    }
    if !directory.is_dir() {
        return Err(InAppError::Delegate);
    }
    let temp_name = format!(".tmp-{}", fsutil::random_uuid()?);
    let staging = directory.join(temp_name);
    let mut handle = match OpenOptions::new().write(true).create_new(true).open(&staging) {
        Ok(handle) => handle,
        Err(_) => return Err(InAppError::Delegate),
    };
    if handle.write_all(data).is_err() {
        drop(handle);
        let _ = fs::remove_file(&staging);
        return Err(InAppError::Delegate);
    }
    drop(handle);
    if fs::rename(&staging, file).is_err() {
        let _ = fs::remove_file(&staging);
        return Err(InAppError::Delegate);
    }
    if let Some(parent) = file.parent() {
        let _ = fsutil::flush_path(parent);
    }
    Ok(())
}

fn read_record_bytes(directory: &Path, file: &Path) -> Option<Vec<u8>> {
    if is_link(directory) || is_link(file) {
        return None;
    }
    let meta = fs::metadata(file).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MAX_REQUEST_BYTES as u64 {
        return None;
    }
    check_request_size(meta.len() as usize).ok()?;
    let mut data = Vec::new();
    data.try_reserve_exact(meta.len() as usize).ok()?;
    let mut handle = fs::File::open(file).ok()?;
    use std::io::Read;
    handle.read_to_end(&mut data).ok()?;
    Some(data)
}

#[derive(Debug, Clone)]
pub struct Request {
    pub id: String,
    pub parent_pid: i32,
    pub action: String,
    pub component: Option<String>,
    pub created_at: f64,
}

#[derive(Debug, Clone)]
pub struct Status {
    pub id: String,
    pub phase: String,
    pub received: i64,
    pub total: i64,
    pub version: Option<String>,
    pub failure: Option<String>,
    pub diagnostic: Option<String>,
}

impl Request {
    fn decode(value: &JsonValue) -> Result<Self, ()> {
        if !matches!(value, JsonValue::Object(_)) {
            return Err(());
        }
        let id_text = js::required_string(value, "id")?;
        let id = canonical_uuid(&id_text).ok_or(())?;
        let parent_pid = js::required_i32(value, "parentPID")?;
        let action = js::required_string(value, "action")?;
        if !contains(&ACTIONS, &action) {
            return Err(());
        }
        let component = match js::optional_string(value, "component")? {
            Some(raw) => {
                if !contains(&COMPONENTS, &raw) {
                    return Err(());
                }
                Some(raw)
            }
            None => None,
        };
        let created_at = js::required_f64(value, "createdAt")?;
        Ok(Self { id, parent_pid, action, component, created_at })
    }

    fn encode(&self) -> Result<Vec<u8>, ()> {
        let mut entries: Vec<(String, JsonValue)> = Vec::new();
        entries.try_reserve(5).map_err(|_| ())?;
        entries.push(("id".to_string(), JsonValue::String(self.id.clone())));
        entries.push((
            "parentPID".to_string(),
            JsonValue::Number(JsonNumber::Int(i64::from(self.parent_pid))),
        ));
        entries.push(("action".to_string(), JsonValue::String(self.action.clone())));
        if let Some(component) = &self.component {
            entries.push(("component".to_string(), JsonValue::String(component.clone())));
        }
        entries.push((
            "createdAt".to_string(),
            JsonValue::Number(JsonNumber::Float(self.created_at)),
        ));
        js::write_compact(&JsonValue::Object(entries))
    }
}

impl Status {
    fn decode(value: &JsonValue) -> Result<Self, ()> {
        if !matches!(value, JsonValue::Object(_)) {
            return Err(());
        }
        let id_text = js::required_string(value, "id")?;
        let id = canonical_uuid(&id_text).ok_or(())?;
        let phase = js::required_string(value, "phase")?;
        if !contains(&PHASES, &phase) {
            return Err(());
        }
        let received = js::required_i64(value, "received")?;
        let total = js::required_i64(value, "total")?;
        let version = js::optional_string(value, "version")?;
        let failure = match js::optional_string(value, "failure")? {
            Some(raw) => {
                if !contains(&FAILURES, &raw) {
                    return Err(());
                }
                Some(raw)
            }
            None => None,
        };
        let diagnostic = js::optional_string(value, "diagnostic")?;
        Ok(Self { id, phase, received, total, version, failure, diagnostic })
    }

    fn encode(&self) -> Result<Vec<u8>, ()> {
        let mut entries: Vec<(String, JsonValue)> = Vec::new();
        entries.try_reserve(7).map_err(|_| ())?;
        entries.push(("id".to_string(), JsonValue::String(self.id.clone())));
        entries.push(("phase".to_string(), JsonValue::String(self.phase.clone())));
        entries.push(("received".to_string(), JsonValue::Number(JsonNumber::Int(self.received))));
        entries.push(("total".to_string(), JsonValue::Number(JsonNumber::Int(self.total))));
        if let Some(version) = &self.version {
            entries.push(("version".to_string(), JsonValue::String(version.clone())));
        }
        if let Some(failure) = &self.failure {
            entries.push(("failure".to_string(), JsonValue::String(failure.clone())));
        }
        if let Some(diagnostic) = &self.diagnostic {
            entries.push(("diagnostic".to_string(), JsonValue::String(diagnostic.clone())));
        }
        js::write_compact(&JsonValue::Object(entries))
    }
}

pub fn submit(request_json: &[u8], directory: &Path) -> Result<(), InAppError> {
    let value = js::parse(request_json).map_err(|_| InAppError::Invalid)?;
    let request = Request::decode(&value).map_err(|_| InAppError::Invalid)?;
    let request_bytes = request.encode().map_err(|_| InAppError::Kernel(KernelError::Allocation))?;
    let status = Status {
        id: request.id.clone(),
        phase: "starting".to_string(),
        received: 0,
        total: 0,
        version: None,
        failure: None,
        diagnostic: None,
    };
    let status_bytes = status.encode().map_err(|_| InAppError::Kernel(KernelError::Allocation))?;
    write_atomic(directory, &status_path(directory), &status_bytes)?;
    write_atomic(directory, &request_path(directory), &request_bytes)
}

pub fn withdraw(directory: &Path) {
    let _ = fsutil::remove_path(&request_path(directory));
}

pub fn take_request(directory: &Path, now_reference: f64) -> Result<Option<Vec<u8>>, InAppError> {
    if !now_reference.is_finite() {
        return Err(InAppError::Invalid);
    }
    let file = request_path(directory);
    let decoded = read_record_bytes(directory, &file)
        .and_then(|data| js::parse(&data).ok())
        .and_then(|value| Request::decode(&value).ok());
    if !is_link(directory) {
        let _ = fsutil::remove_path(&file);
    }
    let request = match decoded {
        Some(request) => request,
        None => return Ok(None),
    };
    let fresh = (now_reference - request.created_at).abs() <= f64::from(REQUEST_LIFETIME_SECONDS);
    if request.parent_pid <= 1 || !fresh {
        return Ok(None);
    }
    let encoded = request.encode().map_err(|_| InAppError::Kernel(KernelError::Allocation))?;
    Ok(Some(encoded))
}

pub fn report(status_json: &[u8], directory: &Path) -> Result<(), InAppError> {
    let value = js::parse(status_json).map_err(|_| InAppError::Invalid)?;
    let status = Status::decode(&value).map_err(|_| InAppError::Invalid)?;
    let bytes = status.encode().map_err(|_| InAppError::Kernel(KernelError::Allocation))?;
    write_atomic(directory, &status_path(directory), &bytes)
}

pub fn status(id: &str, directory: &Path) -> Result<Option<Vec<u8>>, InAppError> {
    let wanted = match canonical_uuid(id) {
        Some(id) => id,
        None => return Ok(None),
    };
    let file = status_path(directory);
    let status = match read_record_bytes(directory, &file)
        .and_then(|data| js::parse(&data).ok())
        .and_then(|value| Status::decode(&value).ok())
    {
        Some(status) => status,
        None => return Ok(None),
    };
    if status.id != wanted {
        return Ok(None);
    }
    let encoded = status.encode().map_err(|_| InAppError::Kernel(KernelError::Allocation))?;
    Ok(Some(encoded))
}

pub fn cancel(id: &str, directory: &Path) -> Result<(), InAppError> {
    let id = canonical_uuid(id).ok_or(InAppError::Invalid)?;
    write_atomic(directory, &cancel_path(directory, &id), &[])
}

pub fn is_cancelled(id: &str, directory: &Path) -> Result<bool, InAppError> {
    let id = canonical_uuid(id).ok_or(InAppError::Invalid)?;
    Ok(fsutil::exists(&cancel_path(directory, &id)))
}

pub fn clear_cancel(id: &str, directory: &Path) -> Result<(), InAppError> {
    let id = canonical_uuid(id).ok_or(InAppError::Invalid)?;
    let _ = fsutil::remove_path(&cancel_path(directory, &id));
    Ok(())
}

/// Keeps an unused-import warning away on platforms without Unix modes.
#[allow(dead_code)]
fn _unused(_: io::Error, _: BTreeSet<u8>) {}
