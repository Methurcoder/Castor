//! Shared size limits for the conversation and settings kernels.
//!
//! The limits are checked before reading or allocating. Language-tokenizer
//! input is allowed up to 64 MiB; every other text input is limited to 4 MiB.

/// Largest ordinary text input (4 MiB), including one preference file, one
/// model reply or one agent prompt passed across the C ABI.
pub const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// Largest `tokenizer.json` accepted by the feeling tokenizer (64 MiB).
pub const MAX_TOKENIZER_BYTES: usize = 64 * 1024 * 1024;

/// Failure from a limit check or fallible allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationError {
    InvalidArgument,
    InvalidState,
    /// The input is not valid for the kernel (for example a corrupt WAV or
    /// tokenizer document). The Swift side retries its own decoder without
    /// counting a Rust fallback when it rejects the same input.
    Malformed(&'static str),
    Limit(&'static str),
    Allocation,
}

/// Checks one ordinary UTF-8 text input against `MAX_INPUT_BYTES`.
pub fn check_input_len(length: usize) -> Result<(), ConversationError> {
    if length > MAX_INPUT_BYTES {
        Err(ConversationError::Limit("input bytes"))
    } else {
        Ok(())
    }
}

/// Checks one `tokenizer.json` input against `MAX_TOKENIZER_BYTES`.
pub fn check_tokenizer_len(length: usize) -> Result<(), ConversationError> {
    if length > MAX_TOKENIZER_BYTES {
        Err(ConversationError::Limit("tokenizer bytes"))
    } else {
        Ok(())
    }
}

/// Checked addition for lengths and offsets.
pub fn checked_add(a: usize, b: usize) -> Result<usize, ConversationError> {
    a.checked_add(b).ok_or(ConversationError::InvalidArgument)
}

/// Checked multiplication for lengths and offsets.
pub fn checked_mul(a: usize, b: usize) -> Result<usize, ConversationError> {
    a.checked_mul(b).ok_or(ConversationError::InvalidArgument)
}

/// Fallible `try_reserve_exact` for variable-length buffers.
pub fn reserve_exact<T>(values: &mut Vec<T>, additional: usize) -> Result<(), ConversationError> {
    values
        .try_reserve_exact(additional)
        .map_err(|_| ConversationError::Allocation)
}
