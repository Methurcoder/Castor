//! Windows desktop preferences reader/validator/writer matching
//! `DesktopPreferences` and `DesktopPreferenceStore` in CastorDesktop.
//!
//! The kernel never touches the filesystem. It parses one preferences JSON
//! document with the shared JSON reader, applies the same `decodeIfPresent`
//! overlay semantics as the Swift `Codable` initializer (null or missing keys
//! keep the Swift default), validates the same ranges and endpoint rules, and
//! returns a canonical sorted-key JSON document. Explicitly present fields are
//! emitted under the same keys, including the historical `naturalFaceMotion2`
//! key; omitted fields are left out so Swift's decoder supplies its defaults
//! (including the locale-dependent `displayLanguage`).

use std::collections::BTreeMap;

use castor_format::json::{
    format_json_f64, parse_json, write_json, JsonValue, JsonWriteOptions,
};
use castor_format::FormatError;

use crate::alloc::push_str;
use crate::limits::{check_input_len, ConversationError};
use crate::text::grapheme_count;

fn malformed<T>() -> Result<T, ConversationError> {
    Err(ConversationError::Malformed("preferences"))
}

fn map_json_error(error: FormatError) -> ConversationError {
    match error {
        FormatError::Allocation => ConversationError::Allocation,
        // A malformed document or nesting over JSONDecoder's limit is an
        // invalid preferences file (Swift rejects it too), not a Rust limit.
        FormatError::Malformed(_) | FormatError::Limit(_) => ConversationError::Malformed("preferences"),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Bool(bool),
    String(String),
    F32(f32),
    F64(f64),
    I32(i32),
}

fn clone_string(text: &str) -> Result<String, ConversationError> {
    let mut out = String::new();
    push_str(&mut out, text)?;
    Ok(out)
}

fn expect_string(value: &JsonValue) -> Result<String, ConversationError> {
    match value {
        JsonValue::String(text) => clone_string(text),
        _ => malformed(),
    }
}

fn expect_bool(value: &JsonValue) -> Result<bool, ConversationError> {
    match value {
        JsonValue::Bool(flag) => Ok(*flag),
        _ => malformed(),
    }
}

fn expect_f64(value: &JsonValue) -> Result<f64, ConversationError> {
    match value {
        JsonValue::Number(number) => number.as_f64().map_err(|_| ConversationError::Malformed("preferences")),
        _ => malformed(),
    }
}

fn expect_f32(value: &JsonValue) -> Result<f32, ConversationError> {
    match value {
        JsonValue::Number(number) => number.as_f32().map_err(|_| ConversationError::Malformed("preferences")),
        _ => malformed(),
    }
}

fn expect_i32(value: &JsonValue) -> Result<i32, ConversationError> {
    match value {
        JsonValue::Number(number) => number.as_i32().map_err(|_| ConversationError::Malformed("preferences")),
        _ => malformed(),
    }
}

fn expect_enum(value: &JsonValue, allowed: &[&str]) -> Result<String, ConversationError> {
    let text = expect_string(value)?;
    if allowed.contains(&text.as_str()) {
        Ok(text)
    } else {
        malformed()
    }
}

// --------------------------------------------------------------- URLs ---

#[derive(Debug, Default)]
struct UrlParts {
    scheme: Option<String>,
    host: Option<String>,
    host_with_brackets: Option<String>,
    port: Option<i64>,
    path: String,
    user: Option<String>,
    password: Option<String>,
    query: Option<String>,
    fragment: Option<String>,
}

impl UrlParts {
    fn host_is_loopback_bracketed(&self) -> bool {
        matches!(
            self.host_with_brackets.as_deref().map(str::to_ascii_lowercase).as_deref(),
            Some("127.0.0.1") | Some("localhost") | Some("::1") | Some("[::1]")
        )
    }

    fn host_is_loopback_plain(&self) -> bool {
        matches!(
            self.host.as_deref().map(str::to_ascii_lowercase).as_deref(),
            Some("127.0.0.1") | Some("localhost") | Some("::1")
        )
    }
}

fn valid_scheme(scheme: &str) -> bool {
    let mut bytes = scheme.bytes();
    match bytes.next() {
        Some(first) if first.is_ascii_alphabetic() => {}
        _ => return false,
    }
    bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
}

fn digit_port(text: &str) -> Option<Option<i64>> {
    if text.is_empty() {
        return Some(None);
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<i64>().ok().map(Some)
}

/// Parses an absolute URL the way Foundation's `URLComponents(string:)` and
/// `URL(string:)` accept the loopback endpoint forms used by the store. Returns
/// `None` for inputs Foundation would reject (for example non-numeric ports or
/// malformed bracketed IPv6 literals).
fn parse_url(input: &str) -> Option<UrlParts> {
    let mut parts = UrlParts::default();
    let bytes = input.as_bytes();
    // Scheme: up to the first ':' before any '/', '?' or '#'.
    let mut colon = None;
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b':' => {
                colon = Some(index);
                break;
            }
            b'/' | b'?' | b'#' => break,
            _ => {}
        }
    }
    let scheme_end = match colon {
        Some(index) if index > 0 => {
            let candidate = &input[..index];
            if !valid_scheme(candidate) {
                return Some(parts);
            }
            parts.scheme = Some(candidate.to_string());
            index + 1
        }
        _ => 0,
    };
    let mut rest = &input[scheme_end..];
    if let Some(after) = rest.strip_prefix("//") {
        let authority_end = after
            .find(|character| matches!(character, '/' | '?' | '#'))
            .unwrap_or(after.len());
        let authority = &after[..authority_end];
        rest = &after[authority_end..];
        let (userinfo, hostport) = match authority.rfind('@') {
            Some(index) => (Some(&authority[..index]), &authority[index + 1..]),
            None => (None, authority),
        };
        if let Some(info) = userinfo {
            parts.user = Some(match info.split_once(':') {
                Some((user, password)) => {
                    parts.password = Some(password.to_string());
                    user.to_string()
                }
                None => info.to_string(),
            });
        }
        if let Some(bracketed) = hostport.strip_prefix('[') {
            let close = bracketed.find(']')?;
            let inside = &bracketed[..close];
            let tail = &bracketed[close + 1..];
            parts.host = Some(inside.to_string());
            parts.host_with_brackets = Some(format!("[{}]", inside));
            if tail.is_empty() {
                parts.port = None;
            } else if let Some(port_text) = tail.strip_prefix(':') {
                parts.port = digit_port(port_text)?;
            } else {
                return None;
            }
        } else {
            let (host_text, port_text) = match hostport.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (hostport, None),
            };
            if host_text.contains(':') {
                return None;
            }
            parts.host = Some(host_text.to_string());
            parts.host_with_brackets = Some(host_text.to_string());
            parts.port = match port_text {
                Some(port) => digit_port(port)?,
                None => None,
            };
        }
    }
    // Fragment and query.
    let (without_fragment, fragment) = match rest.split_once('#') {
        Some((before, after)) => (before, Some(after.to_string())),
        None => (rest, None),
    };
    parts.fragment = fragment;
    let (path, query) = match without_fragment.split_once('?') {
        Some((before, after)) => (before, Some(after.to_string())),
        None => (without_fragment, None),
    };
    parts.query = query;
    parts.path = path.to_string();
    Some(parts)
}

fn url_components(input: &str) -> Option<UrlParts> {
    parse_url(input)
}

fn is_allowed_conversation_endpoint(text: &str) -> bool {
    let Some(parts) = url_components(text) else {
        return false;
    };
    if parts.scheme.as_deref() != Some("http") && parts.scheme.as_deref() != Some("https") {
        return false;
    }
    if parts.user.is_some() || parts.password.is_some() || parts.query.is_some() || parts.fragment.is_some() {
        return false;
    }
    if !parts.host_is_loopback_bracketed() {
        return false;
    }
    match parts.port {
        None => true,
        Some(port) => (1..=65535).contains(&port),
    }
}

fn is_allowed_claude_endpoint(text: &str) -> bool {
    let Some(parts) = url_components(text) else {
        return false;
    };
    if parts.scheme.as_deref() != Some("http") && parts.scheme.as_deref() != Some("https") {
        return false;
    }
    if parts.user.is_some() || parts.password.is_some() || parts.query.is_some() || parts.fragment.is_some() {
        return false;
    }
    if !parts.host_is_loopback_bracketed() {
        return false;
    }
    // `URLComponents.path` is empty for an absent path and "/" for a root path.
    parts.path.is_empty() || parts.path == "/"
}

fn is_allowed_codex_endpoint(text: &str) -> bool {
    // `URL(string:)` rejects the non-numeric ports `URLComponents` might keep;
    // parse_url returns None for those as well. `URL.host` strips IPv6 brackets.
    let Some(parts) = url_components(text) else {
        return false;
    };
    if parts.scheme.as_deref() != Some("ws") && parts.scheme.as_deref() != Some("wss") {
        return false;
    }
    parts.host_is_loopback_plain()
}

fn is_allowed_neural_endpoint(text: &str) -> bool {
    // `URL(string: text) ?? URL(string: "http://invalid")!`
    let fallback;
    let candidate = match url_components(text) {
        Some(parts) if parts.scheme.is_some() => text,
        _ => {
            fallback = "http://invalid";
            fallback
        }
    };
    let Some(parts) = url_components(candidate) else {
        return false;
    };
    let scheme = parts.scheme.as_deref().map(str::to_ascii_lowercase);
    if !matches!(scheme.as_deref(), Some("http") | Some("https")) {
        return false;
    }
    if !parts.host_is_loopback_bracketed() {
        return false;
    }
    if parts.user.is_some() || parts.password.is_some() || parts.query.is_some() || parts.fragment.is_some() {
        return false;
    }
    parts.path == "/v1/audio/speech"
}

// -------------------------------------------------------------- schema ---

fn parse_field(key: &str, value: &JsonValue) -> Result<Option<(&'static str, Value)>, ConversationError> {
    if matches!(value, JsonValue::Null) {
        return Ok(None);
    }
    let boolean_key: Option<&'static str> = match key {
        "buttonDodgeEnabled" => Some("buttonDodgeEnabled"),
        "microphoneEnabled" => Some("microphoneEnabled"),
        "microphoneSetupCompleted" => Some("microphoneSetupCompleted"),
        "automaticRouting" => Some("automaticRouting"),
        "widerHeadMovement" => Some("widerHeadMovement"),
        "naturalFaceMotion2" => Some("naturalFaceMotion2"),
        "pinchOnDrag" => Some("pinchOnDrag"),
        "evasionEnabled" => Some("evasionEnabled"),
        "automaticTurn" => Some("automaticTurn"),
        "systemTTSEnabled" => Some("systemTTSEnabled"),
        "neuralTTSEnabled" => Some("neuralTTSEnabled"),
        _ => None,
    };
    if let Some(name) = boolean_key {
        return Ok(Some((name, Value::Bool(expect_bool(value)?))));
    }
    let string_key: Option<&'static str> = match key {
        "codexEndpoint" => Some("codexEndpoint"),
        "claudeEndpoint" => Some("claudeEndpoint"),
        "workspacePath" => Some("workspacePath"),
        "lmStudioEndpoint" => Some("lmStudioEndpoint"),
        "ollamaEndpoint" => Some("ollamaEndpoint"),
        "lmStudioModel" => Some("lmStudioModel"),
        "ollamaModel" => Some("ollamaModel"),
        "personality" => Some("personality"),
        "systemVoice" => Some("systemVoice"),
        "neuralEndpoint" => Some("neuralEndpoint"),
        "neuralModel" => Some("neuralModel"),
        "neuralVoice" => Some("neuralVoice"),
        "neuralInstruction" => Some("neuralInstruction"),
        "neuralLanguage" => Some("neuralLanguage"),
        _ => None,
    };
    if let Some(name) = string_key {
        return Ok(Some((name, Value::String(expect_string(value)?))));
    }
    match key {
        "displayLanguage" => {
            let text = expect_enum(value, &["ja", "en"])?;
            Ok(Some(("displayLanguage", Value::String(text))))
        }
        "selectedBrain" | "externalBrain" => {
            let text = expect_enum(value, &["local", "codex", "claudeCode"])?;
            let name = if key == "selectedBrain" { "selectedBrain" } else { "externalBrain" };
            Ok(Some((name, Value::String(text))))
        }
        "provider" => {
            let text = expect_enum(value, &["lmStudio", "ollama"])?;
            Ok(Some(("provider", Value::String(text))))
        }
        "evasionStyle" => {
            let text = expect_enum(value, &["cute", "calm", "cool", "proud", "robot"])?;
            Ok(Some(("evasionStyle", Value::String(text))))
        }
        "qualityPresentationMode" => {
            let text = expect_enum(value, &["twoD", "threeD"])?;
            Ok(Some(("qualityPresentationMode", Value::String(text))))
        }
        "petOpacity" => Ok(Some(("petOpacity", Value::F32(expect_f32(value)?)))),
        "scale" => Ok(Some(("scale", Value::F64(expect_f64(value)?)))),
        "neuralSpeed" => Ok(Some(("neuralSpeed", Value::F64(expect_f64(value)?)))),
        "positionX" => Ok(Some(("positionX", Value::I32(expect_i32(value)?)))),
        "positionY" => Ok(Some(("positionY", Value::I32(expect_i32(value)?)))),
        _ => Ok(None),
    }
}

fn validate_fields(fields: &BTreeMap<&'static str, Value>) -> Result<(), ConversationError> {
    let string_of = |key: &str| -> Option<&str> {
        match fields.get(key) {
            Some(Value::String(text)) => Some(text.as_str()),
            _ => None,
        }
    };
    if let Some(value) = fields.get("scale") {
        match value {
            Value::F64(scale) => {
                if !scale.is_finite() || !(0.5..=3.0).contains(scale) {
                    return malformed();
                }
            }
            _ => return malformed(),
        }
    }
    if let Some(value) = fields.get("petOpacity") {
        match value {
            Value::F32(opacity) => {
                if !opacity.is_finite() || !(0.2..=1.0).contains(opacity) {
                    return malformed();
                }
            }
            _ => return malformed(),
        }
    }
    if let Some(personality) = string_of("personality") {
        if grapheme_count(personality) > 8000 {
            return malformed();
        }
    }
    if let Some(endpoint) = string_of("neuralEndpoint") {
        if !is_allowed_neural_endpoint(endpoint) {
            return malformed();
        }
    }
    if let Some(value) = fields.get("neuralSpeed") {
        match value {
            Value::F64(speed) => {
                if !speed.is_finite() || !(0.5..=2.0).contains(speed) {
                    return malformed();
                }
            }
            _ => return malformed(),
        }
    }
    if let Some(model) = string_of("neuralModel") {
        let count = grapheme_count(model);
        if model.is_empty() || count > 1024 {
            return malformed();
        }
    }
    if let Some(voice) = string_of("neuralVoice") {
        let count = grapheme_count(voice);
        if voice.is_empty() || count > 256 {
            return malformed();
        }
    }
    if let Some(instruction) = string_of("neuralInstruction") {
        if grapheme_count(instruction) > 4000 {
            return malformed();
        }
    }
    if let Some(language) = string_of("neuralLanguage") {
        if grapheme_count(language) > 32 {
            return malformed();
        }
    }
    if let Some(endpoint) = string_of("lmStudioEndpoint") {
        if !is_allowed_conversation_endpoint(endpoint) {
            return malformed();
        }
    }
    if let Some(endpoint) = string_of("ollamaEndpoint") {
        if !is_allowed_conversation_endpoint(endpoint) {
            return malformed();
        }
    }
    if let Some(endpoint) = string_of("codexEndpoint") {
        if !is_allowed_codex_endpoint(endpoint) {
            return malformed();
        }
    }
    if let Some(endpoint) = string_of("claudeEndpoint") {
        if !is_allowed_claude_endpoint(endpoint) {
            return malformed();
        }
    }
    Ok(())
}

fn parse_fields(data: &[u8]) -> Result<BTreeMap<&'static str, Value>, ConversationError> {
    check_input_len(data.len())?;
    let root = parse_json(data).map_err(map_json_error)?;
    let JsonValue::Object(entries) = &root else {
        return malformed();
    };
    let mut fields: BTreeMap<&'static str, Value> = BTreeMap::new();
    for (key, value) in entries {
        if let Some((name, parsed)) = parse_field(key, value)? {
            fields.insert(name, parsed);
        }
    }
    validate_fields(&fields)?;
    Ok(fields)
}

fn format_json_f32(value: f32) -> Result<String, ConversationError> {
    if !value.is_finite() {
        return malformed();
    }
    if value == 0.0 {
        return Ok(if value.is_sign_negative() { "-0".to_string() } else { "0".to_string() });
    }
    // `{:e}` on f32 uses the shortest round-trip decimal, matching Swift's
    // Float JSON encoding digit sequence.
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent_text) = scientific
        .split_once('e')
        .ok_or(ConversationError::Malformed("preferences"))?;
    let exponent: i32 = exponent_text
        .parse()
        .map_err(|_| ConversationError::Malformed("preferences"))?;
    let digits: String = mantissa.chars().filter(|character| *character != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let mut out = String::new();
    if value < 0.0 {
        out.push('-');
    }
    if exponent < -4 || exponent >= 16 {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if exponent < 0 { '-' } else { '+' });
        let magnitude = exponent.unsigned_abs();
        if magnitude < 10 {
            out.push('0');
        }
        out.push_str(&magnitude.to_string());
    } else if exponent >= 0 {
        let integer_digits = exponent as usize + 1;
        if digits.len() <= integer_digits {
            out.push_str(digits);
            for _ in 0..(integer_digits - digits.len()) {
                out.push('0');
            }
        } else {
            out.push_str(&digits[..integer_digits]);
            out.push('.');
            out.push_str(&digits[integer_digits..]);
        }
    } else {
        out.push_str("0.");
        for _ in 0..((-exponent - 1) as usize) {
            out.push('0');
        }
        out.push_str(digits);
    }
    Ok(out)
}

fn write_string(out: &mut String, text: &str) -> Result<(), ConversationError> {
    let escaped = write_json(&JsonValue::String(text.to_string()), JsonWriteOptions::COMPACT)
        .map_err(|_| ConversationError::Allocation)?;
    push_str(out, &escaped)
}

fn serialize_fields(fields: &BTreeMap<&'static str, Value>) -> Result<String, ConversationError> {
    let mut out = String::new();
    out.push('{');
    for (index, (key, value)) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_string(&mut out, key)?;
        out.push(':');
        match value {
            Value::Bool(flag) => push_str(&mut out, if *flag { "true" } else { "false" })?,
            Value::String(text) => write_string(&mut out, text)?,
            Value::F32(number) => push_str(&mut out, &format_json_f32(*number)?)?,
            Value::F64(number) => {
                let formatted = format_json_f64(*number).map_err(|_| ConversationError::Malformed("preferences"))?;
                push_str(&mut out, &formatted)?;
            }
            Value::I32(number) => push_str(&mut out, &number.to_string())?,
        }
    }
    out.push('}');
    Ok(out)
}

/// Reads, validates, and canonicalizes one preferences document.
pub fn read_preferences(data: &[u8]) -> Result<String, ConversationError> {
    let fields = parse_fields(data)?;
    serialize_fields(&fields)
}

/// Validates and canonicalizes preferences passed to a save operation.
pub fn write_preferences(data: &[u8]) -> Result<String, ConversationError> {
    let fields = parse_fields(data)?;
    serialize_fields(&fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<String, ConversationError> {
        read_preferences(text.as_bytes())
    }

    #[test]
    fn reads_partial_documents_null_as_default_and_keeps_natural_face_key() {
        let out = read(r#"{"personality":"friendly","naturalFaceMotion2":false,"positionX":12,"scale":null,"futureSetting":1}"#).unwrap();
        assert!(out.contains(r#""naturalFaceMotion2":false"#));
        assert!(!out.contains("\"naturalFaceMotion\""));
        assert!(out.contains(r#""personality":"friendly""#));
        assert!(out.contains(r#""positionX":12"#));
        assert!(!out.contains("scale"));
        assert!(!out.contains("futureSetting"));

        let out = read(r#"{"naturalFaceMotion":true}"#).unwrap();
        assert_eq!(out, "{}");
    }

    #[test]
    fn validates_ranges_endpoints_and_character_counts() {
        for bad in [
            r#"{"scale":0.49}"#,
            r#"{"scale":3.01}"#,
            r#"{"scale":1e100}"#,
            r#"{"petOpacity":0.19999}"#,
            r#"{"petOpacity":1.0001}"#,
            r#"{"neuralSpeed":0.49}"#,
            r#"{"neuralModel":""}"#,
            r#"{"neuralVoice":""}"#,
            r#"{"lmStudioEndpoint":"http://example.com"}"#,
            r#"{"lmStudioEndpoint":"http://127.0.0.1:0"}"#,
            r#"{"ollamaEndpoint":"HTTP://127.0.0.1"}"#,
            r#"{"ollamaEndpoint":"http://u:p@127.0.0.1"}"#,
            r#"{"neuralEndpoint":"http://127.0.0.1:8000/"}"#,
            r#"{"neuralEndpoint":"bad url"}"#,
            r#"{"codexEndpoint":"http://127.0.0.1:1"}"#,
            r#"{"codexEndpoint":"ws://example.com"}"#,
            r#"{"claudeEndpoint":"http://127.0.0.1/x"}"#,
            r#"{"positionX":2147483648}"#,
            r#"{"positionX":1.5}"#,
            r#"{"selectedBrain":"other"}"#,
            r#"{"qualityPresentationMode":"automatic"}"#,
            r#"{"displayLanguage":"fr"}"#,
            r#"[]"#,
            "null",
            "not json",
            r#"{"scale":true}"#,
            r#"{"personality":1}"#,
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        assert!(read(r#"{"scale":0.5,"petOpacity":0.2,"neuralSpeed":2.0,"codexEndpoint":"wss://localhost:1","claudeEndpoint":"http://[::1]:4510/","neuralEndpoint":"http://localhost:9/v1/audio/speech"}"#).is_ok());
    }

    #[test]
    fn character_limits_count_graphemes_not_scalars() {
        // 8001 emoji-family graphemes reject; 8000 accept even though they are
        // many scalars each.
        let family = "👨‍👩‍👧";
        let ok = format!(r#"{{"personality":"{}"}}"#, family.repeat(8000));
        assert!(read(&ok).is_ok());
        let too_long = format!(r#"{{"personality":"{}"}}"#, family.repeat(8001));
        assert!(read(&too_long).is_err());
        // Combining kana count as one Character each.
        let combined = "か\u{3099}";
        let ok = format!(r#"{{"neuralInstruction":"{}"}}"#, combined.repeat(4000));
        assert!(read(&ok).is_ok());
        let bad = format!(r#"{{"neuralInstruction":"{}"}}"#, combined.repeat(4001));
        assert!(read(&bad).is_err());
        let model = format!(r#"{{"neuralModel":"{}"}}"#, family.repeat(1024));
        assert!(read(&model).is_ok());
        assert!(read(&format!(r#"{{"neuralModel":"{}"}}"#, family.repeat(1025))).is_err());
        let voice = format!(r#"{{"neuralVoice":"{}"}}"#, family.repeat(256));
        assert!(read(&voice).is_ok());
        assert!(read(&format!(r#"{{"neuralVoice":"{}"}}"#, family.repeat(257))).is_err());
        let language = format!(r#"{{"neuralLanguage":"{}"}}"#, family.repeat(32));
        assert!(read(&language).is_ok());
        assert!(read(&format!(r#"{{"neuralLanguage":"{}"}}"#, family.repeat(33))).is_err());
    }

    #[test]
    fn writer_preserves_float_precision_and_encoder_escaping() {
        let out = read(r#"{"petOpacity":0.35,"scale":1.5,"workspacePath":"a/b","personality":"x\ny"}"#).unwrap();
        assert!(out.contains(r#""petOpacity":0.35"#));
        assert!(out.contains(r#""scale":1.5"#));
        assert!(out.contains(r#""workspacePath":"a\/b""#));
        assert!(out.contains(r#""personality":"x\ny""#));
        // Round-trips through the reader.
        assert_eq!(read(&out).unwrap(), out);
    }

    #[test]
    fn rejects_documents_over_input_limit() {
        let huge = vec![b' '; 4 * 1024 * 1024 + 1];
        assert!(matches!(read_preferences(&huge), Err(ConversationError::Limit(_))));
    }
}
