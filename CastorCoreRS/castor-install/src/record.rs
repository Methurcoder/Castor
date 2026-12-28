//! `DesktopInstalledApp` records (`CastorInstall.json`, `CurrentInstall.json`,
//! `PreviousInstall.json`) and the helper-component definition shared with
//! Swift's `DesktopInstaller`.

use std::collections::BTreeMap;
use std::path::Path;

use castor_format::json::JsonValue;

use crate::fsutil::{self, is_uuid_text};
use crate::json_support as js;
use crate::version::valid_version;

const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;

/// `DesktopHelperComponent` raw values and stems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    NeuralTts,
    Feelings,
    SeeThrough,
    Depth,
}

impl Component {
    pub fn from_code(code: u8) -> Option<Option<Self>> {
        match code {
            0 => Some(None),
            1 => Some(Some(Self::NeuralTts)),
            2 => Some(Some(Self::Feelings)),
            3 => Some(Some(Self::SeeThrough)),
            4 => Some(Some(Self::Depth)),
            _ => None,
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::NeuralTts => 1,
            Self::Feelings => 2,
            Self::SeeThrough => 3,
            Self::Depth => 4,
        }
    }

    pub fn raw(self) -> &'static str {
        match self {
            Self::NeuralTts => "NeuralTTS",
            Self::Feelings => "Feelings",
            Self::SeeThrough => "SeeThrough",
            Self::Depth => "Depth",
        }
    }

    pub fn from_raw(text: &str) -> Option<Self> {
        match text {
            "NeuralTTS" => Some(Self::NeuralTts),
            "Feelings" => Some(Self::Feelings),
            "SeeThrough" => Some(Self::SeeThrough),
            "Depth" => Some(Self::Depth),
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

    pub fn is_app(self) -> bool {
        matches!(self, Self::NeuralTts)
    }

    /// Mirrors `DesktopHelperComponent.executable(platform:)`.
    pub fn executable(self, platform: &str) -> String {
        match self {
            Self::SeeThrough => "parts.json".to_string(),
            Self::Depth => "depth.json".to_string(),
            Self::Feelings => "feelings.json".to_string(),
            Self::NeuralTts => {
                if platform.starts_with("macos") {
                    format!("{}.app/Contents/MacOS/{}", self.stem(), self.stem())
                } else {
                    format!("{}.exe", self.stem())
                }
            }
        }
    }
}

/// One `DesktopInstalledApp` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub version: String,
    pub platform: String,
    pub folder: String,
    pub component: Option<Component>,
    pub files: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordError {
    InvalidManifest,
    Decode,
}

impl InstalledApp {
    pub fn encode(&self) -> Result<Vec<u8>, ()> {
        let mut entries: Vec<(String, JsonValue)> = Vec::new();
        entries.try_reserve(5).map_err(|_| ())?;
        entries.push(("version".to_string(), JsonValue::String(self.version.clone())));
        entries.push(("platform".to_string(), JsonValue::String(self.platform.clone())));
        entries.push(("folder".to_string(), JsonValue::String(self.folder.clone())));
        if let Some(component) = self.component {
            entries.push(("component".to_string(), JsonValue::String(component.raw().to_string())));
        }
        if let Some(files) = &self.files {
            let mut items: Vec<(String, JsonValue)> = Vec::new();
            items.try_reserve(files.len()).map_err(|_| ())?;
            for (path, sha) in files {
                items.push((path.clone(), JsonValue::String(sha.clone())));
            }
            entries.push(("files".to_string(), JsonValue::Object(items)));
        }
        js::write_compact(&JsonValue::Object(entries))
    }
}

/// Decodes the `DesktopInstalledApp` JSON value without applying
/// `readRecord`'s folder/version guards (uninstall decodes its marker
/// directly, like Swift).
pub fn decode_app(value: &JsonValue) -> Result<InstalledApp, ()> {
    let version = js::required_string(value, "version")?;
    let platform = js::required_string(value, "platform")?;
    let folder = js::required_string(value, "folder")?;
    let component = match js::optional_string(value, "component")? {
        Some(raw) => Some(Component::from_raw(&raw).ok_or(())?),
        None => None,
    };
    let files = match js::get(value, "files") {
        None | Some(JsonValue::Null) => None,
        Some(item @ JsonValue::Object(_)) => {
            let mut map = BTreeMap::new();
            for (key, value) in js::object(item)? {
                match value {
                    JsonValue::String(text) => {
                        map.insert(key.clone(), text.clone());
                    }
                    _ => return Err(()),
                }
            }
            Some(map)
        }
        _ => return Err(()),
    };
    Ok(InstalledApp { version, platform, folder, component, files })
}

pub fn platform_valid(platform: &str) -> bool {
    matches!(platform, "macos_arm64" | "macos_x86_64" | "windows_x86_64")
}

pub fn folder_valid(component: Option<Component>, version: &str, platform: &str, folder: &str) -> bool {
    let stem = component.map(Component::stem).unwrap_or("Castor");
    let base = format!("{}-{}-{}", stem, version, platform);
    if folder == base {
        return true;
    }
    match folder.strip_prefix(&base).and_then(|rest| rest.strip_prefix("-repair-")) {
        Some(suffix) => is_uuid_text(suffix),
        None => false,
    }
}

/// Mirrors `DesktopInstaller.readRecord`: `Ok(None)` when the path does not
/// exist (following symlinks), `InvalidManifest` for a link or failed guard,
/// `Decode` for JSON/decoding failures.
pub fn read_record(path: &Path) -> Result<Option<InstalledApp>, RecordError> {
    if !fsutil::exists(path) {
        return Ok(None);
    }
    if fsutil::is_symlink(path) {
        return Err(RecordError::InvalidManifest);
    }
    let data = fsutil::read_limited(path, MAX_RECORD_BYTES).ok_or(RecordError::InvalidManifest)?;
    let value = js::parse(&data).map_err(|_| RecordError::Decode)?;
    let app = decode_app(&value).map_err(|_| RecordError::Decode)?;
    if !valid_version(&app.version)
        || !platform_valid(&app.platform)
        || !folder_valid(app.component, &app.version, &app.platform, &app.folder)
        || app.folder.contains('/')
        || app.folder.contains('\\')
        || app.folder.contains(':')
        || app.folder == "."
        || app.folder == ".."
    {
        return Err(RecordError::InvalidManifest);
    }
    Ok(Some(app))
}

/// `DesktopInstaller.selected`: metadata selection first (only when the file
/// exists), then the legacy `CurrentInstall.json`.
pub fn selected(root: &Path) -> Result<Option<InstalledApp>, RecordError> {
    let file = root.join(".CastorInstaller").join("CurrentInstall.json");
    if fsutil::exists(&file) {
        return read_record(&file);
    }
    read_record(&root.join("CurrentInstall.json"))
}
