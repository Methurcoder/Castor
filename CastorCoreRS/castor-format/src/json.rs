//! Unified JSON reader and writer matching the Apple `JSONDecoder` /
//! `JSONEncoder` behaviour used by Castor's Swift code.
//!
//! Phase 5 conversation, settings and install kernels use this module instead
//! of ad-hoc parsers. Decisions verified against `JSONDecoder` on macOS
//! (2026-12-29):
//!
//! - duplicate object keys: the first occurrence wins;
//! - trailing commas in objects and arrays, a single leading UTF-8 BOM and
//!   leading/trailing ASCII whitespace are accepted;
//! - RFC 8259 number syntax is required (no leading zeros, `NaN`, `Infinity`,
//!   comments or trailing text);
//! - strings reject raw control bytes below U+0020 and unpaired UTF-16
//!   surrogates in `\u` escapes; invalid UTF-8 is rejected;
//! - container nesting is limited to 512 levels (macOS `JSONDecoder` accepts
//!   512 and rejects 513);
//! - `1e999`, `-1e999` and underflowing literals such as `1e-999` are rejected;
//!   `0e999` remains zero;
//! - numeric tokens are stored without lossy conversion. Integer fields accept
//!   mathematically integral values (`1.0`, `1e0`, `-0.0`) in range and reject
//!   `1.5`, out-of-range values and booleans, matching `JSONDecoder`;
//! - unknown-key number values: `JSONDecoder` skips them without conversion
//!   (it accepts `{"known":1,"unknown":1e999}`). This reader validates and
//!   converts numbers while parsing, so it deliberately rejects an
//!   out-of-range number even under an ignored key. That is stricter than
//!   Swift; the Swift wrapper falls back to `JSONDecoder` on rejection, so no
//!   accepted answer changes.
//!
//! Writing mirrors `JSONEncoder`: compact or two-space pretty printing,
//! optional key sorting by Unicode scalar/UTF-8 order, the default escaping
//! (slashes escaped as `\/`, control characters as short escapes or
//! lowercase `\u00xx`), the same number formatting (shortest round-trip,
//! scientific outside `1e-4..1e16`, `-0` for negative zero) and dates as
//! `Double` seconds since 2001-01-01 (`REFERENCE_DATE_UNIX_OFFSET`).

use std::collections::HashSet;
use std::fmt::Write as _;

use crate::error::FormatError;
use crate::MAX_INPUT_BYTES;

/// Maximum container nesting accepted, matching macOS `JSONDecoder`.
pub const MAX_JSON_DEPTH: usize = 512;
/// Seconds from the Unix epoch (1970-01-01) to Apple's reference date
/// (2001-01-01), used by default `Codable` `Date` encoding.
pub const REFERENCE_DATE_UNIX_OFFSET: f64 = 978_307_200.0;

const WS: &[u8] = b" \t\r\n";

type Result<T> = core::result::Result<T, FormatError>;

fn malformed<T>(reason: &'static str) -> Result<T> {
    Err(FormatError::Malformed(reason))
}

/// A JSON number. Integer tokens stay exact when they fit `i64`/`u64`;
/// floating-point tokens and oversized integers are stored as finite `f64`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JsonNumber {
    Int(i64),
    UInt(u64),
    Float(f64),
}

impl JsonNumber {
    /// Converts to `f64` with `JSONDecoder`'s `Double` acceptance: finite and
    /// not an overflowing or underflowing literal.
    pub fn as_f64(self) -> Result<f64> {
        let value = match self {
            JsonNumber::Int(value) => value as f64,
            JsonNumber::UInt(value) => value as f64,
            JsonNumber::Float(value) => value,
        };
        if value.is_finite() {
            Ok(value)
        } else {
            malformed("json number is not finite")
        }
    }

    /// Converts to `i64` the way `JSONDecoder` decodes an `Int`/`Int64` field:
    /// integral finite values in range are accepted, fractions are not.
    pub fn as_i64(self) -> Result<i64> {
        match self {
            JsonNumber::Int(value) => Ok(value),
            JsonNumber::UInt(value) => i64::try_from(value).map_err(|_| FormatError::Malformed("json integer out of range")),
            JsonNumber::Float(value) => {
                // Strictly above -2^63: a float at the boundary is an
                // out-of-range literal such as -9223372036854775809 rounded
                // by f64, which Swift's JSONDecoder also rejects.
                let min = -9_223_372_036_854_775_808.0_f64;
                let limit = 9_223_372_036_854_775_808.0_f64;
                if value.is_finite() && value.fract() == 0.0 && value > min && value < limit {
                    Ok(value as i64)
                } else {
                    malformed("json integer is not representable")
                }
            }
        }
    }

    /// Converts to `u64` with the same integral/in-range rule.
    pub fn as_u64(self) -> Result<u64> {
        match self {
            JsonNumber::UInt(value) => Ok(value),
            JsonNumber::Int(value) => u64::try_from(value).map_err(|_| FormatError::Malformed("json integer out of range")),
            JsonNumber::Float(value) => {
                let limit = 18_446_744_073_709_551_616.0_f64;
                if value.is_finite() && value.fract() == 0.0 && value >= 0.0 && value < limit {
                    Ok(value as u64)
                } else {
                    malformed("json integer is not representable")
                }
            }
        }
    }

    /// Converts to `i32` (Swift `Int32`) with range checking.
    pub fn as_i32(self) -> Result<i32> {
        let value = self.as_i64()?;
        i32::try_from(value).map_err(|_| FormatError::Malformed("json integer out of range"))
    }

    /// Converts to `f32` (Swift `Float`) rejecting overflow to infinity.
    pub fn as_f32(self) -> Result<f32> {
        let value = self.as_f64()?;
        let narrowed = value as f32;
        if narrowed.is_finite() || value == 0.0 {
            Ok(narrowed)
        } else {
            malformed("json float is not representable")
        }
    }
}

/// Parsed JSON value. Objects keep first-occurrence insertion order; duplicate
/// keys from the input are discarded so the first value wins.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(JsonNumber),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    /// Constructs a string value.
    pub fn string(text: impl Into<String>) -> Self {
        JsonValue::String(text.into())
    }

    /// Constructs a finite floating-point number value.
    pub fn number_f64(value: f64) -> Result<Self> {
        if value.is_finite() {
            Ok(JsonValue::Number(JsonNumber::Float(value)))
        } else {
            malformed("json number is not finite")
        }
    }

    /// Looks up an object member. Returns `None` for non-objects or absent keys.
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(entries) => entries.iter().find(|(name, _)| name == key).map(|(_, value)| value),
            _ => None,
        }
    }

    /// Object entries in stored order.
    pub fn as_object(&self) -> Result<&[(String, JsonValue)]> {
        match self {
            JsonValue::Object(entries) => Ok(entries),
            _ => malformed("expected json object"),
        }
    }

    /// Array items.
    pub fn as_array(&self) -> Result<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Ok(items),
            _ => malformed("expected json array"),
        }
    }

    /// String value.
    pub fn as_str(&self) -> Result<&str> {
        match self {
            JsonValue::String(text) => Ok(text),
            _ => malformed("expected json string"),
        }
    }

    /// Boolean value.
    pub fn as_bool(&self) -> Result<bool> {
        match self {
            JsonValue::Bool(value) => Ok(*value),
            _ => malformed("expected json bool"),
        }
    }

    /// Number converted to `f64`.
    pub fn as_f64(&self) -> Result<f64> {
        match self {
            JsonValue::Number(number) => number.as_f64(),
            _ => malformed("expected json number"),
        }
    }

    /// Number converted to `i64`.
    pub fn as_i64(&self) -> Result<i64> {
        match self {
            JsonValue::Number(number) => number.as_i64(),
            _ => malformed("expected json number"),
        }
    }

    /// Number converted to `i32`.
    pub fn as_i32(&self) -> Result<i32> {
        match self {
            JsonValue::Number(number) => number.as_i32(),
            _ => malformed("expected json number"),
        }
    }

    /// Number converted to `u64`.
    pub fn as_u64(&self) -> Result<u64> {
        match self {
            JsonValue::Number(number) => number.as_u64(),
            _ => malformed("expected json number"),
        }
    }

    /// Number converted to `f32`.
    pub fn as_f32(&self) -> Result<f32> {
        match self {
            JsonValue::Number(number) => number.as_f32(),
            _ => malformed("expected json number"),
        }
    }
}

/// Parses one JSON document with the rules in the module documentation.
pub fn parse_json(data: &[u8]) -> Result<JsonValue> {
    if data.len() > MAX_INPUT_BYTES {
        return Err(FormatError::Limit("input bytes"));
    }
    let body = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    let text = core::str::from_utf8(body).map_err(|_| FormatError::Malformed("json utf-8"))?;
    let mut parser = Parser { text, bytes: text.as_bytes(), pos: 0 };
    parser.skip_ws();
    let value = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return malformed("json trailing text");
    }
    Ok(value)
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && WS.contains(&self.bytes[self.pos]) {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue> {
        self.skip_ws();
        match self.peek() {
            None => malformed("json unexpected end"),
            Some(b'{') => self.parse_object(depth),
            Some(b'[') => self.parse_array(depth),
            Some(b'"') => Ok(JsonValue::String(self.parse_string()?)),
            Some(b't') => {
                self.expect_literal(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.expect_literal(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.expect_literal(b"null")?;
                Ok(JsonValue::Null)
            }
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            Some(_) => malformed("json unexpected character"),
        }
    }

    fn expect_literal(&mut self, literal: &[u8]) -> Result<()> {
        if self.bytes[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            Ok(())
        } else {
            malformed("json invalid literal")
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue> {
        if depth >= MAX_JSON_DEPTH {
            return Err(FormatError::Limit("json depth"));
        }
        self.pos += 1; // {
        let mut entries: Vec<(String, JsonValue)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return malformed("json object key");
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return malformed("json object colon");
            }
            self.pos += 1;
            let value = self.parse_value(depth + 1)?;
            if !seen.contains(&key) {
                seen.try_reserve(1).map_err(|_| FormatError::Allocation)?;
                entries.try_reserve(1).map_err(|_| FormatError::Allocation)?;
                seen.insert(key.clone());
                entries.push((key, value));
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        return Ok(JsonValue::Object(entries));
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(entries));
                }
                _ => return malformed("json object separator"),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue> {
        if depth >= MAX_JSON_DEPTH {
            return Err(FormatError::Limit("json depth"));
        }
        self.pos += 1; // [
        let mut items: Vec<JsonValue> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let value = self.parse_value(depth + 1)?;
            items.try_reserve(1).map_err(|_| FormatError::Allocation)?;
            items.push(value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        return Ok(JsonValue::Array(items));
                    }
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return malformed("json array separator"),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String> {
        self.pos += 1; // opening quote
        let mut out = String::new();
        let mut chunk_start = self.pos;
        loop {
            let byte = match self.peek() {
                Some(byte) => byte,
                None => return malformed("json unterminated string"),
            };
            if byte == b'"' {
                self.push_chunk(&mut out, chunk_start, self.pos)?;
                self.pos += 1;
                return Ok(out);
            }
            if byte == b'\\' {
                self.push_chunk(&mut out, chunk_start, self.pos)?;
                self.pos += 1;
                self.parse_escape(&mut out)?;
                chunk_start = self.pos;
                continue;
            }
            if byte < 0x20 {
                return malformed("json control character in string");
            }
            if byte < 0x80 {
                self.pos += 1;
            } else {
                let ch = self.text[self.pos..].chars().next().ok_or(FormatError::Malformed("json utf-8"))?;
                self.pos += ch.len_utf8();
            }
        }
    }

    fn push_chunk(&self, out: &mut String, start: usize, end: usize) -> Result<()> {
        let chunk = &self.text[start..end];
        out.try_reserve(chunk.len()).map_err(|_| FormatError::Allocation)?;
        out.push_str(chunk);
        Ok(())
    }

    fn parse_escape(&mut self, out: &mut String) -> Result<()> {
        let escaped = self.peek().ok_or(FormatError::Malformed("json escape"))?;
        self.pos += 1;
        let ch = match escaped {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{0008}',
            b'f' => '\u{000C}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let unit = self.parse_hex4()?;
                if (0xD800..=0xDBFF).contains(&unit) {
                    if self.bytes.get(self.pos) != Some(&b'\\') || self.bytes.get(self.pos + 1) != Some(&b'u') {
                        return malformed("json lone high surrogate");
                    }
                    self.pos += 2;
                    let low = self.parse_hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return malformed("json lone high surrogate");
                    }
                    let scalar = 0x10000 + (((unit as u32) - 0xD800) << 10) + ((low as u32) - 0xDC00);
                    char::from_u32(scalar).ok_or(FormatError::Malformed("json unicode escape"))?
                } else if (0xDC00..=0xDFFF).contains(&unit) {
                    return malformed("json lone low surrogate");
                } else {
                    char::from_u32(unit as u32).ok_or(FormatError::Malformed("json unicode escape"))?
                }
            }
            _ => return malformed("json invalid escape"),
        };
        out.try_reserve(ch.len_utf8()).map_err(|_| FormatError::Allocation)?;
        out.push(ch);
        Ok(())
    }

    fn parse_hex4(&mut self) -> Result<u16> {
        if self.pos + 4 > self.bytes.len() {
            return malformed("json unicode escape");
        }
        let mut value: u16 = 0;
        for _ in 0..4 {
            let digit = match self.bytes[self.pos] {
                b'0'..=b'9' => self.bytes[self.pos] - b'0',
                b'a'..=b'f' => self.bytes[self.pos] - b'a' + 10,
                b'A'..=b'F' => self.bytes[self.pos] - b'A' + 10,
                _ => return malformed("json unicode escape"),
            };
            value = (value << 4) | digit as u16;
            self.pos += 1;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<JsonValue> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return malformed("json leading zero");
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return malformed("json number"),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return malformed("json number");
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return malformed("json number");
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let token = &self.text[start..self.pos];
        parse_number_token(token).map(JsonValue::Number)
    }
}

fn parse_number_token(token: &str) -> Result<JsonNumber> {
    let negative = token.starts_with('-');
    let floating = token.bytes().any(|byte| matches!(byte, b'.' | b'e' | b'E'));
    if !floating {
        if token == "-0" {
            return Ok(JsonNumber::Float(-0.0));
        }
        if !negative {
            if let Ok(value) = token.parse::<i64>() {
                return Ok(JsonNumber::Int(value));
            }
            if let Ok(value) = token.parse::<u64>() {
                return Ok(JsonNumber::UInt(value));
            }
        } else if let Ok(value) = token.parse::<i64>() {
            return Ok(JsonNumber::Int(value));
        }
        let value = token.parse::<f64>().map_err(|_| FormatError::Malformed("json number"))?;
        if value.is_finite() {
            return Ok(JsonNumber::Float(value));
        }
        return malformed("json number out of range");
    }
    let value = token.parse::<f64>().map_err(|_| FormatError::Malformed("json number"))?;
    if !value.is_finite() {
        return malformed("json number out of range");
    }
    if value == 0.0 && significand_is_nonzero(token) {
        return malformed("json number underflow");
    }
    Ok(JsonNumber::Float(value))
}

fn significand_is_nonzero(token: &str) -> bool {
    let mantissa = token.split(['e', 'E']).next().unwrap_or(token);
    mantissa.bytes().any(|byte| matches!(byte, b'1'..=b'9'))
}

/// Writer options mirroring the `JSONEncoder.OutputFormatting` combinations
/// used by Castor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonWriteOptions {
    pub pretty: bool,
    pub sorted_keys: bool,
}

impl JsonWriteOptions {
    pub const COMPACT: Self = Self { pretty: false, sorted_keys: false };
    pub const COMPACT_SORTED: Self = Self { pretty: false, sorted_keys: true };
    pub const PRETTY: Self = Self { pretty: true, sorted_keys: false };
    pub const PRETTY_SORTED: Self = Self { pretty: true, sorted_keys: true };
}

/// Serialises `value` with the given formatting. Fails on non-finite numbers.
pub fn write_json(value: &JsonValue, options: JsonWriteOptions) -> Result<String> {
    let mut writer = Writer { out: String::new(), options };
    writer.write_value(value, 0)?;
    Ok(writer.out)
}

/// Compact JSON with default escaping (equivalent to `JSONEncoder()`).
pub fn write_json_compact(value: &JsonValue) -> Result<String> {
    write_json(value, JsonWriteOptions::COMPACT)
}

/// Pretty-printed JSON with sorted keys (equivalent to
/// `JSONEncoder` with `[.prettyPrinted, .sortedKeys]`).
pub fn write_json_pretty_sorted(value: &JsonValue) -> Result<String> {
    write_json(value, JsonWriteOptions::PRETTY_SORTED)
}

/// Formats one finite `f64` exactly as `JSONEncoder` does.
pub fn format_json_f64(value: f64) -> Result<String> {
    if !value.is_finite() {
        return malformed("json number is not finite");
    }
    if value == 0.0 {
        return Ok(if value.is_sign_negative() { "-0".to_string() } else { "0".to_string() });
    }
    let negative = value < 0.0;
    let magnitude = value.abs();
    // Rust's LowerExp emits the shortest round-trip decimal in scientific
    // form, which is the same digit sequence Swift's formatter uses.
    let scientific = format!("{:e}", magnitude);
    let (mantissa, exponent_text) = scientific.split_once('e').ok_or(FormatError::Malformed("json number format"))?;
    let exponent: i32 = exponent_text.parse().map_err(|_| FormatError::Malformed("json number format"))?;
    let digits: String = mantissa.chars().filter(|ch| *ch != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let mut out = String::new();
    if negative {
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
        let magnitude_exp = exponent.unsigned_abs();
        if magnitude_exp < 10 {
            out.push('0');
        }
        write!(&mut out, "{}", magnitude_exp).map_err(|_| FormatError::Malformed("json number format"))?;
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

/// Converts a Unix timestamp (seconds since 1970-01-01) to the `Double`
/// seconds-since-2001-01-01 value `Codable` `Date` uses by default.
pub fn apple_reference_date_seconds(unix_seconds: f64) -> f64 {
    unix_seconds - REFERENCE_DATE_UNIX_OFFSET
}

struct Writer {
    out: String,
    options: JsonWriteOptions,
}

impl Writer {
    fn push_indent(&mut self, level: usize) {
        for _ in 0..level {
            self.out.push_str("  ");
        }
    }

    fn write_string(&mut self, text: &str) {
        self.out.push('"');
        for ch in text.chars() {
            match ch {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '/' => self.out.push_str("\\/"),
                '\u{0008}' => self.out.push_str("\\b"),
                '\u{000C}' => self.out.push_str("\\f"),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                ch if (ch as u32) < 0x20 => {
                    let _ = write!(&mut self.out, "\\u{:04x}", ch as u32);
                }
                ch => self.out.push(ch),
            }
        }
        self.out.push('"');
    }

    fn write_number(&mut self, number: JsonNumber) -> Result<()> {
        match number {
            JsonNumber::Int(value) => {
                let _ = write!(&mut self.out, "{}", value);
            }
            JsonNumber::UInt(value) => {
                let _ = write!(&mut self.out, "{}", value);
            }
            JsonNumber::Float(value) => {
                let formatted = format_json_f64(value)?;
                self.out.push_str(&formatted);
            }
        }
        Ok(())
    }

    fn write_value(&mut self, value: &JsonValue, level: usize) -> Result<()> {
        match value {
            JsonValue::Null => self.out.push_str("null"),
            JsonValue::Bool(true) => self.out.push_str("true"),
            JsonValue::Bool(false) => self.out.push_str("false"),
            JsonValue::Number(number) => self.write_number(*number)?,
            JsonValue::String(text) => self.write_string(text),
            JsonValue::Array(items) => {
                if items.is_empty() {
                    self.out.push('[');
                    if self.options.pretty {
                        self.out.push_str("\n\n");
                        self.push_indent(level);
                    }
                    self.out.push(']');
                } else {
                    self.out.push('[');
                    for (index, item) in items.iter().enumerate() {
                        if index > 0 {
                            self.out.push(',');
                        }
                        if self.options.pretty {
                            self.out.push('\n');
                            self.push_indent(level + 1);
                        }
                        self.write_value(item, level + 1)?;
                    }
                    if self.options.pretty {
                        self.out.push('\n');
                        self.push_indent(level);
                    }
                    self.out.push(']');
                }
            }
            JsonValue::Object(entries) => {
                if entries.is_empty() {
                    self.out.push('{');
                    if self.options.pretty {
                        self.out.push_str("\n\n");
                        self.push_indent(level);
                    }
                    self.out.push('}');
                } else {
                    let mut order: Vec<usize> = (0..entries.len()).collect();
                    if self.options.sorted_keys {
                        order.sort_by(|&left, &right| entries[left].0.as_bytes().cmp(entries[right].0.as_bytes()));
                    }
                    self.out.push('{');
                    for (position, &index) in order.iter().enumerate() {
                        if position > 0 {
                            self.out.push(',');
                        }
                        if self.options.pretty {
                            self.out.push('\n');
                            self.push_indent(level + 1);
                        }
                        self.write_string(&entries[index].0);
                        if self.options.pretty {
                            self.out.push_str(" : ");
                        } else {
                            self.out.push(':');
                        }
                        self.write_value(&entries[index].1, level + 1)?;
                    }
                    if self.options.pretty {
                        self.out.push('\n');
                        self.push_indent(level);
                    }
                    self.out.push('}');
                }
            }
        }
        Ok(())
    }
}
