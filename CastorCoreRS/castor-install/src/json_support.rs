//! Small typed accessors over `castor_format::json` for the phase 5 install
//! records and requests. Synthesized Swift `Codable` rules are mirrored:
//! required non-optional keys must be present with the right type, optional
//! keys may be missing or null, unknown keys are ignored and duplicate keys
//! keep their first value (handled by the shared reader).

use castor_format::json::{parse_json, write_json, JsonValue, JsonWriteOptions};

pub(crate) fn parse(data: &[u8]) -> Result<JsonValue, ()> {
    parse_json(data).map_err(|_| ())
}

pub(crate) fn object<'a>(value: &'a JsonValue) -> Result<&'a [(String, JsonValue)], ()> {
    value.as_object().map_err(|_| ())
}

#[allow(dead_code)]
pub(crate) fn field<'a>(value: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    value.get(key)
}

pub(crate) fn required_string(value: &JsonValue, key: &str) -> Result<String, ()> {
    match value.get(key) {
        Some(JsonValue::String(text)) => Ok(text.clone()),
        _ => Err(()),
    }
}

pub(crate) fn optional_string(value: &JsonValue, key: &str) -> Result<Option<String>, ()> {
    match value.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(text)) => Ok(Some(text.clone())),
        _ => Err(()),
    }
}

pub(crate) fn required_i64(value: &JsonValue, key: &str) -> Result<i64, ()> {
    match value.get(key) {
        Some(JsonValue::Number(number)) => number.as_i64().map_err(|_| ()),
        _ => Err(()),
    }
}

pub(crate) fn required_i32(value: &JsonValue, key: &str) -> Result<i32, ()> {
    match value.get(key) {
        Some(JsonValue::Number(number)) => number.as_i32().map_err(|_| ()),
        _ => Err(()),
    }
}

pub(crate) fn required_u64(value: &JsonValue, key: &str) -> Result<u64, ()> {
    match value.get(key) {
        Some(JsonValue::Number(number)) => number.as_u64().map_err(|_| ()),
        _ => Err(()),
    }
}

pub(crate) fn required_bool(value: &JsonValue, key: &str) -> Result<bool, ()> {
    match value.get(key) {
        Some(JsonValue::Bool(flag)) => Ok(*flag),
        _ => Err(()),
    }
}

pub(crate) fn optional_bool(value: &JsonValue, key: &str) -> Result<Option<bool>, ()> {
    match value.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Bool(flag)) => Ok(Some(*flag)),
        _ => Err(()),
    }
}

pub(crate) fn required_f64(value: &JsonValue, key: &str) -> Result<f64, ()> {
    match value.get(key) {
        Some(JsonValue::Number(number)) => number.as_f64().map_err(|_| ()),
        _ => Err(()),
    }
}

pub(crate) fn required_f32(value: &JsonValue, key: &str) -> Result<f32, ()> {
    match value.get(key) {
        Some(JsonValue::Number(number)) => number.as_f32().map_err(|_| ()),
        _ => Err(()),
    }
}

pub(crate) fn optional_f32(value: &JsonValue, key: &str) -> Result<Option<f32>, ()> {
    match value.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(number)) => number.as_f32().map(Some).map_err(|_| ()),
        _ => Err(()),
    }
}

pub(crate) fn required_array<'a>(value: &'a JsonValue, key: &str) -> Result<&'a [JsonValue], ()> {
    match value.get(key) {
        Some(JsonValue::Array(items)) => Ok(items),
        _ => Err(()),
    }
}

pub(crate) fn required_object<'a>(value: &'a JsonValue, key: &str) -> Result<&'a JsonValue, ()> {
    match value.get(key) {
        Some(item @ JsonValue::Object(_)) => Ok(item),
        _ => Err(()),
    }
}

/// Finds an object member (first occurrence) in an already validated object.
pub(crate) fn get<'a>(value: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    value.get(key)
}

pub(crate) fn write_compact(value: &JsonValue) -> Result<Vec<u8>, ()> {
    write_json(value, JsonWriteOptions::COMPACT)
        .map(|text| text.into_bytes())
        .map_err(|_| ())
}

#[allow(dead_code)]
pub(crate) fn write_compact_text(value: &JsonValue) -> Result<String, ()> {
    write_json(value, JsonWriteOptions::COMPACT).map_err(|_| ())
}
