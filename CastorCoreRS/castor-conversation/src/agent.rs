//! Shared helpers for the phase 5 local agent bridges (Claude Code and Codex).
//!
//! Both kernels keep the protocol state machine in Rust, parse JSON with the
//! unified `castor-format::json` reader/writer and build their outputs with
//! fallible allocations so an allocation failure is reported as a Rust
//! failure instead of aborting the process.

use castor_format::json::{parse_json, write_json_compact, write_json_pretty_sorted, JsonValue};

use crate::limits::ConversationError;

/// Error reported by an agent kernel. Only `Limit`, `Allocation` and `State`
/// are Rust failures that make the Swift wrapper count a fallback; protocol
/// and network outcomes are returned in the kernel result instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentError {
    InvalidArgument(&'static str),
    Limit(&'static str),
    Allocation,
    State,
}

impl From<ConversationError> for AgentError {
    fn from(error: ConversationError) -> Self {
        match error {
            ConversationError::InvalidArgument => AgentError::InvalidArgument("input"),
            ConversationError::InvalidState => AgentError::State,
            ConversationError::Malformed(_) => AgentError::InvalidArgument("malformed input"),
            ConversationError::Limit(reason) => AgentError::Limit(reason),
            ConversationError::Allocation => AgentError::Allocation,
        }
    }
}

/// Copies a string with a fallible allocation.
pub fn clone_string(text: &str) -> Result<String, AgentError> {
    let mut out = String::new();
    out.try_reserve_exact(text.len()).map_err(|_| AgentError::Allocation)?;
    out.push_str(text);
    Ok(out)
}

/// Appends a string with a fallible allocation.
pub fn push_str(out: &mut String, text: &str) -> Result<(), AgentError> {
    out.try_reserve(text.len()).map_err(|_| AgentError::Allocation)?;
    out.push_str(text);
    Ok(())
}

/// Appends one character with a fallible allocation.
#[allow(dead_code)]
pub fn push_char(out: &mut String, value: char) -> Result<(), AgentError> {
    out.try_reserve(value.len_utf8()).map_err(|_| AgentError::Allocation)?;
    out.push(value);
    Ok(())
}

/// Builds a string from pieces with fallible allocation.
pub fn join_strings(pieces: &[&str]) -> Result<String, AgentError> {
    let total = pieces
        .iter()
        .try_fold(0usize, |sum, piece| sum.checked_add(piece.len()))
        .ok_or(AgentError::Limit("string"))?;
    let mut out = String::new();
    out.try_reserve_exact(total).map_err(|_| AgentError::Allocation)?;
    for piece in pieces {
        out.push_str(piece);
    }
    Ok(out)
}

/// Parses one JSON document through the shared reader. `Ok(None)` means the
/// bytes are not a JSON document the reader accepts (unreadable line or
/// message); allocation and size failures are returned as hard errors.
pub fn parse_agent_json(bytes: &[u8]) -> Result<Option<JsonValue>, AgentError> {
    match parse_json(bytes) {
        Ok(value) => Ok(Some(value)),
        Err(_) => Ok(None),
    }
}

/// Compact JSON for a value built by a kernel (request bodies and frames).
pub fn compact_json(value: &JsonValue) -> Result<String, AgentError> {
    write_json_compact(value).map_err(|_| AgentError::State)
}

/// Pretty printed, sorted-key JSON matching Swift `JSONEncoder` with
/// `[.prettyPrinted, .sortedKeys]` (`CodexJSONValue.formattedForDisplay`).
pub fn pretty_sorted_json(value: &JsonValue) -> Result<String, AgentError> {
    write_json_pretty_sorted(value).map_err(|_| AgentError::State)
}

/// First matching member of a shared JSON object (the reader already drops
/// duplicate keys, keeping the first).
pub fn field<'a>(object: &'a [(String, JsonValue)], key: &str) -> Option<&'a JsonValue> {
    object.iter().find(|(name, _)| name == key).map(|(_, value)| value)
}

/// `value.asObject` in Swift: returns the entries only for a JSON object.
pub fn object_entries(value: Option<&JsonValue>) -> Option<&[(String, JsonValue)]> {
    match value {
        Some(JsonValue::Object(entries)) => Some(entries),
        _ => None,
    }
}

/// `value.stringValue` in Swift: only a JSON string yields a value.
pub fn string_value(value: Option<&JsonValue>) -> Option<&str> {
    match value {
        Some(JsonValue::String(text)) => Some(text),
        _ => None,
    }
}

/// `value.boolValue` in Swift.
pub fn bool_value(value: Option<&JsonValue>) -> Option<bool> {
    match value {
        Some(JsonValue::Bool(flag)) => Some(*flag),
        _ => None,
    }
}

/// `value.arrayValue` in Swift.
#[allow(dead_code)]
pub fn array_value(value: Option<&JsonValue>) -> Option<&[JsonValue]> {
    match value {
        Some(JsonValue::Array(items)) => Some(items),
        _ => None,
    }
}

/// Read one optional string field the way synthesized `Decodable` does for
/// `String?`: absent and `null` are nil, a string is copied, and any other
/// type makes the whole document unreadable.
pub enum FieldRead {
    Value(Option<String>),
    Unreadable,
}

pub fn optional_string_field(
    object: &[(String, JsonValue)],
    key: &str,
) -> Result<FieldRead, AgentError> {
    match field(object, key) {
        None | Some(JsonValue::Null) => Ok(FieldRead::Value(None)),
        Some(JsonValue::String(text)) => Ok(FieldRead::Value(Some(clone_string(text)?))),
        Some(_) => Ok(FieldRead::Unreadable),
    }
}

/// Swift `String` equality (Unicode canonical equivalence).
pub fn swift_string_equal(left: &str, right: &str) -> Result<bool, AgentError> {
    if left == right {
        return Ok(true);
    }
    let mut left_nfd = String::new();
    crate::canonical::normalize_nfd_into(left, &mut left_nfd).map_err(AgentError::from)?;
    let mut right_nfd = String::new();
    crate::canonical::normalize_nfd_into(right, &mut right_nfd).map_err(AgentError::from)?;
    Ok(left_nfd == right_nfd)
}
