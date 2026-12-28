//! Strict reader for Castor's binary plist avatar archives (`.arils`).
//!
//! The crate parses a single `AvatarArchive` or a `QualityAvatarArchive`
//! (`front` + `side`) into typed values and encodes one versioned result blob
//! for the Swift side. Texture PNG bytes are not copied into the result: each
//! texture entry is an offset and length into the original input buffer.
//!
//! The binary plist reader has no external dependencies. The saved-pet JSON
//! reader keeps using `serde` and `serde_json` (with `float_roundtrip`), as
//! approved for phase 2. Phase 5 conversation, settings and install modules
//! use the unified `json` reader/writer here, which mirrors Apple's
//! `JSONDecoder` / `JSONEncoder` quirks. Both readers are deliberately
//! stricter than Swift's decoders in places: whenever they refuse input Swift
//! would read, the Swift wrapper falls back to `PropertyListDecoder` /
//! `JSONDecoder`, so rejecting more is always safe, while accepting anything
//! Swift rejects is not.

mod bp;
mod decode;
mod encode;
mod error;
pub mod json;
pub mod model;
mod saved_pet;

#[cfg(test)]
mod json_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod saved_pet_tests;

pub use error::FormatError;
pub use model::*;
pub use saved_pet::*;

/// Magic and version of the result blob shared with the Swift reader.
pub use encode::{RESULT_HEADER_LEN, RESULT_KIND_QUALITY, RESULT_KIND_SINGLE, RESULT_MAGIC, RESULT_VERSION};

/// Largest input accepted (256 MiB), shared by archive and saved-pet JSON
/// readers. Real archives are a few MiB and saved-pet files about 15 MB; the
/// limit bounds every input-sized allocation and keeps texture offsets far
/// inside 32-bit file sizes while leaving ample headroom.
pub const MAX_INPUT_BYTES: usize = 256 * 1024 * 1024;
/// Largest result blob including the 20-byte header (32 MiB). Parsed payload
/// excludes texture bytes; the largest local archive (7.4 MiB input) has a
/// 3.93 MiB result, so this leaves about 8x headroom while bounding
/// shared-object fan-out on hostile input.
pub const MAX_RESULT_BYTES: usize = 32 * 1024 * 1024;
/// Largest offset-table entry count (4,000,000). The largest local archive
/// has 577,043 objects; together with `MAX_INPUT_BYTES` this bounds `seen`.
pub const MAX_PLIST_OBJECTS: usize = 4_000_000;
/// Largest single plist array (2,000,000 elements, no array in the local
/// corpus comes close; the biggest archive has fewer objects in total).
pub const MAX_PLIST_COLLECTION_ENTRIES: usize = 2_000_000;
/// Largest single plist dictionary (100,000 keys; real rigs have < 100).
pub const MAX_PLIST_DICT_ENTRIES: usize = 100_000;
/// Deepest nested array/dict chain accepted (256; real archives stay under 20
/// and the walk is iterative, so this only bounds work on crafted input).
pub const MAX_PLIST_DEPTH: usize = 256;
/// Total object/edge visits while validating the full object table
/// (16,000,000; the largest local archive has ~577k objects).
pub const MAX_VALIDATION_STEPS: usize = 16_000_000;
/// Total key-string bytes decoded during full-table validation (32 MiB;
/// guards dictionaries whose keys share one large string object).
pub const MAX_VALIDATION_KEY_BYTES: usize = 32 * 1024 * 1024;
/// Largest typed list in the model (parts, ops, parameters, keys, vertices,
/// uvs, etc.; 1,000,000 items, above every count in the local corpus and
/// below what the result-size budget would allow).
pub const MAX_MODEL_ITEMS: usize = 1_000_000;

pub(crate) fn check_input_len(length: usize) -> Result<(), FormatError> {
    if length > MAX_INPUT_BYTES {
        Err(FormatError::Limit("input bytes"))
    } else {
        Ok(())
    }
}

/// Read one archive. The result is either a single `AvatarArchive` or a
/// `QualityAvatarArchive`, decided by the presence of the top-level `front`
/// key (the same order `PetSource.loadAsset` uses: Quality first, then single).
pub fn read_archive(data: &[u8]) -> Result<ParsedArchive, FormatError> {
    check_input_len(data.len())?;
    decode::decode(data)
}

/// Encode an already parsed archive into the versioned result blob.
pub fn encode_result(parsed: &ParsedArchive, input_len: usize) -> Result<Vec<u8>, FormatError> {
    encode::encode(parsed, input_len)
}

/// Parse and encode in one step (what the C ABI exposes).
pub fn read_archive_to_blob(data: &[u8]) -> Result<Vec<u8>, FormatError> {
    let parsed = read_archive(data)?;
    encode_result(&parsed, data.len())
}
