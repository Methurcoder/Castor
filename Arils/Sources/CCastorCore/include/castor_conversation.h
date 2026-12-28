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

/* Reusable state for conversation kernels. A handle holds either a feeling
   tokenizer or one streaming sentence extractor. Every handle-based export
   uses the `castor_ffi!` handle guard, so a panic poisons the handle and
   leaves only destruction possible. */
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


/* Loads tokenizer.json once. On success writes the new handle plus the `<s>`
   and `</s>` token ids and returns OK; on error leaves all three outputs
   untouched. Malformed JSON/shape returns MALFORMED, over-limit input returns
   LIMIT, and allocation failure returns INTERNAL_ERROR. */
int32_t castor_conversation_feeling_load(const uint8_t *data, size_t data_length,
                                         CastorConversationHandle **out_handle,
                                         int32_t *out_begin_id, int32_t *out_end_id);

/* Token-id result, magic "CFTK", version 1:
   u64 count, count i32 token ids. `castor_conversation_feeling_piece_ids`
   returns the Viterbi segmentation without specials; `..._encode` wraps it
   in begin/end ids with at most `max_tokens` total ids. */
int32_t castor_conversation_feeling_piece_ids(CastorConversationHandle *handle,
                                              const uint8_t *data, size_t data_length,
                                              uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_feeling_encode(CastorConversationHandle *handle,
                                           const uint8_t *data, size_t data_length,
                                           int64_t max_tokens,
                                           uint8_t **out_blob, size_t *out_length);


/* Agent routing result, magic "CAGT", version 1: u32 needs_external (0/1). */
int32_t castor_conversation_agent_routing(const uint8_t *data, size_t data_length,
                                          uint8_t **out_blob, size_t *out_length);

/* Sentence-stream state, created with initial pending UTF-8 text (at most
   4 MiB) and freed with castor_conversation_handle_free. Append returns a
   "CSST" blob, version 1: u32 sentence_count, u32 pending_length, then for
   each sentence u32 byte_length + UTF-8 bytes, then pending_length pending
   bytes. Flush returns a "CSFL" blob, version 1: u32 present (0/1), u32
   byte_length, then the UTF-8 remainder when present. Both return
   INVALID_STATE on a feeling-tokenizer handle. */
int32_t castor_conversation_sentence_stream_create(const uint8_t *data, size_t data_length,
                                                   CastorConversationHandle **out_handle);
int32_t castor_conversation_sentence_stream_append(CastorConversationHandle *handle,
                                                   const uint8_t *data, size_t data_length,
                                                   uint8_t **out_blob, size_t *out_length);
int32_t castor_conversation_sentence_stream_flush(CastorConversationHandle *handle,
                                                  uint8_t **out_blob, size_t *out_length);

/* Model reply result, magic "CRPY", version 1:
   u32 motion_state (0 idle, 1 thinking, 2 listening, 3 surprised),
   u32 emotion (0 neutral, 1 happy, 2 sad, 3 angry, 4 surprised,
   5 thoughtful, 6 embarrassed, 7 frustrated, 8 jealous),
   u64 intensity (f64 bits), u64 speaking_rate (f64 bits),
   u32 note_present (0/1), u32 text_length, u32 note_length,
   followed by UTF-8 text bytes and note bytes. The fallback motion state is
   passed as 0..3. Inputs whose only issue is a numeric literal the shared
   reader rejects but JSONDecoder might skip return MALFORMED so Swift retries
   its own parser without counting a fallback. */
int32_t castor_conversation_reply_parse(const uint8_t *data, size_t data_length,
                                        uint32_t fallback_motion,
                                        uint8_t **out_blob, size_t *out_length);

/* AI alignment parse result, magic "CAIA", version 1: u32 outcome (0 accepted,
   1 invalidResponse, 2 wrongOperation, 3 invalidGeometry), u32 payload_length,
   then payload. Accepted payload: 16 f64 rect fields (head, eye_left,
   eye_right, mouth; each x, y, width, height in pixels), f32 layout
   confidence bits, f64 confidence bits, u32 explanation_length, UTF-8
   explanation. InvalidGeometry payload is the UTF-8 reason; other outcomes
   have an empty payload. Responses over 65,536 bytes produce invalidResponse.
   `validate` takes 16 layout doubles and returns magic "CAIV", version 1:
   u32 valid (0/1), u32 reason_length, UTF-8 reason. `request` takes the same
   16 doubles, image size, review confidence f32 bits and a packed string list
   of issue raw values, returning magic "CAIM", version 1: u32 length, then
   UTF-8 request markdown. */
int32_t castor_conversation_ai_alignment_parse(const uint8_t *data, size_t data_length,
                                               double image_width, double image_height,
                                               uint8_t **out_blob, size_t *out_length);
int32_t castor_conversation_ai_alignment_validate(const double *rects, size_t rect_count,
                                                  double image_width, double image_height,
                                                  uint8_t **out_blob, size_t *out_length);
int32_t castor_conversation_ai_alignment_request(double image_width, double image_height,
                                                 const double *rects, size_t rect_count,
                                                 uint32_t review_confidence_bits,
                                                 const uint8_t *issues_data, size_t issues_length,
                                                 uint8_t **out_blob, size_t *out_length);

/* Speech segmentation result, magic "CSEG", version 1: u32 count, then for
   each segment u32 byte_length + UTF-8 bytes. The general entry takes an
   optional target length (has_target 0/1), maximum length, and shrink_first
   flag; counts are Swift Characters. `spoken` uses 14/18 tuning,
   `neural` uses the 400-Character whole-reply rule. `neural_join` takes two
   UTF-8 strings (each at most 4 MiB) and returns magic "CSJN", version 1:
   u32 present (0/1), u32 byte_length, UTF-8 merged text. */
int32_t castor_conversation_speech_segments(const uint8_t *data, size_t data_length,
                                            uint32_t has_target, int64_t target,
                                            int64_t maximum, uint32_t shrink_first,
                                            uint8_t **out_blob, size_t *out_length);
int32_t castor_conversation_speech_spoken(const uint8_t *data, size_t data_length,
                                          uint32_t is_first,
                                          uint8_t **out_blob, size_t *out_length);
int32_t castor_conversation_speech_neural(const uint8_t *data, size_t data_length,
                                          uint8_t **out_blob, size_t *out_length);
int32_t castor_conversation_speech_neural_join(const uint8_t *first, size_t first_length,
                                               const uint8_t *second, size_t second_length,
                                               uint8_t **out_blob, size_t *out_length);

/* Reader layout: input is a packed list of segment strings (u32 count, then
   u32 byte_length + UTF-8 bytes each; at most 4 MiB). Output magic "CLAY",
   version 1: u32 line_count, u32 owner_count, line_count UTF-8 strings
   (u32 byte_length + bytes), then owner_count i32 segment indices.
   `reader_current_line` takes one CLAY blob (at most 4 MiB), segment_index as
   i64, progress as f64 bits, and writes the line index to *out_line only on
   success. */
int32_t castor_conversation_reader_layout(const uint8_t *data, size_t data_length,
                                          uint8_t **out_blob, size_t *out_length);
int32_t castor_conversation_reader_current_line(const uint8_t *data, size_t data_length,
                                                int64_t segment_index, uint64_t progress_bits,
                                                int64_t *out_line);

/* Desktop preferences result, magic "CPRF", version 1: u32 json_length, then
   UTF-8 canonical preferences JSON (explicit fields only, sorted keys). The
   `_read` entry parses one Preferences.json document; `_write` validates and
   canonicalizes preferences JSON supplied for saving. Malformed JSON, wrong
   field types or out-of-range/invalid values return MALFORMED (Swift retries
   its own decoder/validator without counting a fallback). */
int32_t castor_conversation_preferences_read(const uint8_t *data, size_t data_length,
                                             uint8_t **out_blob, size_t *out_length);
int32_t castor_conversation_preferences_write(const uint8_t *data, size_t data_length,
                                              uint8_t **out_blob, size_t *out_length);

/// Releases a blob returned by a `castor_conversation_*` kernel.
void castor_conversation_result_free(uint8_t *blob, size_t blob_length);

/// Releases a conversation handle, including a poisoned one.
void castor_conversation_handle_free(CastorConversationHandle *handle);

#ifdef __cplusplus
}
#endif

#endif
