//! C ABI scaffold for `castor-conversation`.
//!
//! Preparation exposes the shared input-length checks and the reusable
//! poisonable handle type. Module kernels and their handle create/destroy
//! entry points are added together with the kernels.

use std::sync::atomic::{AtomicBool, Ordering};

use castor_conversation::limits::{self, ConversationError};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK};

/// Reusable conversation/settings state. The poison flag is set when an FFI
/// call on this handle panics; afterwards only destruction is allowed.
pub struct CastorConversationHandle {
    poisoned: AtomicBool,
}

impl CastorConversationHandle {
    #[cfg(test)]
    pub(crate) fn new_for_test() -> Self {
        Self { poisoned: AtomicBool::new(false) }
    }
}

impl FfiHandle for CastorConversationHandle {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

pub(crate) fn status_for(error: ConversationError) -> i32 {
    match error {
        ConversationError::InvalidArgument | ConversationError::Limit(_) => CASTOR_INVALID_ARGUMENT,
        ConversationError::InvalidState => CASTOR_INVALID_STATE,
        ConversationError::Allocation => CASTOR_INTERNAL_ERROR,
    }
}

crate::castor_ffi! {
    /// Checks an ordinary conversation/settings text input length against the
    /// 4 MiB limit. Returns 0 on success and 1 (invalid argument) if over.
    fn castor_conversation_check_input(byte_length: usize) -> i32 {
        match limits::check_input_len(byte_length) {
            Ok(()) => CASTOR_OK,
            Err(error) => status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Checks a feeling-tokenizer input length against the 64 MiB limit.
    /// Returns 0 on success and 1 (invalid argument) if over.
    fn castor_conversation_check_tokenizer(byte_length: usize) -> i32 {
        match limits::check_tokenizer_len(byte_length) {
            Ok(()) => CASTOR_OK,
            Err(error) => status_for(error),
        }
    }
}
