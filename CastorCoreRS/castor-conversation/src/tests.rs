//! Unit tests for shared conversation limits and fallible helpers.

use crate::limits::*;

#[test]
fn input_limits_accept_the_boundary_and_reject_one_more() {
    assert_eq!(MAX_INPUT_BYTES, 4 * 1024 * 1024);
    assert_eq!(MAX_TOKENIZER_BYTES, 64 * 1024 * 1024);
    assert_eq!(check_input_len(0), Ok(()));
    assert_eq!(check_input_len(MAX_INPUT_BYTES), Ok(()));
    assert_eq!(check_input_len(MAX_INPUT_BYTES + 1), Err(ConversationError::Limit("input bytes")));
    assert_eq!(check_tokenizer_len(0), Ok(()));
    assert_eq!(check_tokenizer_len(MAX_TOKENIZER_BYTES), Ok(()));
    assert_eq!(check_tokenizer_len(MAX_TOKENIZER_BYTES + 1), Err(ConversationError::Limit("tokenizer bytes")));
}

#[test]
fn checked_arithmetic_and_fallible_reserve_work() {
    assert_eq!(checked_add(2, 3), Ok(5));
    assert_eq!(checked_add(usize::MAX, 1), Err(ConversationError::InvalidArgument));
    assert_eq!(checked_mul(6, 7), Ok(42));
    assert_eq!(checked_mul(usize::MAX, 2), Err(ConversationError::InvalidArgument));
    let mut values: Vec<u8> = Vec::new();
    assert_eq!(reserve_exact(&mut values, 16), Ok(()));
    assert!(values.capacity() >= 16);
}
