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

/* Loopback HTTP transport status codes (module C, ABI 25). Transport errors
   are returned as their own statuses (never as CASTOR_INTERNAL_ERROR) so the
   Swift wrapper maps them to the existing URLError codes without counting a
   fallback. CANCELLED=6, CANNOT_CONNECT=7, TIMED_OUT=8, CONNECTION_LOST=9,
   CANNOT_PARSE=10, UNSUPPORTED=11 (https/wss or a shape Swift handles),
   EOF=12 (end of a streaming response body, next call only). */
#define CASTOR_CONVERSATION_NET_CANCELLED 6
#define CASTOR_CONVERSATION_NET_CANNOT_CONNECT 7
#define CASTOR_CONVERSATION_NET_TIMED_OUT 8
#define CASTOR_CONVERSATION_NET_CONNECTION_LOST 9
#define CASTOR_CONVERSATION_NET_CANNOT_PARSE 10
#define CASTOR_CONVERSATION_NET_UNSUPPORTED 11
#define CASTOR_CONVERSATION_NET_EOF 12

/* Scheme byte for the HTTP transport entry points: only plain http (0) is
   handled in Rust; https/wss stay with Swift URLSession. Host validation
   accepts only exact 127.0.0.1, localhost (127.0.0.1 then ::1, no DNS) and
   ::1/[::1]; the connected peer address is checked again before sending. */
#define CASTOR_CONVERSATION_NET_SCHEME_HTTP 0

/* Cancellation token for blocking transport calls. trigger() only stores an
   atomic flag; the waiting thread checks it every 100 ms read slice. Create
   before starting the call, trigger from any thread, free after the call has
   returned. */
typedef struct CastorConversationNetCancel CastorConversationNetCancel;

CastorConversationNetCancel *castor_conversation_net_cancel_create(void);
void castor_conversation_net_cancel_trigger(CastorConversationNetCancel *cancel);
void castor_conversation_net_cancel_free(CastorConversationNetCancel *cancel);

/* Headers are packed little-endian: u32 count, then for each header u32
   name_length + UTF-8 bytes, u32 value_length + UTF-8 bytes. Hop-by-hop and
   credential headers (Host, Connection, Content-Length, Transfer-Encoding,
   Accept-Encoding, Cookie, Authorization, ...) are rejected. The transport
   adds Host, Connection: close and Content-Length itself; cookies, auth and
   compression requests are never sent.

   Both entry points connect once to the loopback endpoint, send the request
   and read the response head; a 3xx response is returned as the final status
   and is never followed. `timeout_ms` is the idle (no bytes arriving)
   deadline and applies in 100 ms slices with cancellation checks.
   `max_body` bounds the response body. `out_sent` is set to 0 on entry and
   to 1 as soon as the first request byte is written (even if a later Rust
   failure or panic occurs). Encoding is UTF-8; method/path/host are exact. */
int32_t castor_conversation_http_request(
    CastorConversationNetCancel *cancel,
    const uint8_t *host, size_t host_len,
    uint16_t port, uint8_t scheme,
    const uint8_t *method, size_t method_len,
    const uint8_t *path, size_t path_len,
    const uint8_t *headers, size_t headers_len,
    const uint8_t *body, size_t body_len,
    uint32_t timeout_ms, size_t max_body,
    uint8_t *out_sent,
    uint8_t **out_blob, size_t *out_length);

/* Result blob for http_request, magic "CHTR", version 1:
   u32 status, u64 body_length, body bytes. */

/* Streaming response handle. `_open` has the same arguments as http_request
   plus `out_status` (status code) and `out_stream`. `_next` blocks until the
   next complete body line (LF/CRLF split, UTF-8 decoded per line with U+FFFD
   replacement) and returns OK with a "CHLN" blob (u32 version 1, then line
   UTF-8 bytes; an empty line is an 8-byte blob) or CASTOR_CONVERSATION_NET_EOF
   at the end of the body. Content-Length short bodies return CONNECTION_LOST;
   truncated chunked bodies end normally (EOF). Header limit 64 KiB, line
   limit 8 MiB, body limit passed as max_body. */
typedef struct CastorConversationHttpStream CastorConversationHttpStream;

int32_t castor_conversation_http_stream_open(
    CastorConversationNetCancel *cancel,
    const uint8_t *host, size_t host_len,
    uint16_t port, uint8_t scheme,
    const uint8_t *method, size_t method_len,
    const uint8_t *path, size_t path_len,
    const uint8_t *headers, size_t headers_len,
    const uint8_t *body, size_t body_len,
    uint32_t timeout_ms, size_t max_body,
    uint8_t *out_sent,
    uint16_t *out_status,
    CastorConversationHttpStream **out_stream);

int32_t castor_conversation_http_stream_next(
    CastorConversationHttpStream *stream,
    uint8_t **out_blob, size_t *out_length);
void castor_conversation_http_stream_free(CastorConversationHttpStream *stream);

/* Claude Code bridge state machine and loopback HTTP transport (module C-3,
   ABI 26). The handle holds session id, configuration key, pending approval,
   active turn id and the streaming line reader. All protocol decisions and
   request bodies are produced in Rust; Swift applies the returned actions
   (CLTO/CLNX/CLAP blobs) in order. Action encoding: u32 count, then each:
     u8 tag 0 Status(text), 1 Delta(full response buffer),
     2 Approval(approval_id, turn_id, tool_name, title, detail),
     3 ClearPendingAndNotify; every string is u32 byte length + UTF-8.
   CLTO (turn_open) version 1: u32 outcome (0 streamReady, 1 bridgeNotRunning,
   2 bridgeError, 3 malformedResponse, 4 urlerror, 5 disconnected,
   6 cancelled), u64 generation, optional payload (bridgeError/disconnected:
   u32 len + UTF-8; urlerror: i64 code), action list.
   CLNX (turn_next) version 1: u32 outcome (0 action, 1 completed,
   2 disconnected, 3 bridgeError, 4 malformedResponse, 5 urlerror,
   6 cancelled), optional payload, action list. Unreadable lines are skipped.
   CLAP (resolve_approval) version 1: u32 outcome (0 noOp, 1 success,
   2 bridgeError, 3 malformedResponse, 4 urlerror, 5 cancelled), optional
   payload, action list. The approval is sent only when approval_id and
   turn_id match the currently awaited approval; otherwise outcome is noOp.
   Host is exact 127.0.0.1/localhost/::1; the connected peer is re-checked.
   `out_sent` becomes 1 as soon as any request byte is written. Status codes
   3 (internal) or 5 (limit) are Rust failures; the Swift wrapper counts one
   fallback and retries Swift before sending or reports a dropped connection
   after sending. */
typedef struct CastorConversationClaude CastorConversationClaude;

CastorConversationClaude *castor_conversation_claude_create(void);
void castor_conversation_claude_free(CastorConversationClaude *handle);

int32_t castor_conversation_claude_turn_open(
    CastorConversationClaude *handle,
    CastorConversationNetCancel *cancel,
    const uint8_t *host, size_t host_len, uint16_t port,
    const uint8_t *base_url, size_t base_url_len,
    const uint8_t *turn_id, size_t turn_id_len,
    const uint8_t *prompt, size_t prompt_len,
    const uint8_t *workspace, size_t workspace_len,
    const uint8_t *personality, size_t personality_len,
    uint8_t *out_sent, uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_claude_turn_next(
    CastorConversationClaude *handle, uint64_t generation,
    CastorConversationNetCancel *cancel,
    uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_claude_resolve_approval(
    CastorConversationClaude *handle,
    CastorConversationNetCancel *cancel,
    const uint8_t *approval_id, size_t approval_id_len,
    const uint8_t *turn_id, size_t turn_id_len,
    uint8_t approved,
    uint8_t *out_sent, uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_claude_note_resolved(
    CastorConversationClaude *handle,
    const uint8_t *approval_id, size_t approval_id_len,
    const uint8_t *turn_id, size_t turn_id_len);

int32_t castor_conversation_claude_disconnect(
    CastorConversationClaude *handle, uint8_t *out_cleared);

/* Codex app-server state machine and loopback WebSocket transport (module
   C-4, ABI 27). The handle owns request ids (starting at 1), turn
   generations, the stale turn list (64 entries), the pending approval, the
   generated image, and the Rust WebSocket reader/writer pair. All protocol
   decisions happen in Rust; Swift applies returned actions and resumes its
   async continuations. Codex action encoding: u32 count, then each:
     u8 tag 0 Status(text), 1 Delta(full response buffer),
     2 Approval(request_id_json, u8 kind 0 command/1 fileChange/2 permissions,
       title, detail, u8 permissions_present + permissions_json when 1),
     3 ClearPendingAndNotify, 4 TurnFinished(u8 kind 0 completed/1 turnFailed,
       message); strings are u32 byte length + UTF-8.
   CDXC (connect) version 1: u32 outcome (0 ready, 1 alreadyConnected,
   2 serverNotRunning, 3 server, 4 malformedResponse, 5 cancelled),
   u64 generation, optional server message, action list.
   CDXR (receive_next) version 1: u32 outcome (0 actions, 1 response
   envelope, 2 closed, 3 cancelled, 4 stale); actions: action list;
   response: u32 len + UTF-8 JSON bytes; closed: u8 armed + u32 len + reason.
   CDXS (send_request) version 1: u32 outcome (0 sent, 1 notConnected,
   2 disconnected), optional message.
   CDXA (resolve_approval) version 1: u32 outcome (0 noOp, 1 success,
   2 notConnected, 3 disconnected, 4 cancelled), optional message, actions.
   CDXF (fail_turn_start) version 1: u32 outcome (0 noOp, 1 finished).
   CDXI (interrupt) version 1: u32 outcome (0 noOp, 1 interrupted).
   The WebSocket transport accepts one 100,000,000-byte message, reassembles
   fragments, answers pings with pongs, sends a fresh mask per frame and
   rejects bad Sec-WebSocket-Accept or selected extensions; only loopback
   hosts are accepted and the connected peer is checked again. Server
   requests other than the three approval methods get a -32601 reply. A
   malformed JSON message closes the connection. `out_sent` follows the same
   first-written-byte contract as the Claude API. */
typedef struct CastorConversationCodex CastorConversationCodex;

/* Debug/test only: shortens the WebSocket writer idle timeout in milliseconds
   (1...600000). Used by the delayed-approval regression test. */
int32_t castor_conversation_codex_set_write_timeout_ms(uint32_t timeout_ms);

CastorConversationCodex *castor_conversation_codex_create(void);
void castor_conversation_codex_free(CastorConversationCodex *handle);

int32_t castor_conversation_codex_connect(
    CastorConversationCodex *handle,
    const uint8_t *host, size_t host_len, uint16_t port,
    const uint8_t *path, size_t path_len,
    const uint8_t *key, size_t key_len,
    uint8_t *out_sent, uint8_t **out_blob, size_t *out_length);

int64_t castor_conversation_codex_next_request_id(CastorConversationCodex *handle);

int32_t castor_conversation_codex_send_request(
    CastorConversationCodex *handle, int64_t id,
    const uint8_t *method, size_t method_len,
    const uint8_t *params_json, size_t params_json_len,
    uint8_t *out_sent, uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_codex_receive_next(
    CastorConversationCodex *handle, uint64_t generation,
    uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_codex_resolve_approval(
    CastorConversationCodex *handle,
    const uint8_t *request_id_json, size_t request_id_json_len,
    uint8_t approved,
    uint8_t *out_sent, uint8_t **out_blob, size_t *out_length);

int64_t castor_conversation_codex_begin_turn(
    CastorConversationCodex *handle, uint8_t requires_image_generation);

int32_t castor_conversation_codex_arm_turn(
    CastorConversationCodex *handle, int64_t generation, uint8_t *out_armed);

int32_t castor_conversation_codex_activate_turn(
    CastorConversationCodex *handle, int64_t generation,
    uint8_t has_turn_id, const uint8_t *turn_id, size_t turn_id_len,
    const uint8_t *thread_id, size_t thread_id_len);

int32_t castor_conversation_codex_fail_turn_start(
    CastorConversationCodex *handle, int64_t generation,
    uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_codex_interrupt(
    CastorConversationCodex *handle, int64_t generation,
    const uint8_t *thread_id, size_t thread_id_len,
    uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_codex_generated_image(
    CastorConversationCodex *handle,
    uint8_t **out_blob, size_t *out_length);

int32_t castor_conversation_codex_close(
    CastorConversationCodex *handle, uint8_t *out_armed);

void castor_conversation_codex_cancel(CastorConversationCodex *handle);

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
