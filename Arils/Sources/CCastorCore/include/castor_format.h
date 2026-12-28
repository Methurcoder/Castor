#ifndef CASTOR_FORMAT_H
#define CASTOR_FORMAT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum {
    CASTOR_FORMAT_OK = 0,
    CASTOR_FORMAT_INVALID_ARGUMENT = 1,
    CASTOR_FORMAT_INTERNAL_ERROR = 3,
    CASTOR_FORMAT_MALFORMED = 4
};

/// Version of the result blob layout written by `castor_format_read_archive`.
#define CASTOR_FORMAT_RESULT_VERSION 1u

/// Version of the result blob layout written by `castor_format_read_saved_pet`.
#define CASTOR_FORMAT_SAVED_PET_RESULT_VERSION 1u

/// `flags` bit for `castor_format_read_saved_pet`. Set: `evasionStyle` must
/// be a known EvasionStyle (`cute`, `calm`, `cool`, `proud`, `robot`) like
/// Mac `SavedPetCharacter`. Clear: ignore the field like `PetSource.SavedPet`.
#define CASTOR_FORMAT_SAVED_PET_VALIDATE_EVASION_STYLE 1u

/// Reads a binary plist `AvatarArchive` or `QualityAvatarArchive` (single
/// `AvatarArchive` when the top level has no `front` key, otherwise a Quality
/// archive) into one owned result blob.
///
/// The blob starts with magic "CFMT", its u32 little-endian version
/// (`CASTOR_FORMAT_RESULT_VERSION`), a u32 kind (0 single, 1 quality) and a u64
/// input length, followed by the typed archive model. Texture PNG bytes are
/// not copied: each texture entry carries a u64 offset and u64 length into
/// `data`. On success writes `*out_blob` and `*out_length` and returns
/// `CASTOR_FORMAT_OK`; on any error returns a non-zero status and leaves both
/// outputs untouched. Release a successful blob with
/// `castor_format_result_free`. Malformed or over-limit input returns
/// `CASTOR_FORMAT_MALFORMED`; allocation failure or a caught panic returns
/// `CASTOR_FORMAT_INTERNAL_ERROR`.
int32_t castor_format_read_archive(const uint8_t *data, size_t data_length,
                                   uint8_t **out_blob, size_t *out_length);

/// Reads a saved `CastorPet.json` payload (`document`, `imageData`,
/// `arilsArchiveData`, `qualityArchiveData`, `evasionStyle`) into one owned
/// result blob. The blob starts with magic "CFPJ", its u32 little-endian
/// version (`CASTOR_FORMAT_SAVED_PET_RESULT_VERSION`) and a u64 input length,
/// followed by the optional document (i64 version, optional imageName, f64
/// imageSize, parts with uppercase UUID string id, kind, four f64 rect
/// components, shape, two f64 anchor components, f64 zIndex), then the three
/// optional data fields (u32 presence, u64 byte length, bytes) and the
/// optional evasionStyle string (u32 presence, string). Strings are a u32
/// byte length followed by UTF-8 bytes. `flags` is a bitwise OR of the
/// `CASTOR_FORMAT_SAVED_PET_*` constants; unknown bits return
/// `CASTOR_FORMAT_INVALID_ARGUMENT`. Limits: input <= 256 MiB, result <=
/// 256 MiB, decoded base64 field <= 192 MiB, document parts <= 100000, JSON
/// nesting <= 128. Writes `*out_blob` and `*out_length` only on success and
/// returns `CASTOR_FORMAT_OK`; malformed, over-limit or rejected input
/// returns `CASTOR_FORMAT_MALFORMED`, allocation failure or a caught panic
/// returns `CASTOR_FORMAT_INTERNAL_ERROR`. Release a successful blob with
/// `castor_format_result_free`.
int32_t castor_format_read_saved_pet(const uint8_t *data, size_t data_length,
                                     uint32_t flags, uint8_t **out_blob,
                                     size_t *out_length);

/// Validates one JSON document with the unified reader used by phase 5
/// conversation, settings and install kernels (`castor_format::json`). It
/// accepts the Apple `JSONDecoder` syntax: duplicate keys keep the first
/// value, trailing commas and a leading UTF-8 BOM are accepted, strings reject
/// raw control characters and unpaired surrogates, numbers reject leading
/// zeros/NaN/infinity/overflow/underflow, trailing text and comments are
/// rejected, and container nesting is limited to 512 levels. Returns
/// `CASTOR_FORMAT_OK` on success, `CASTOR_FORMAT_MALFORMED` for malformed or
/// over-limit input (including numbers that would overflow an f64, even under
/// an unknown key), `CASTOR_FORMAT_INVALID_ARGUMENT` for null `data`, and
/// `CASTOR_FORMAT_INTERNAL_ERROR` on allocation failure or a caught panic.
int32_t castor_format_json_validate(const uint8_t *data, size_t data_length);

/// Releases a blob returned by `castor_format_read_archive` or
/// `castor_format_read_saved_pet`. `blob_length` must be the length written
/// by that call.
void castor_format_result_free(uint8_t *blob, size_t blob_length);

#ifdef __cplusplus
}
#endif

#endif
