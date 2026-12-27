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

/// Releases a blob returned by `castor_format_read_archive`. `blob_length`
/// must be the length written by that call.
void castor_format_result_free(uint8_t *blob, size_t blob_length);

#ifdef __cplusplus
}
#endif

#endif
