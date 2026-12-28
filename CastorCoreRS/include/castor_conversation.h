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

/* Reusable state for conversation kernels. The preparation step only
   reserves the opaque handle; create/destroy and module entry points are
   added together with the kernels. Every handle-based export uses the
   `castor_ffi!` handle guard, so a panic poisons the handle and leaves only
   destruction possible. */
typedef struct CastorConversationHandle CastorConversationHandle;

/// Checks an ordinary text input length against the 4 MiB limit. Returns 0
/// on success and 1 (invalid argument) when over the limit.
int32_t castor_conversation_check_input(size_t byte_length);

/// Checks a tokenizer.json input length against the 64 MiB limit. Returns 0
/// on success and 1 (invalid argument) when over the limit.
int32_t castor_conversation_check_tokenizer(size_t byte_length);

#ifdef __cplusplus
}
#endif

#endif
