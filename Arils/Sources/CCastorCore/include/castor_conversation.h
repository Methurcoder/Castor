#ifndef CASTOR_CONVERSATION_H
#define CASTOR_CONVERSATION_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Shared size limits for conversation, settings and local agent kernels.
   Ordinary text input (one preference file, reply, prompt or exported
   document) is at most 4 MiB; tokenizer.json is at most 64 MiB. */
#define CASTOR_CONVERSATION_MAX_INPUT_BYTES (4u * 1024u * 1024u)
#define CASTOR_CONVERSATION_MAX_TOKENIZER_BYTES (64u * 1024u * 1024u)

/* Status codes. OK is 0. MALFORMED means the input content is invalid (the
   Swift wrapper retries its own decoder and throws the same error without
   counting a Rust fallback when that decoder also rejects it); LIMIT means a
   size limit was exceeded (the Swift wrapper records one fallback). */
enum {
    CASTOR_CONVERSATION_OK = 0,
    CASTOR_CONVERSATION_INVALID_ARGUMENT = 1,
    CASTOR_CONVERSATION_INVALID_STATE = 2,
    CASTOR_CONVERSATION_INTERNAL_ERROR = 3,
    CASTOR_CONVERSATION_MALFORMED = 4,
    CASTOR_CONVERSATION_LIMIT = 5
};

/* Reusable state for conversation kernels. The feeling tokenizer is loaded
   once into one handle. Every handle-based export uses the `castor_ffi!`
   handle guard, so a panic poisons the handle and leaves only destruction
   possible. */
typedef struct CastorConversationHandle CastorConversationHandle;

/// Checks an ordinary text input length against the 4 MiB limit. Returns 0
/// on success and 1 (invalid argument) when over the limit.
int32_t castor_conversation_check_input(size_t byte_length);

/// Checks a tokenizer.json input length against the 64 MiB limit. Returns 0
/// on success and 1 (invalid argument) when over the limit.
int32_t castor_conversation_check_tokenizer(size_t byte_length);

/* Result blobs are owned by Rust. Each starts with a 4-byte magic, then a
   u32 little-endian version (1). All integers and floats are little-endian.
   Release a successful blob with `castor_conversation_result_free` passing
   the exact length written by the call. */

/* Wave decode result, magic "CWAV", version 1:
   u32 channels, u32 sample_rate, u64 sample_count, sample_count i16 samples. */
int32_t castor_conversation_wave_decode(const uint8_t *data, size_t data_length,
                                        uint8_t **out_blob, size_t *out_length);


/* Model parameter-scale result, magic "CMDL", version 1:
   u32 found (0/1), u64 billions (f64 bits), u32 label_length, UTF-8 label
   bytes (the original matched number plus uppercased unit, e.g. "7B"). */
int32_t castor_conversation_model_scale(const uint8_t *data, size_t data_length,
                                        uint8_t **out_blob, size_t *out_length);

/// Releases a blob returned by a `castor_conversation_*` kernel.
void castor_conversation_result_free(uint8_t *blob, size_t blob_length);

#ifdef __cplusplus
}
#endif

#endif
