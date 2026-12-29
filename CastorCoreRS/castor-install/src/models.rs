//! B-6 model files: locate, read and validate `parts.json`, `depth.json`,
//! `feelings.json` and the platform model files.
//!
//! Environment variables and candidate folder lists stay in Swift. Rust
//! receives the candidate folders and applies the same search rules:
//! `PartModelFiles` / `PartDepthFiles` accept the first folder whose
//! description is valid and whose platform model files exist; `FeelingModelFiles`
//! accepts the first folder whose `feelings.json` is valid (Swift still loads
//! the tokenizer file).
//!
//! Validation mirrors `PartModelDescription.validate()`,
//! `PartDepthDescription.validate()` and `FeelingModelFiles.init` at Swift
//! `14d2755`. JSON decoding differences are handed back to Swift (`Delegate`)
//! so a Swift-accepted description keeps its exact decoding behaviour; only
//! descriptions Rust successfully decoded and then refused in `validate()` are
//! reported as `Invalid(reason)` with the Swift error message text.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use castor_format::json::JsonValue;

use crate::fsutil;
use crate::json_support as js;
use crate::limits::KernelError;

const MAX_DESCRIPTION_BYTES: u64 = 1_048_576;
const MAX_FEELINGS_BYTES: u64 = 1_048_576;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelOutcome {
    Valid,
    Invalid(String),
    Delegate,
}

fn read_description(directory: &Path, name: &str, oversized_reason: &str) -> Result<Option<Vec<u8>>, KernelError> {
    let path = directory.join(name);
    let size = match std::fs::metadata(&path) {
        Ok(meta) => meta.len() as i64,
        Err(_) => 0,
    };
    if size <= 0 || size as u64 > MAX_DESCRIPTION_BYTES {
        return Ok(None);
    }
    let _ = oversized_reason;
    match std::fs::read(&path) {
        Ok(bytes) => {
            if bytes.len() as u64 > MAX_DESCRIPTION_BYTES {
                return Ok(None);
            }
            let mut owned = Vec::new();
            owned.try_reserve_exact(bytes.len()).map_err(|_| KernelError::Allocation)?;
            owned.extend_from_slice(&bytes);
            Ok(Some(owned))
        }
        Err(_) => {
            // A directory or unreadable file: let Swift reproduce its error.
            Err(KernelError::Delegate)
        }
    }
}

fn required_string(value: &JsonValue, key: &str) -> Result<String, ()> {
    js::required_string(value, key)
}

fn optional_string(value: &JsonValue, key: &str) -> Result<Option<String>, ()> {
    js::optional_string(value, key)
}

fn required_i64(value: &JsonValue, key: &str) -> Result<i64, ()> {
    js::required_i64(value, key)
}

fn required_f32(value: &JsonValue, key: &str) -> Result<f32, ()> {
    js::required_f32(value, key)
}

fn optional_f32(value: &JsonValue, key: &str) -> Result<Option<f32>, ()> {
    js::optional_f32(value, key)
}

fn required_string_array(value: &JsonValue, key: &str) -> Result<Vec<String>, ()> {
    let items = js::required_array(value, key)?;
    let mut out = Vec::new();
    out.try_reserve_exact(items.len()).map_err(|_| ())?;
    for item in items {
        match item {
            JsonValue::String(text) => out.push(text.clone()),
            _ => return Err(()),
        }
    }
    Ok(out)
}

#[allow(dead_code)]
struct Student {
    model: String,
    onnx: Option<String>,
    input: String,
    output: String,
    height: i64,
    width: i64,
    tags: Vec<String>,
    _crop_threshold: Option<f32>,
}

#[allow(dead_code)]
struct Refiner {
    model: String,
    onnx: Option<String>,
    input: String,
    output: String,
    tile: i64,
    overlap: i64,
    factor: f32,
    cull: f32,
}

#[allow(dead_code)]
struct PartDescription {
    format: i64,
    name: String,
    version: String,
    precision: Option<String>,
    canvas_long_side: i64,
    canvas_multiple: i64,
    body: Student,
    head: Student,
    refiner: Refiner,
    draw_order: Vec<String>,
}

fn decode_student(value: &JsonValue) -> Result<Student, ()> {
    if !matches!(value, JsonValue::Object(_)) {
        return Err(());
    }
    Ok(Student {
        model: required_string(value, "model")?,
        onnx: optional_string(value, "onnx")?,
        input: required_string(value, "input")?,
        output: required_string(value, "output")?,
        height: required_i64(value, "height")?,
        width: required_i64(value, "width")?,
        tags: required_string_array(value, "tags")?,
        _crop_threshold: optional_f32(value, "cropThreshold")?,
    })
}

fn decode_refiner(value: &JsonValue) -> Result<Refiner, ()> {
    if !matches!(value, JsonValue::Object(_)) {
        return Err(());
    }
    Ok(Refiner {
        model: required_string(value, "model")?,
        onnx: optional_string(value, "onnx")?,
        input: required_string(value, "input")?,
        output: required_string(value, "output")?,
        tile: required_i64(value, "tile")?,
        overlap: required_i64(value, "overlap")?,
        factor: required_f32(value, "factor")?,
        cull: required_f32(value, "cull")?,
    })
}

fn decode_parts(value: &JsonValue) -> Result<PartDescription, ()> {
    if !matches!(value, JsonValue::Object(_)) {
        return Err(());
    }
    let body = js::get(value, "body").ok_or(())?;
    let head = js::get(value, "head").ok_or(())?;
    let refiner = js::get(value, "refiner").ok_or(())?;
    Ok(PartDescription {
        format: required_i64(value, "format")?,
        name: required_string(value, "name")?,
        version: required_string(value, "version")?,
        precision: optional_string(value, "precision")?,
        canvas_long_side: required_i64(value, "canvasLongSide")?,
        canvas_multiple: required_i64(value, "canvasMultiple")?,
        body: decode_student(body)?,
        head: decode_student(head)?,
        refiner: decode_refiner(refiner)?,
        draw_order: required_string_array(value, "drawOrder")?,
    })
}

fn model_name_valid(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains("..") && !name.contains(':')
}

fn validate_parts(parts: &PartDescription) -> Result<(), String> {
    if parts.format != 1 {
        return Err(format!("format {}", parts.format));
    }
    if !(256..=4096).contains(&parts.canvas_long_side) || !(1..=256).contains(&parts.canvas_multiple) {
        return Err("canvas size".to_string());
    }
    for student in [&parts.body, &parts.head] {
        if !(16..=2048).contains(&student.height)
            || !(16..=2048).contains(&student.width)
            || student.tags.is_empty()
        {
            return Err("student size".to_string());
        }
    }
    if !parts.body.tags.iter().any(|tag| tag == "head") {
        return Err("no head part in the body pass".to_string());
    }
    let overlap_twice = parts.refiner.overlap.checked_mul(2);
    if parts.refiner.tile < 16
        || parts.refiner.tile > 1024
        || parts.refiner.overlap < 1
        || overlap_twice.map(|value| value >= parts.refiner.tile).unwrap_or(true)
        || !parts.refiner.factor.is_finite()
        || parts.refiner.factor < 1.0
        || !parts.refiner.cull.is_finite()
    {
        return Err("refiner tiles".to_string());
    }
    let mut tags: Vec<&String> = Vec::new();
    tags.extend(parts.body.tags.iter());
    tags.extend(parts.head.tags.iter());
    let mut unique: BTreeSet<&str> = BTreeSet::new();
    for tag in &tags {
        if !unique.insert(tag.as_str()) {
            return Err("repeated part names".to_string());
        }
    }
    let mut order_seen: BTreeSet<&str> = BTreeSet::new();
    for name in &parts.draw_order {
        if !order_seen.insert(name.as_str()) || !unique.contains(name.as_str()) {
            return Err("draw order".to_string());
        }
    }
    let mut names: Vec<&str> = vec![&parts.body.model, &parts.head.model, &parts.refiner.model];
    if let Some(name) = &parts.body.onnx {
        names.push(name);
    }
    if let Some(name) = &parts.head.onnx {
        names.push(name);
    }
    if let Some(name) = &parts.refiner.onnx {
        names.push(name);
    }
    if names.iter().any(|name| !model_name_valid(name)) {
        return Err("model file name".to_string());
    }
    Ok(())
}

pub fn validate_parts_file(directory: &Path) -> Result<ModelOutcome, KernelError> {
    let data = match read_description(directory, "parts.json", "missing or oversized") {
        Ok(Some(data)) => data,
        Ok(None) => return Ok(ModelOutcome::Invalid("missing or oversized".to_string())),
        Err(KernelError::Delegate) => return Ok(ModelOutcome::Delegate),
        Err(error) => return Err(error),
    };
    let value = match js::parse(&data) {
        Ok(value) => value,
        Err(_) => return Ok(ModelOutcome::Delegate),
    };
    let parts = match decode_parts(&value) {
        Ok(parts) => parts,
        Err(_) => return Ok(ModelOutcome::Delegate),
    };
    match validate_parts(&parts) {
        Ok(()) => Ok(ModelOutcome::Valid),
        Err(reason) => Ok(ModelOutcome::Invalid(reason)),
    }
}

struct DepthDescription {
    format: i64,
    model: String,
    onnx: Option<String>,
    height: i64,
    width: i64,
    input_tags: Vec<String>,
    depth_tags: Vec<String>,
    fixed: Option<Vec<(String, f32)>>,
}

fn decode_depth(value: &JsonValue) -> Result<DepthDescription, ()> {
    if !matches!(value, JsonValue::Object(_)) {
        return Err(());
    }
    let fixed = match js::get(value, "fixed") {
        None | Some(JsonValue::Null) => None,
        Some(item @ JsonValue::Object(_)) => {
            let entries = js::object(item)?;
            let mut map: Vec<(String, f32)> = Vec::new();
            map.try_reserve_exact(entries.len()).map_err(|_| ())?;
            for (key, item) in entries {
                match item {
                    JsonValue::Number(number) => map.push((key.clone(), number.as_f32().map_err(|_| ())?)),
                    _ => return Err(()),
                }
            }
            Some(map)
        }
        _ => return Err(()),
    };
    Ok(DepthDescription {
        format: required_i64(value, "format")?,
        model: required_string(value, "model")?,
        onnx: optional_string(value, "onnx")?,
        height: required_i64(value, "height")?,
        width: required_i64(value, "width")?,
        input_tags: required_string_array(value, "inputTags")?,
        depth_tags: required_string_array(value, "depthTags")?,
        fixed,
    })
}

fn validate_depth(depth: &DepthDescription) -> Result<(), String> {
    if depth.format != 1 {
        return Err(format!("depth format {}", depth.format));
    }
    let shape_ok = (16..=2048).contains(&depth.height)
        && (16..=2048).contains(&depth.width)
        && !depth.input_tags.is_empty()
        && !depth.depth_tags.is_empty();
    if !shape_ok {
        return Err("depth model shape".to_string());
    }
    let mut input_unique: BTreeSet<&str> = BTreeSet::new();
    for tag in &depth.input_tags {
        if !input_unique.insert(tag.as_str()) {
            return Err("depth model shape".to_string());
        }
    }
    let mut depth_unique: BTreeSet<&str> = BTreeSet::new();
    for tag in &depth.depth_tags {
        if !depth_unique.insert(tag.as_str()) || !input_unique.contains(tag.as_str()) {
            return Err("depth model shape".to_string());
        }
    }
    let mut names: Vec<&str> = vec![&depth.model];
    if let Some(name) = &depth.onnx {
        names.push(name);
    }
    if names.iter().any(|name| !model_name_valid(name)) {
        return Err("model file name".to_string());
    }
    if let Some(fixed) = &depth.fixed {
        if fixed
            .iter()
            .any(|(_, value)| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return Err("fixed depths".to_string());
        }
    }
    Ok(())
}

pub fn validate_depth_file(directory: &Path) -> Result<ModelOutcome, KernelError> {
    let data = match read_description(directory, "depth.json", "depth.json missing or oversized") {
        Ok(Some(data)) => data,
        Ok(None) => return Ok(ModelOutcome::Invalid("depth.json missing or oversized".to_string())),
        Err(KernelError::Delegate) => return Ok(ModelOutcome::Delegate),
        Err(error) => return Err(error),
    };
    let value = match js::parse(&data) {
        Ok(value) => value,
        Err(_) => return Ok(ModelOutcome::Delegate),
    };
    let depth = match decode_depth(&value) {
        Ok(depth) => depth,
        Err(_) => return Ok(ModelOutcome::Delegate),
    };
    match validate_depth(&depth) {
        Ok(()) => Ok(ModelOutcome::Valid),
        Err(reason) => Ok(ModelOutcome::Invalid(reason)),
    }
}

const FEELINGS: [&str; 9] = [
    "neutral",
    "happy",
    "sad",
    "angry",
    "surprised",
    "thoughtful",
    "embarrassed",
    "frustrated",
    "jealous",
];

pub fn validate_feelings_file(directory: &Path) -> Result<ModelOutcome, KernelError> {
    let path = directory.join("feelings.json");
    let meta = match std::fs::metadata(&path) {
        Ok(meta) => meta,
        Err(_) => return Ok(ModelOutcome::Delegate),
    };
    if !meta.is_file() || meta.len() > MAX_FEELINGS_BYTES {
        return Ok(ModelOutcome::Delegate);
    }
    let mut data = Vec::new();
    data.try_reserve_exact(meta.len() as usize).map_err(|_| KernelError::Allocation)?;
    match std::fs::read(&path) {
        Ok(bytes) => data.extend_from_slice(&bytes),
        Err(_) => return Ok(ModelOutcome::Delegate),
    }
    let value = match js::parse(&data) {
        Ok(value) => value,
        Err(_) => return Ok(ModelOutcome::Delegate),
    };
    if !matches!(value, JsonValue::Object(_)) {
        return Ok(ModelOutcome::Delegate);
    }
    let feelings = match required_string_array(&value, "feelings") {
        Ok(items) => items,
        Err(()) => return Ok(ModelOutcome::Delegate),
    };
    match js::get(&value, "max_tokens") {
        None | Some(JsonValue::Null) => {}
        Some(JsonValue::Number(number)) => {
            if number.as_i64().is_err() {
                return Ok(ModelOutcome::Delegate);
            }
        }
        _ => return Ok(ModelOutcome::Delegate),
    }
    let mut known = 0usize;
    for feeling in &feelings {
        if FEELINGS.contains(&feeling.as_str()) {
            known += 1;
        }
    }
    if known != feelings.len() || feelings.is_empty() {
        return Ok(ModelOutcome::Invalid(
            "feelings.json names a feeling Castor does not know".to_string(),
        ));
    }
    Ok(ModelOutcome::Valid)
}

fn decode_candidates(data: &[u8]) -> Result<Vec<PathBuf>, KernelError> {
    if data.len() > 8 * 1024 * 1024 {
        return Err(KernelError::Limit("candidates bytes"));
    }
    let value = js::parse(data).map_err(|_| KernelError::InvalidArgument)?;
    let items = match value {
        JsonValue::Array(items) => items,
        _ => return Err(KernelError::InvalidArgument),
    };
    if items.len() > 1024 {
        return Err(KernelError::Limit("candidates count"));
    }
    let mut candidates = Vec::new();
    candidates.try_reserve_exact(items.len()).map_err(|_| KernelError::Allocation)?;
    for item in items {
        let text = item.as_str().map_err(|_| KernelError::InvalidArgument)?;
        if text.is_empty() {
            return Err(KernelError::InvalidArgument);
        }
        candidates.push(PathBuf::from(text));
    }
    Ok(candidates)
}

fn parts_models_present(directory: &Path, value: &JsonValue, runtime: u8) -> Result<bool, KernelError> {
    let parts = match decode_parts(value) {
        Ok(parts) => parts,
        Err(_) => return Ok(false),
    };
    if validate_parts(&parts).is_err() {
        return Ok(false);
    }
    match runtime {
        0 => {
            for name in [&parts.body.model, &parts.head.model, &parts.refiner.model] {
                if !fsutil::exists(&directory.join(name)) {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        1 => {
            let names = [
                parts.body.onnx.as_ref(),
                parts.head.onnx.as_ref(),
                parts.refiner.onnx.as_ref(),
            ];
            for name in names {
                let name = match name {
                    Some(name) => name,
                    None => return Ok(false),
                };
                if !fsutil::exists(&directory.join(name)) {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        _ => Err(KernelError::InvalidArgument),
    }
}

pub fn locate_parts(candidates: &[PathBuf], runtime: u8) -> Result<Option<usize>, KernelError> {
    if runtime > 1 {
        return Err(KernelError::InvalidArgument);
    }
    for (index, directory) in candidates.iter().enumerate() {
        let data = match read_description(directory, "parts.json", "missing or oversized") {
            Ok(Some(data)) => data,
            Ok(None) | Err(KernelError::Delegate) => continue,
            Err(error) => return Err(error),
        };
        let value = match js::parse(&data) {
            Ok(value) => value,
            Err(_) => continue,
        };
        if parts_models_present(directory, &value, runtime)? {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

pub fn locate_depth(candidates: &[PathBuf], runtime: u8) -> Result<Option<usize>, KernelError> {
    if runtime > 1 {
        return Err(KernelError::InvalidArgument);
    }
    for (index, directory) in candidates.iter().enumerate() {
        let data = match read_description(directory, "depth.json", "depth.json missing or oversized") {
            Ok(Some(data)) => data,
            Ok(None) | Err(KernelError::Delegate) => continue,
            Err(error) => return Err(error),
        };
        let value = match js::parse(&data) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let depth = match decode_depth(&value) {
            Ok(depth) => depth,
            Err(_) => continue,
        };
        if validate_depth(&depth).is_err() {
            continue;
        }
        let present = if runtime == 0 {
            fsutil::exists(&directory.join(&depth.model))
        } else {
            match &depth.onnx {
                Some(name) => fsutil::exists(&directory.join(name)),
                None => false,
            }
        };
        if present {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

pub fn locate_feelings(candidates: &[PathBuf]) -> Result<Option<usize>, KernelError> {
    for (index, directory) in candidates.iter().enumerate() {
        match validate_feelings_file(directory)? {
            ModelOutcome::Valid => return Ok(Some(index)),
            ModelOutcome::Invalid(_) | ModelOutcome::Delegate => continue,
        }
    }
    Ok(None)
}

pub fn parse_candidates_json(data: &[u8]) -> Result<Vec<PathBuf>, KernelError> {
    decode_candidates(data)
}
