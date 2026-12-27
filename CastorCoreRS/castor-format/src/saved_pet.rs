//! Strict reader for saved `CastorPet.json` payloads.
//!
//! `serde` and `serde_json` (with `float_roundtrip`) parse the JSON; key
//! matching mirrors Swift's synthesized `Codable` decoding for
//! `SavedPetCharacter` / `PetSource.SavedPet` and `RigDocument`:
//!
//! - matched fields reject duplicate keys (Swift keeps the first; rejecting
//!   falls back to Swift), unknown keys are ignored;
//! - optionals are `decodeIfPresent`: missing or `null` is `None`;
//! - `document` mirrors `RigDocument`'s stored properties without calling
//!   `validate()` (the Swift decoder does not validate on decode);
//! - `evasionStyle` is validated against `EvasionStyle` only in Mac mode;
//!   `PetSource` ignores the field completely;
//! - base64 matches Swift's `Data` decoding for valid inputs: standard
//!   alphabet, padding required, whitespace/URL alphabet rejected, non-zero
//!   leftover pad bits accepted and ignored.
//!
//! The reader is deliberately stricter than Swift for some malformed or
//! unusual inputs (UTF-16/BOM, trailing commas, deep nesting, duplicate keys,
//! integer-valued floats for `Int`, extra base64 padding); whenever Rust
//! refuses input Swift accepts, the Swift wrapper falls back to
//! `JSONDecoder`, so refusing more is safe while accepting less than Swift is
//! not.

use std::fmt;

use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;

use crate::error::{FormatError, Result};
use crate::model::Rect;
use crate::check_input_len;

/// Magic and version of the saved-pet result blob shared with Swift.
pub const SAVED_PET_RESULT_MAGIC: [u8; 4] = *b"CFPJ";
pub const SAVED_PET_RESULT_VERSION: u32 = 1;
/// Magic (4) + version (4) + input length (8).
pub const SAVED_PET_RESULT_HEADER_LEN: usize = 16;

/// Largest saved-pet result blob (256 MiB). Base64 decoding of a 256 MiB JSON
/// input yields at most 192 MiB of data; the document fields fit inside the
/// remaining budget. Largest local fixture is ~15 MB, leaving >16x headroom.
pub const MAX_SAVED_PET_RESULT_BYTES: usize = 256 * 1024 * 1024;
/// Largest decoded byte payload for one base64 field (192 MiB = 3/4 of the
/// 256 MiB input cap; each field also shares the result-size budget).
pub const MAX_SAVED_PET_DATA_BYTES: usize = 192 * 1024 * 1024;
/// Largest `document.parts` array (100,000; real rigs have <= 64 parts, so
/// this bounds the typed vector and result before allocation).
pub const MAX_SAVED_PET_PARTS: usize = 100_000;
/// Maximum JSON container nesting (128, matching `serde_json`'s recursion
/// limit). Enforced by a raw scan as well because `serde_json` skips ignored
/// unknown values iteratively without applying its recursion limit; deeper
/// input is rejected and falls back to Swift.
pub const MAX_SAVED_PET_JSON_DEPTH: usize = 128;

// Internal error markers used by custom `Deserialize` implementations to map
// serde errors back to `FormatError` categories.
const MARK_ALLOCATION: &str = "castor-saved-pet:allocation";
const MARK_LIMIT_DATA: &str = "castor-saved-pet:limit:data";
const MARK_LIMIT_PARTS: &str = "castor-saved-pet:limit:parts";

#[derive(Debug, Clone, PartialEq)]
pub struct SavedPet {
    pub document: Option<SavedPetRigDocument>,
    pub image_data: Option<Vec<u8>>,
    pub arils_archive_data: Option<Vec<u8>>,
    pub quality_archive_data: Option<Vec<u8>>,
    pub evasion_style: Option<EvasionStyle>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SavedPetRigDocument {
    pub version: i64,
    pub image_name: Option<String>,
    /// `[width, height]` from `imageSize`.
    pub image_size: [f64; 2],
    pub parts: Vec<SavedPetRigPart>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SavedPetRigPart {
    /// Canonical uppercase 36-character UUID string (Swift `UUID.uuidString`).
    pub id: String,
    pub kind: SavedPetPartKind,
    pub normalized_rect: Rect,
    pub shape: SavedPetShape,
    pub anchor_point: [f64; 2],
    pub z_index: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedPetPartKind {
    Head,
    LeftEye,
    RightEye,
    Mouth,
    Body,
    Hair,
}

impl SavedPetPartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SavedPetPartKind::Head => "head",
            SavedPetPartKind::LeftEye => "leftEye",
            SavedPetPartKind::RightEye => "rightEye",
            SavedPetPartKind::Mouth => "mouth",
            SavedPetPartKind::Body => "body",
            SavedPetPartKind::Hair => "hair",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "head" => SavedPetPartKind::Head,
            "leftEye" => SavedPetPartKind::LeftEye,
            "rightEye" => SavedPetPartKind::RightEye,
            "mouth" => SavedPetPartKind::Mouth,
            "body" => SavedPetPartKind::Body,
            "hair" => SavedPetPartKind::Hair,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedPetShape {
    Rectangle,
    Ellipse,
}

impl SavedPetShape {
    pub fn as_str(self) -> &'static str {
        match self {
            SavedPetShape::Rectangle => "rectangle",
            SavedPetShape::Ellipse => "ellipse",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "rectangle" => SavedPetShape::Rectangle,
            "ellipse" => SavedPetShape::Ellipse,
            _ => return None,
        })
    }
}

/// `EvasionStyle` raw values from Swift `CastorCore`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvasionStyle {
    Cute,
    Calm,
    Cool,
    Proud,
    Robot,
}

impl EvasionStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            EvasionStyle::Cute => "cute",
            EvasionStyle::Calm => "calm",
            EvasionStyle::Cool => "cool",
            EvasionStyle::Proud => "proud",
            EvasionStyle::Robot => "robot",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "cute" => EvasionStyle::Cute,
            "calm" => EvasionStyle::Calm,
            "cool" => EvasionStyle::Cool,
            "proud" => EvasionStyle::Proud,
            "robot" => EvasionStyle::Robot,
            _ => return None,
        })
    }
}

// ------------------------------------------------------- deserialization ---

fn custom_error<E: de::Error>(error: FormatError) -> E {
    match error {
        FormatError::Malformed(message) => E::custom(message),
        FormatError::Limit("parts") => E::custom(MARK_LIMIT_PARTS),
        FormatError::Limit("data bytes") => E::custom(MARK_LIMIT_DATA),
        FormatError::Limit(message) => E::custom(message),
        FormatError::Allocation => E::custom(MARK_ALLOCATION),
    }
}

fn map_serde_error(error: serde_json::Error) -> FormatError {
    let text = error.to_string();
    if text.contains(MARK_ALLOCATION) {
        FormatError::Allocation
    } else if text.contains(MARK_LIMIT_DATA) {
        FormatError::Limit("data bytes")
    } else if text.contains(MARK_LIMIT_PARTS) {
        FormatError::Limit("parts")
    } else {
        FormatError::Malformed("json")
    }
}

struct RawSavedPetStrict {
    document: Option<RawRigDocument>,
    image_data: Option<Base64Data>,
    arils_archive_data: Option<Base64Data>,
    quality_archive_data: Option<Base64Data>,
    evasion_style: Option<EvasionStyle>,
}

struct RawSavedPetLenient {
    document: Option<RawRigDocument>,
    image_data: Option<Base64Data>,
    arils_archive_data: Option<Base64Data>,
    quality_archive_data: Option<Base64Data>,
}

// Hand-written map-only `Deserialize` implementations: serde's derive also
// accepts JSON arrays for structs (positional fields) and objects for unit
// enums, while Swift's `JSONDecoder` requires a JSON object and a JSON string.
// Rejecting those keeps Rust from ever accepting input Swift rejects.

impl<'de> Deserialize<'de> for RawSavedPetStrict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct MapVisitor;

        impl<'de> Visitor<'de> for MapVisitor {
            type Value = RawSavedPetStrict;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a saved pet JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut document: Option<Option<RawRigDocument>> = None;
                let mut image_data: Option<Option<Base64Data>> = None;
                let mut arils_archive_data: Option<Option<Base64Data>> = None;
                let mut quality_archive_data: Option<Option<Base64Data>> = None;
                let mut evasion_style: Option<Option<EvasionStyle>> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "document" => {
                            if document.is_some() {
                                return Err(de::Error::duplicate_field("document"));
                            }
                            document = Some(map.next_value()?);
                        }
                        "imageData" => {
                            if image_data.is_some() {
                                return Err(de::Error::duplicate_field("imageData"));
                            }
                            image_data = Some(map.next_value()?);
                        }
                        "arilsArchiveData" => {
                            if arils_archive_data.is_some() {
                                return Err(de::Error::duplicate_field("arilsArchiveData"));
                            }
                            arils_archive_data = Some(map.next_value()?);
                        }
                        "qualityArchiveData" => {
                            if quality_archive_data.is_some() {
                                return Err(de::Error::duplicate_field("qualityArchiveData"));
                            }
                            quality_archive_data = Some(map.next_value()?);
                        }
                        "evasionStyle" => {
                            if evasion_style.is_some() {
                                return Err(de::Error::duplicate_field("evasionStyle"));
                            }
                            evasion_style = Some(map.next_value()?);
                        }
                        _ => {
                            let _: IgnoredAny = map.next_value()?;
                        }
                    }
                }
                Ok(RawSavedPetStrict {
                    document: document.unwrap_or(None),
                    image_data: image_data.unwrap_or(None),
                    arils_archive_data: arils_archive_data.unwrap_or(None),
                    quality_archive_data: quality_archive_data.unwrap_or(None),
                    evasion_style: evasion_style.unwrap_or(None),
                })
            }
        }

        deserializer.deserialize_map(MapVisitor)
    }
}

impl<'de> Deserialize<'de> for RawSavedPetLenient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct MapVisitor;

        impl<'de> Visitor<'de> for MapVisitor {
            type Value = RawSavedPetLenient;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a saved pet JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut document: Option<Option<RawRigDocument>> = None;
                let mut image_data: Option<Option<Base64Data>> = None;
                let mut arils_archive_data: Option<Option<Base64Data>> = None;
                let mut quality_archive_data: Option<Option<Base64Data>> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "document" => {
                            if document.is_some() {
                                return Err(de::Error::duplicate_field("document"));
                            }
                            document = Some(map.next_value()?);
                        }
                        "imageData" => {
                            if image_data.is_some() {
                                return Err(de::Error::duplicate_field("imageData"));
                            }
                            image_data = Some(map.next_value()?);
                        }
                        "arilsArchiveData" => {
                            if arils_archive_data.is_some() {
                                return Err(de::Error::duplicate_field("arilsArchiveData"));
                            }
                            arils_archive_data = Some(map.next_value()?);
                        }
                        "qualityArchiveData" => {
                            if quality_archive_data.is_some() {
                                return Err(de::Error::duplicate_field("qualityArchiveData"));
                            }
                            quality_archive_data = Some(map.next_value()?);
                        }
                        _ => {
                            let _: IgnoredAny = map.next_value()?;
                        }
                    }
                }
                Ok(RawSavedPetLenient {
                    document: document.unwrap_or(None),
                    image_data: image_data.unwrap_or(None),
                    arils_archive_data: arils_archive_data.unwrap_or(None),
                    quality_archive_data: quality_archive_data.unwrap_or(None),
                })
            }
        }

        deserializer.deserialize_map(MapVisitor)
    }
}

struct RawRigDocument {
    version: i64,
    image_name: Option<String>,
    image_size: FloatPair,
    parts: BoundedParts,
}

impl<'de> Deserialize<'de> for RawRigDocument {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct MapVisitor;

        impl<'de> Visitor<'de> for MapVisitor {
            type Value = RawRigDocument;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a rig document JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut version: Option<i64> = None;
                let mut image_name: Option<Option<String>> = None;
                let mut image_size: Option<FloatPair> = None;
                let mut parts: Option<BoundedParts> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "version" => {
                            if version.is_some() {
                                return Err(de::Error::duplicate_field("version"));
                            }
                            version = Some(map.next_value()?);
                        }
                        "imageName" => {
                            if image_name.is_some() {
                                return Err(de::Error::duplicate_field("imageName"));
                            }
                            image_name = Some(map.next_value()?);
                        }
                        "imageSize" => {
                            if image_size.is_some() {
                                return Err(de::Error::duplicate_field("imageSize"));
                            }
                            image_size = Some(map.next_value()?);
                        }
                        "parts" => {
                            if parts.is_some() {
                                return Err(de::Error::duplicate_field("parts"));
                            }
                            parts = Some(map.next_value()?);
                        }
                        _ => {
                            let _: IgnoredAny = map.next_value()?;
                        }
                    }
                }
                Ok(RawRigDocument {
                    version: version.ok_or_else(|| de::Error::missing_field("version"))?,
                    image_name: image_name.unwrap_or(None),
                    image_size: image_size
                        .ok_or_else(|| de::Error::missing_field("imageSize"))?,
                    parts: parts.ok_or_else(|| de::Error::missing_field("parts"))?,
                })
            }
        }

        deserializer.deserialize_map(MapVisitor)
    }
}

struct RawRigPart {
    id: UuidString,
    kind: SavedPetPartKind,
    normalized_rect: RectValue,
    shape: SavedPetShape,
    anchor_point: FloatPair,
    z_index: f64,
}

impl<'de> Deserialize<'de> for RawRigPart {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct MapVisitor;

        impl<'de> Visitor<'de> for MapVisitor {
            type Value = RawRigPart;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a rig part JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut id: Option<UuidString> = None;
                let mut kind: Option<SavedPetPartKind> = None;
                let mut normalized_rect: Option<RectValue> = None;
                let mut shape: Option<SavedPetShape> = None;
                let mut anchor_point: Option<FloatPair> = None;
                let mut z_index: Option<f64> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "id" => {
                            if id.is_some() {
                                return Err(de::Error::duplicate_field("id"));
                            }
                            id = Some(map.next_value()?);
                        }
                        "kind" => {
                            if kind.is_some() {
                                return Err(de::Error::duplicate_field("kind"));
                            }
                            kind = Some(map.next_value()?);
                        }
                        "normalizedRect" => {
                            if normalized_rect.is_some() {
                                return Err(de::Error::duplicate_field("normalizedRect"));
                            }
                            normalized_rect = Some(map.next_value()?);
                        }
                        "shape" => {
                            if shape.is_some() {
                                return Err(de::Error::duplicate_field("shape"));
                            }
                            shape = Some(map.next_value()?);
                        }
                        "anchorPoint" => {
                            if anchor_point.is_some() {
                                return Err(de::Error::duplicate_field("anchorPoint"));
                            }
                            anchor_point = Some(map.next_value()?);
                        }
                        "zIndex" => {
                            if z_index.is_some() {
                                return Err(de::Error::duplicate_field("zIndex"));
                            }
                            z_index = Some(map.next_value()?);
                        }
                        _ => {
                            let _: IgnoredAny = map.next_value()?;
                        }
                    }
                }
                Ok(RawRigPart {
                    id: id.ok_or_else(|| de::Error::missing_field("id"))?,
                    kind: kind.ok_or_else(|| de::Error::missing_field("kind"))?,
                    normalized_rect: normalized_rect
                        .ok_or_else(|| de::Error::missing_field("normalizedRect"))?,
                    shape: shape.ok_or_else(|| de::Error::missing_field("shape"))?,
                    anchor_point: anchor_point
                        .ok_or_else(|| de::Error::missing_field("anchorPoint"))?,
                    z_index: z_index.ok_or_else(|| de::Error::missing_field("zIndex"))?,
                })
            }
        }

        deserializer.deserialize_map(MapVisitor)
    }
}

fn parse_string_enum<'de, D: Deserializer<'de>, T: 'static>(
    deserializer: D,
    expected: &'static str,
    parse: fn(&str) -> Option<T>,
) -> std::result::Result<T, D::Error> {
    struct EnumVisitor<T> {
        expected: &'static str,
        parse: fn(&str) -> Option<T>,
    }

    impl<'de, T> Visitor<'de> for EnumVisitor<T> {
        type Value = T;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str(self.expected)
        }

        fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Self::Value, E> {
            (self.parse)(value).ok_or_else(|| de::Error::unknown_variant(value, &[]))
        }
    }

    deserializer.deserialize_str(EnumVisitor { expected, parse })
}

impl<'de> Deserialize<'de> for EvasionStyle {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        parse_string_enum(deserializer, "an EvasionStyle string", EvasionStyle::parse)
    }
}

impl<'de> Deserialize<'de> for SavedPetPartKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        parse_string_enum(deserializer, "a rig part kind string", SavedPetPartKind::parse)
    }
}

impl<'de> Deserialize<'de> for SavedPetShape {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        parse_string_enum(deserializer, "a rig part shape string", SavedPetShape::parse)
    }
}

/// `CGSize` / `CGPoint` Codable wire form: a JSON array whose first two
/// numbers are decoded; Swift's unkeyed container ignores any extra elements.
struct FloatPair([f64; 2]);

impl<'de> Deserialize<'de> for FloatPair {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct PairVisitor;

        impl<'de> Visitor<'de> for PairVisitor {
            type Value = FloatPair;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an array of two numbers")
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let first: f64 = sequence
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let second: f64 = sequence
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                while sequence.next_element::<IgnoredAny>()?.is_some() {}
                Ok(FloatPair([first, second]))
            }
        }

        deserializer.deserialize_seq(PairVisitor)
    }
}

/// `CGRect` Codable wire form: `[[x, y], [width, height]]`. Like Swift's
/// nested unkeyed containers, extra elements at either level are ignored.
struct RectValue(Rect);

impl<'de> Deserialize<'de> for RectValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct RectVisitor;

        impl<'de> Visitor<'de> for RectVisitor {
            type Value = RectValue;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a rectangle array of two point arrays")
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let origin: FloatPair = sequence
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let size: FloatPair = sequence
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                while sequence.next_element::<IgnoredAny>()?.is_some() {}
                Ok(RectValue(Rect {
                    x: origin.0[0],
                    y: origin.0[1],
                    width: size.0[0],
                    height: size.0[1],
                }))
            }
        }

        deserializer.deserialize_seq(RectVisitor)
    }
}

struct BoundedParts(Vec<RawRigPart>);

impl<'de> Deserialize<'de> for BoundedParts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct PartsVisitor;

        impl<'de> Visitor<'de> for PartsVisitor {
            type Value = BoundedParts;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an array of rig parts")
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut parts: Vec<RawRigPart> = Vec::new();
                loop {
                    let Some(part) = sequence.next_element::<RawRigPart>()? else {
                        break;
                    };
                    if parts.len() >= MAX_SAVED_PET_PARTS {
                        return Err(de::Error::custom(MARK_LIMIT_PARTS));
                    }
                    if parts.len() == parts.capacity() {
                        parts
                            .try_reserve(1)
                            .map_err(|_| de::Error::custom(MARK_ALLOCATION))?;
                    }
                    parts.push(part);
                }
                Ok(BoundedParts(parts))
            }
        }

        deserializer.deserialize_seq(PartsVisitor)
    }
}

/// Swift `UUID` Codable decoding: `UUID(uuidString:)` accepts the canonical
/// 36-character dashed form in either hex case, and `uuidString` normalizes it
/// to uppercase. Braces, missing dashes, whitespace and non-hex are rejected.
struct UuidString(String);

fn normalize_uuid(value: &str) -> Result<String> {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return Err(FormatError::Malformed("uuid"));
    }
    let mut normalized = [0u8; 36];
    for (index, &byte) in bytes.iter().enumerate() {
        let is_dash = matches!(index, 8 | 13 | 18 | 23);
        if is_dash {
            if byte != b'-' {
                return Err(FormatError::Malformed("uuid"));
            }
            normalized[index] = b'-';
        } else if byte.is_ascii_hexdigit() {
            normalized[index] = byte.to_ascii_uppercase();
        } else {
            return Err(FormatError::Malformed("uuid"));
        }
    }
    let text = std::str::from_utf8(&normalized).map_err(|_| FormatError::Malformed("uuid"))?;
    let mut output = String::new();
    output
        .try_reserve_exact(36)
        .map_err(|_| FormatError::Allocation)?;
    output.push_str(text);
    Ok(output)
}

impl<'de> Deserialize<'de> for UuidString {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct UuidVisitor;

        impl<'de> Visitor<'de> for UuidVisitor {
            type Value = UuidString;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a UUID string")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Self::Value, E> {
                normalize_uuid(value)
                    .map(UuidString)
                    .map_err(|error| match error {
                        FormatError::Malformed(_) => E::custom("invalid UUID string"),
                        other => custom_error(other),
                    })
            }
        }

        deserializer.deserialize_str(UuidVisitor)
    }
}

struct Base64Data(Vec<u8>);

const fn build_base64_table() -> [u8; 256] {
    let mut table = [0xFFu8; 256];
    let mut index = 0usize;
    while index < 26 {
        table[b'A' as usize + index] = index as u8;
        table[b'a' as usize + index] = (26 + index) as u8;
        index += 1;
    }
    index = 0;
    while index < 10 {
        table[b'0' as usize + index] = (52 + index) as u8;
        index += 1;
    }
    table[b'+' as usize] = 62;
    table[b'/' as usize] = 63;
    table
}

const BASE64_TABLE: [u8; 256] = build_base64_table();

/// Swift-compatible base64 for well-formed inputs: length multiple of 4,
/// standard alphabet, padding only at the end (1 or 2 `=`), empty accepted.
/// Leftover pad bits of the final partial group are accepted and ignored.
/// Extra/misplaced `=` that Foundation tolerates are rejected here (stricter).
/// Table-driven decoding keeps the 15 MB saved-pet path within Swift's time.
fn decode_base64(text: &str) -> Result<Vec<u8>> {
    decode_base64_with_limit(text, MAX_SAVED_PET_DATA_BYTES)
}

pub(crate) fn decode_base64_with_limit(text: &str, max_decoded: usize) -> Result<Vec<u8>> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() % 4 != 0 {
        return Err(FormatError::Malformed("base64"));
    }
    let padding = bytes.iter().rev().take_while(|&&byte| byte == b'=').count();
    if padding > 2 {
        return Err(FormatError::Malformed("base64"));
    }
    let data_len = bytes.len() - padding;
    let tail = data_len % 4;
    if padding > 0 && (4 - tail) % 4 != padding {
        return Err(FormatError::Malformed("base64"));
    }
    if tail == 1 {
        return Err(FormatError::Malformed("base64"));
    }
    let decoded_len = (data_len / 4)
        .checked_mul(3)
        .and_then(|length| {
            length.checked_add(match tail {
                0 => 0,
                2 => 1,
                3 => 2,
                _ => return None,
            })
        })
        .ok_or(FormatError::Malformed("base64"))?;
    if decoded_len > max_decoded {
        return Err(FormatError::Limit("data bytes"));
    }
    let mut output: Vec<u8> = Vec::new();
    output
        .try_reserve_exact(decoded_len)
        .map_err(|_| FormatError::Allocation)?;
    output.resize(decoded_len, 0);
    let full = data_len - tail;
    for (source, destination) in bytes[..full]
        .chunks_exact(4)
        .zip(output[..full / 4 * 3].chunks_exact_mut(3))
    {
        let a = BASE64_TABLE[source[0] as usize];
        let b = BASE64_TABLE[source[1] as usize];
        let c = BASE64_TABLE[source[2] as usize];
        let d = BASE64_TABLE[source[3] as usize];
        if (a | b | c | d) & 0xC0 != 0 {
            return Err(FormatError::Malformed("base64"));
        }
        destination[0] = (a << 2) | (b >> 4);
        destination[1] = (b << 4) | (c >> 2);
        destination[2] = (c << 6) | d;
    }
    let out_index = full / 4 * 3;
    if tail == 2 {
        let a = BASE64_TABLE[bytes[full] as usize];
        let b = BASE64_TABLE[bytes[full + 1] as usize];
        if (a | b) & 0xC0 != 0 {
            return Err(FormatError::Malformed("base64"));
        }
        output[out_index] = (a << 2) | (b >> 4);
    } else if tail == 3 {
        let a = BASE64_TABLE[bytes[full] as usize];
        let b = BASE64_TABLE[bytes[full + 1] as usize];
        let c = BASE64_TABLE[bytes[full + 2] as usize];
        if (a | b | c) & 0xC0 != 0 {
            return Err(FormatError::Malformed("base64"));
        }
        output[out_index] = (a << 2) | (b >> 4);
        output[out_index + 1] = (b << 4) | (c >> 2);
    }
    debug_assert_eq!(output.len(), decoded_len);
    Ok(output)
}

impl<'de> Deserialize<'de> for Base64Data {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Base64Visitor;

        impl<'de> Visitor<'de> for Base64Visitor {
            type Value = Base64Data;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a base64 string")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Self::Value, E> {
                decode_base64(value).map(Base64Data).map_err(|error| match error {
                    FormatError::Malformed(_) => E::custom("invalid base64"),
                    other => custom_error(other),
                })
            }
        }

        deserializer.deserialize_str(Base64Visitor)
    }
}

fn convert_document(raw: RawRigDocument) -> SavedPetRigDocument {
    SavedPetRigDocument {
        version: raw.version,
        image_name: raw.image_name,
        image_size: raw.image_size.0,
        parts: raw
            .parts
            .0
            .into_iter()
            .map(|part| SavedPetRigPart {
                id: part.id.0,
                kind: part.kind,
                normalized_rect: part.normalized_rect.0,
                shape: part.shape,
                anchor_point: part.anchor_point.0,
                z_index: part.z_index,
            })
            .collect(),
    }
}

/// Reject number literals Swift's JSONDecoder Double rejects even though
/// serde_json accepts them: zero mantissa with an exponent (some forms such
/// as `0E5` are "not representable in Swift"), nonzero literals that
/// underflow to zero (`1e-324`), and non-finite results. Refusing a few
/// extra forms Swift accepts (for example `0E+5`) is stricter and safe.
fn validate_number_token(token: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(token).map_err(|_| FormatError::Malformed("json number"))?;
    let mantissa = match text.find(['e', 'E']) {
        Some(index) => &text[..index],
        None => text,
    };
    let nonzero = mantissa.bytes().any(|byte| matches!(byte, b'1'..=b'9'));
    if mantissa.len() != text.len() && !nonzero {
        return Err(FormatError::Malformed("json number"));
    }
    let value = text
        .parse::<f64>()
        .map_err(|_| FormatError::Malformed("json number"))?;
    if !value.is_finite() || (value == 0.0 && nonzero) {
        return Err(FormatError::Malformed("json number"));
    }
    Ok(())
}

/// Bound container nesting and reject number forms Swift's JSONDecoder
/// rejects. Runs on raw JSON because serde_json's fast skip path for ignored
/// unknown values does not apply its own recursion limit or number-range
/// check. Byte scanning is safe for UTF-8: scanner characters are ASCII and
/// never occur inside multibyte sequences; invalid UTF-8 is rejected first.
fn check_json_tokens(data: &[u8]) -> Result<()> {
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < data.len() {
        let byte = data[index];
        if byte == b'"' {
            // Skip the whole string quickly; escaped quote/backslash pairs are
            // stepped over so only a real terminating quote ends the string.
            index += 1;
            loop {
                let Some(offset) = data[index..]
                    .iter()
                    .position(|&candidate| candidate == b'"' || candidate == b'\\')
                else {
                    return Ok(());
                };
                index += offset;
                if data[index] == b'"' {
                    index += 1;
                    break;
                }
                index += 1;
                if index >= data.len() {
                    return Ok(());
                }
                index += 1;
            }
            continue;
        }
        match byte {
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_SAVED_PET_JSON_DEPTH {
                    return Err(FormatError::Limit("json depth"));
                }
                index += 1;
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            b'-' | b'0'..=b'9' => {
                let start = index;
                while index < data.len()
                    && matches!(
                        data[index],
                        b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
                    )
                {
                    index += 1;
                }
                validate_number_token(&data[start..index])?;
            }
            _ => index += 1,
        }
    }
    Ok(())
}

/// Parse a saved-pet JSON document. `validate_evasion_style` selects Mac
/// `SavedPetCharacter` semantics (known `EvasionStyle` required when present);
/// `false` matches `PetSource.SavedPet`, which ignores the key entirely.
pub fn read_saved_pet(data: &[u8], validate_evasion_style: bool) -> Result<SavedPet> {
    check_input_len(data.len())?;
    if std::str::from_utf8(data).is_err() {
        return Err(FormatError::Malformed("utf8"));
    }
    check_json_tokens(data)?;
    if validate_evasion_style {
        let raw: RawSavedPetStrict =
            serde_json::from_slice(data).map_err(map_serde_error)?;
        Ok(SavedPet {
            document: raw.document.map(convert_document),
            image_data: raw.image_data.map(|data| data.0),
            arils_archive_data: raw.arils_archive_data.map(|data| data.0),
            quality_archive_data: raw.quality_archive_data.map(|data| data.0),
            evasion_style: raw.evasion_style,
        })
    } else {
        let raw: RawSavedPetLenient =
            serde_json::from_slice(data).map_err(map_serde_error)?;
        Ok(SavedPet {
            document: raw.document.map(convert_document),
            image_data: raw.image_data.map(|data| data.0),
            arils_archive_data: raw.arils_archive_data.map(|data| data.0),
            quality_archive_data: raw.quality_archive_data.map(|data| data.0),
            evasion_style: None,
        })
    }
}

// ----------------------------------------------------------- encoding ---

struct Writer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Writer {
    fn new(limit: usize, initial: usize) -> Result<Self> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve(initial.min(limit).min(4096))
            .map_err(|_| FormatError::Allocation)?;
        Ok(Self { bytes, limit })
    }

    fn ensure(&mut self, extra: usize) -> Result<()> {
        let new_len = self
            .bytes
            .len()
            .checked_add(extra)
            .ok_or(FormatError::Limit("result size"))?;
        if new_len > self.limit {
            return Err(FormatError::Limit("result size"));
        }
        self.bytes
            .try_reserve(extra)
            .map_err(|_| FormatError::Allocation)
    }

    fn raw(&mut self, bytes: &[u8]) -> Result<()> {
        self.ensure(bytes.len())?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn u32(&mut self, value: u32) -> Result<()> {
        self.raw(&value.to_le_bytes())
    }

    fn u64(&mut self, value: u64) -> Result<()> {
        self.raw(&value.to_le_bytes())
    }

    fn i64(&mut self, value: i64) -> Result<()> {
        self.raw(&value.to_le_bytes())
    }

    fn f64(&mut self, value: f64) -> Result<()> {
        self.u64(value.to_bits())
    }

    fn string(&mut self, value: &str) -> Result<()> {
        let len = u32::try_from(value.len()).map_err(|_| FormatError::Limit("string"))?;
        self.u32(len)?;
        self.raw(value.as_bytes())
    }

    fn bytes_field(&mut self, value: Option<&[u8]>) -> Result<()> {
        match value {
            None => self.u32(0),
            Some(bytes) => {
                self.u32(1)?;
                let len = u64::try_from(bytes.len()).map_err(|_| FormatError::Limit("data"))?;
                self.u64(len)?;
                self.raw(bytes)
            }
        }
    }

    fn string_field(&mut self, value: Option<&str>) -> Result<()> {
        match value {
            None => self.u32(0),
            Some(text) => {
                self.u32(1)?;
                self.string(text)
            }
        }
    }
}

/// Encode a parsed saved pet into the versioned result blob.
pub fn encode_saved_pet(parsed: &SavedPet, input_len: usize) -> Result<Vec<u8>> {
    encode_saved_pet_with_limit(parsed, input_len, MAX_SAVED_PET_RESULT_BYTES)
}

pub(crate) fn encode_saved_pet_with_limit(
    parsed: &SavedPet,
    input_len: usize,
    limit: usize,
) -> Result<Vec<u8>> {
    let mut writer = Writer::new(limit, input_len)?;
    writer.raw(&SAVED_PET_RESULT_MAGIC)?;
    writer.u32(SAVED_PET_RESULT_VERSION)?;
    writer.u64(u64::try_from(input_len).map_err(|_| FormatError::Limit("input"))?)?;

    match &parsed.document {
        None => writer.u32(0)?,
        Some(document) => {
            writer.u32(1)?;
            writer.i64(document.version)?;
            writer.string_field(document.image_name.as_deref())?;
            writer.f64(document.image_size[0])?;
            writer.f64(document.image_size[1])?;
            let part_count = u32::try_from(document.parts.len())
                .map_err(|_| FormatError::Limit("parts"))?;
            writer.u32(part_count)?;
            for part in &document.parts {
                writer.string(&part.id)?;
                writer.string(part.kind.as_str())?;
                writer.f64(part.normalized_rect.x)?;
                writer.f64(part.normalized_rect.y)?;
                writer.f64(part.normalized_rect.width)?;
                writer.f64(part.normalized_rect.height)?;
                writer.string(part.shape.as_str())?;
                writer.f64(part.anchor_point[0])?;
                writer.f64(part.anchor_point[1])?;
                writer.f64(part.z_index)?;
            }
        }
    }

    writer.bytes_field(parsed.image_data.as_deref())?;
    writer.bytes_field(parsed.arils_archive_data.as_deref())?;
    writer.bytes_field(parsed.quality_archive_data.as_deref())?;
    writer.string_field(parsed.evasion_style.map(EvasionStyle::as_str))?;
    Ok(writer.bytes)
}

/// Parse and encode in one step (what the C ABI exposes).
pub fn read_saved_pet_to_blob(data: &[u8], validate_evasion_style: bool) -> Result<Vec<u8>> {
    let parsed = read_saved_pet(data, validate_evasion_style)?;
    encode_saved_pet(&parsed, data.len())
}

