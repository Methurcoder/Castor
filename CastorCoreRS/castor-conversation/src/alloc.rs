//! Fallible allocation helpers for conversation kernels.
//!
//! Every kernel builds its output with these helpers so an allocation failure
//! returns `ConversationError::Allocation` (the Swift side falls back to its
//! own implementation) instead of aborting the process.

use crate::limits::ConversationError;

pub(crate) fn reserve<T>(values: &mut Vec<T>, additional: usize) -> Result<(), ConversationError> {
    values
        .try_reserve(additional)
        .map_err(|_| ConversationError::Allocation)
}

pub(crate) fn reserve_exact<T>(values: &mut Vec<T>, additional: usize) -> Result<(), ConversationError> {
    values
        .try_reserve_exact(additional)
        .map_err(|_| ConversationError::Allocation)
}

pub(crate) fn push<T>(values: &mut Vec<T>, value: T) -> Result<(), ConversationError> {
    reserve(values, 1)?;
    values.push(value);
    Ok(())
}

pub(crate) fn reserve_string(text: &mut String, additional: usize) -> Result<(), ConversationError> {
    text.try_reserve(additional)
        .map_err(|_| ConversationError::Allocation)
}

pub(crate) fn push_char(text: &mut String, value: char) -> Result<(), ConversationError> {
    reserve_string(text, value.len_utf8())?;
    text.push(value);
    Ok(())
}

pub(crate) fn push_str(text: &mut String, value: &str) -> Result<(), ConversationError> {
    reserve_string(text, value.len())?;
    text.push_str(value);
    Ok(())
}
