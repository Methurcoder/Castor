//! Shared FFI helpers for the phase 5 agent bridges (C-3 `claudeBridge` and
//! C-4 `codexServer`): pointer/length checks, the live `out_sent` observer,
//! and the little-endian result blob builder.

use std::slice;

use castor_conversation::agent::AgentError;
use castor_conversation::net::SentObserver;

use crate::conversation::CASTOR_CONVERSATION_LIMIT;
use crate::{CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

pub(crate) const RESULT_VERSION: u32 = 1;

pub(crate) fn agent_status(error: AgentError) -> i32 {
    match error {
        AgentError::InvalidArgument(_) => CASTOR_INVALID_ARGUMENT,
        AgentError::Limit(_) => CASTOR_CONVERSATION_LIMIT,
        AgentError::Allocation | AgentError::State => CASTOR_INTERNAL_ERROR,
    }
}

/// Writes to the caller's `out_sent` byte as soon as a request byte reaches
/// the socket, so a later failure or panic still leaves it set.
pub(crate) struct RawSent(pub(crate) *mut u8);

impl SentObserver for RawSent {
    fn mark_sent(&mut self) {
        // SAFETY: the C caller provided a valid one-byte pointer for this call.
        unsafe {
            *self.0 = 1;
        }
    }

    fn was_sent(&self) -> bool {
        // SAFETY: same as mark_sent.
        unsafe { *self.0 != 0 }
    }
}

pub(crate) unsafe fn input_bytes<'a>(
    data: *const u8,
    length: usize,
    max: usize,
) -> Result<&'a [u8], i32> {
    if length > max {
        return Err(CASTOR_CONVERSATION_LIMIT);
    }
    if length == 0 {
        return Ok(&[]);
    }
    if data.is_null() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(slice::from_raw_parts(data, length))
}

pub(crate) unsafe fn input_text<'a>(
    data: *const u8,
    length: usize,
    max: usize,
) -> Result<&'a str, i32> {
    let bytes = input_bytes(data, length, max)?;
    core::str::from_utf8(bytes).map_err(|_| CASTOR_INVALID_ARGUMENT)
}

pub(crate) struct Blob {
    pub(crate) bytes: Vec<u8>,
}

impl Blob {
    pub(crate) fn new(magic: &[u8; 4]) -> Result<Self, AgentError> {
        let mut bytes = Vec::new();
        bytes.try_reserve(64).map_err(|_| AgentError::Allocation)?;
        bytes.extend_from_slice(magic);
        let mut blob = Self { bytes };
        blob.u32(RESULT_VERSION)?;
        Ok(blob)
    }

    fn reserve(&mut self, additional: usize) -> Result<(), AgentError> {
        self.bytes
            .try_reserve(additional)
            .map_err(|_| AgentError::Allocation)
    }

    pub(crate) fn u8(&mut self, value: u8) -> Result<(), AgentError> {
        self.reserve(1)?;
        self.bytes.push(value);
        Ok(())
    }

    pub(crate) fn u32(&mut self, value: u32) -> Result<(), AgentError> {
        self.reserve(4)?;
        self.bytes.extend_from_slice(&value.to_le_bytes());
        Ok(())
    }

    pub(crate) fn u64(&mut self, value: u64) -> Result<(), AgentError> {
        self.reserve(8)?;
        self.bytes.extend_from_slice(&value.to_le_bytes());
        Ok(())
    }

    pub(crate) fn i64(&mut self, value: i64) -> Result<(), AgentError> {
        self.reserve(8)?;
        self.bytes.extend_from_slice(&value.to_le_bytes());
        Ok(())
    }

    pub(crate) fn raw(&mut self, bytes: &[u8]) -> Result<(), AgentError> {
        self.reserve(bytes.len())?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    pub(crate) fn text(&mut self, text: &str) -> Result<(), AgentError> {
        let length = u32::try_from(text.len()).map_err(|_| AgentError::Limit("blob string"))?;
        self.u32(length)?;
        self.raw(text.as_bytes())
    }
}

pub(crate) fn push_u32(value: usize) -> Result<u32, AgentError> {
    u32::try_from(value).map_err(|_| AgentError::Limit("blob count"))
}

pub(crate) fn write_blob(bytes: Vec<u8>, out_blob: *mut *mut u8, out_length: *mut usize) -> i32 {
    if bytes.is_empty() {
        return CASTOR_INTERNAL_ERROR;
    }
    let boxed = bytes.into_boxed_slice();
    let length = boxed.len();
    let pointer = Box::into_raw(boxed) as *mut u8;
    unsafe {
        *out_blob = pointer;
        *out_length = length;
    }
    CASTOR_OK
}
