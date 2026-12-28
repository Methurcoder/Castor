//! C ABI for `castor-conversation` (phase 5 text, voice and settings kernels).
//!
//! Text inputs are UTF-8 pointer + length pairs (at most 4 MiB; the feeling
//! tokenizer document is at most 64 MiB). Results are owned Rust buffers
//! written to `*out_blob` / `*out_length` on success and released with
//! `castor_conversation_result_free`; failures leave both outputs untouched.

use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_conversation::agent_routing::prompt_needs_external_agent;
use castor_conversation::desktop_preferences::{read_preferences, write_preferences};
use castor_conversation::feeling::FeelingTokenizer;
use castor_conversation::limits::{self, ConversationError};
use castor_conversation::model_names::parameter_scale_text;
use castor_conversation::reply_parse::{parse_reply, OllamaReply};
use castor_conversation::sentence_stream::SentenceStream;
use castor_conversation::wave::decode_wave;

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_INVALID_STATE, CASTOR_OK};

/// Malformed input (corrupt WAV, invalid tokenizer JSON, invalid UTF-8).
pub const CASTOR_CONVERSATION_MALFORMED: i32 = 4;
/// An input or allocation limit was exceeded (4 MiB text, 64 MiB tokenizer).
pub const CASTOR_CONVERSATION_LIMIT: i32 = 5;

const WAVE_RESULT_VERSION: u32 = 1;
const MODEL_SCALE_RESULT_VERSION: u32 = 1;
const TOKEN_RESULT_VERSION: u32 = 1;
const ROUTING_RESULT_VERSION: u32 = 1;
const PREFERENCES_RESULT_VERSION: u32 = 1;
const REPLY_RESULT_VERSION: u32 = 1;
const SENTENCE_STREAM_RESULT_VERSION: u32 = 1;

/// Reusable conversation/settings state. The poison flag is set when an FFI
/// call on this handle panics; afterwards only destruction is allowed.
pub struct CastorConversationHandle {
    poisoned: AtomicBool,
    pub(crate) tokenizer: Option<FeelingTokenizer>,
    pub(crate) sentence_stream: Option<SentenceStream>,
}

impl CastorConversationHandle {
    #[cfg(test)]
    pub(crate) fn new_for_test() -> Self {
        Self { poisoned: AtomicBool::new(false), tokenizer: None, sentence_stream: None }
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

/// Status mapping for the earlier length-check entry points (kept stable).
pub(crate) fn status_for(error: ConversationError) -> i32 {
    match error {
        ConversationError::InvalidArgument
        | ConversationError::Malformed(_)
        | ConversationError::Limit(_) => CASTOR_INVALID_ARGUMENT,
        ConversationError::InvalidState => CASTOR_INVALID_STATE,
        ConversationError::Allocation => CASTOR_INTERNAL_ERROR,
    }
}

/// Status mapping for module kernels: malformed input and limits are
/// distinguishable so the Swift wrapper counts fallback only for internal
/// failure / limit, not for corrupt input Swift also rejects.
pub(crate) fn kernel_status_for(error: ConversationError) -> i32 {
    match error {
        ConversationError::InvalidArgument => CASTOR_INVALID_ARGUMENT,
        ConversationError::InvalidState => CASTOR_INVALID_STATE,
        ConversationError::Allocation => CASTOR_INTERNAL_ERROR,
        ConversationError::Malformed(_) => CASTOR_CONVERSATION_MALFORMED,
        ConversationError::Limit(_) => CASTOR_CONVERSATION_LIMIT,
    }
}

fn write_blob(bytes: Vec<u8>, out_blob: *mut *mut u8, out_length: *mut usize) -> i32 {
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

fn allocate_blob(length: usize) -> Result<Vec<u8>, ConversationError> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| ConversationError::Allocation)?;
    Ok(bytes)
}

fn wave_blob(decoded: castor_conversation::wave::WavePcm) -> Result<Vec<u8>, ConversationError> {
    let sample_bytes = decoded
        .samples
        .len()
        .checked_mul(2)
        .ok_or(ConversationError::InvalidArgument)?;
    let length = 24usize
        .checked_add(sample_bytes)
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(length)?;
    bytes.extend_from_slice(b"CWAV");
    bytes.extend_from_slice(&WAVE_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&decoded.channels.to_le_bytes());
    bytes.extend_from_slice(&decoded.sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(decoded.samples.len() as u64).to_le_bytes());
    for sample in decoded.samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(bytes)
}


fn model_scale_blob(scale: Option<castor_conversation::model_names::ModelScale>) -> Result<Vec<u8>, ConversationError> {
    match scale {
        Some(scale) => {
            let label_length = u32::try_from(scale.label.len()).map_err(|_| ConversationError::Limit("label bytes"))?;
            let length = 24usize
                .checked_add(scale.label.len())
                .ok_or(ConversationError::InvalidArgument)?;
            let mut bytes = allocate_blob(length)?;
            bytes.extend_from_slice(b"CMDL");
            bytes.extend_from_slice(&MODEL_SCALE_RESULT_VERSION.to_le_bytes());
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&scale.billions.to_bits().to_le_bytes());
            bytes.extend_from_slice(&label_length.to_le_bytes());
            bytes.extend_from_slice(scale.label.as_bytes());
            Ok(bytes)
        }
        None => {
            let mut bytes = allocate_blob(24)?;
            bytes.extend_from_slice(b"CMDL");
            bytes.extend_from_slice(&MODEL_SCALE_RESULT_VERSION.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&0u64.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
            Ok(bytes)
        }
    }
}

fn utf8_input<'a>(data: *const u8, length: usize) -> Result<&'a str, ConversationError> {
    if data.is_null() {
        return Err(ConversationError::InvalidArgument);
    }
    limits::check_input_len(length)?;
    let input = unsafe { slice::from_raw_parts(data, length) };
    core::str::from_utf8(input).map_err(|_| ConversationError::Malformed("utf-8"))
}


fn token_ids_blob(ids: Vec<i32>) -> Result<Vec<u8>, ConversationError> {
    let payload = ids
        .len()
        .checked_mul(4)
        .ok_or(ConversationError::InvalidArgument)?;
    let length = 16usize
        .checked_add(payload)
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(length)?;
    bytes.extend_from_slice(b"CFTK");
    bytes.extend_from_slice(&TOKEN_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&(ids.len() as u64).to_le_bytes());
    for id in ids {
        bytes.extend_from_slice(&id.to_le_bytes());
    }
    Ok(bytes)
}


fn routing_blob(needs_external: bool) -> Result<Vec<u8>, ConversationError> {
    let mut bytes = allocate_blob(12)?;
    bytes.extend_from_slice(b"CAGT");
    bytes.extend_from_slice(&ROUTING_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&(if needs_external { 1u32 } else { 0u32 }).to_le_bytes());
    Ok(bytes)
}

fn preferences_blob(json: &str) -> Result<Vec<u8>, ConversationError> {
    let length = u32::try_from(json.len()).map_err(|_| ConversationError::Limit("preferences"))?;
    let total = 12usize
        .checked_add(json.len())
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CPRF");
    bytes.extend_from_slice(&PREFERENCES_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(json.as_bytes());
    Ok(bytes)
}

fn reply_blob(reply: &OllamaReply) -> Result<Vec<u8>, ConversationError> {
    let text_length = u32::try_from(reply.text.len()).map_err(|_| ConversationError::Limit("reply text"))?;
    let note = reply.speech.performance_note.as_deref().unwrap_or("");
    let note_present = reply.speech.performance_note.is_some();
    let note_length = u32::try_from(note.len()).map_err(|_| ConversationError::Limit("reply note"))?;
    let text_bytes = usize::try_from(text_length).map_err(|_| ConversationError::Limit("reply text"))?;
    let note_bytes = usize::try_from(note_length).map_err(|_| ConversationError::Limit("reply note"))?;
    let total = 44usize
        .checked_add(text_bytes)
        .and_then(|value| value.checked_add(note_bytes))
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CRPY");
    bytes.extend_from_slice(&REPLY_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&reply.motion_state.to_le_bytes());
    bytes.extend_from_slice(&reply.speech.emotion.to_le_bytes());
    bytes.extend_from_slice(&reply.speech.intensity.to_bits().to_le_bytes());
    bytes.extend_from_slice(&reply.speech.speaking_rate.to_bits().to_le_bytes());
    bytes.extend_from_slice(&(if note_present { 1u32 } else { 0u32 }).to_le_bytes());
    bytes.extend_from_slice(&text_length.to_le_bytes());
    bytes.extend_from_slice(&note_length.to_le_bytes());
    bytes.extend_from_slice(reply.text.as_bytes());
    bytes.extend_from_slice(note.as_bytes());
    Ok(bytes)
}

fn sentence_append_blob(
    sentences: &[String],
    pending: &str,
) -> Result<Vec<u8>, ConversationError> {
    let count = u32::try_from(sentences.len()).map_err(|_| ConversationError::Limit("sentences"))?;
    let pending_length = u32::try_from(pending.len()).map_err(|_| ConversationError::Limit("pending"))?;
    let mut payload = 16usize;
    for sentence in sentences {
        let _ = u32::try_from(sentence.len()).map_err(|_| ConversationError::Limit("sentence"))?;
        payload = payload
            .checked_add(4)
            .and_then(|value| value.checked_add(sentence.len()))
            .ok_or(ConversationError::InvalidArgument)?;
    }
    let total = payload
        .checked_add(pending.len())
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CSST");
    bytes.extend_from_slice(&SENTENCE_STREAM_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&pending_length.to_le_bytes());
    for sentence in sentences {
        let len = u32::try_from(sentence.len()).map_err(|_| ConversationError::Limit("sentence"))?;
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes.extend_from_slice(sentence.as_bytes());
    }
    bytes.extend_from_slice(pending.as_bytes());
    Ok(bytes)
}

fn sentence_flush_blob(remainder: Option<&str>) -> Result<Vec<u8>, ConversationError> {
    let (present, text) = match remainder {
        Some(text) => (1u32, text),
        None => (0u32, ""),
    };
    let length = u32::try_from(text.len()).map_err(|_| ConversationError::Limit("remainder"))?;
    let total = 16usize
        .checked_add(text.len())
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CSFL");
    bytes.extend_from_slice(&SENTENCE_STREAM_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&present.to_le_bytes());
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(text.as_bytes());
    Ok(bytes)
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

crate::castor_ffi! {
    /// Decodes one WAV buffer (at most 4 MiB) into a `CWAV` result blob.
    fn castor_conversation_wave_decode(
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if data.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_input_len(data_length) {
            return kernel_status_for(error);
        }
        let input = slice::from_raw_parts(data, data_length);
        let blob = match decode_wave(input).and_then(wave_blob) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}


crate::castor_ffi! {
    /// Parses the first model parameter scale in one UTF-8 text (at most
    /// 4 MiB) into a `CMDL` result blob (found flag, f64 bits, label).
    fn castor_conversation_model_scale(
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let text = match utf8_input(data, data_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        let blob = match parameter_scale_text(text).and_then(model_scale_blob) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}


crate::castor_ffi! {
    /// Loads one `tokenizer.json` document (at most 64 MiB) into a new
    /// conversation handle and reports the `<s>` and `</s>` token ids.
    fn castor_conversation_feeling_load(
        data: *const u8,
        data_length: usize,
        out_handle: *mut *mut CastorConversationHandle,
        out_begin_id: *mut i32,
        out_end_id: *mut i32,
    ) -> i32 {
        if data.is_null() || out_handle.is_null() || out_begin_id.is_null() || out_end_id.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_tokenizer_len(data_length) {
            return kernel_status_for(error);
        }
        let input = slice::from_raw_parts(data, data_length);
        match FeelingTokenizer::load(input) {
            Ok(tokenizer) => {
                let begin_id = tokenizer.begin_id;
                let end_id = tokenizer.end_id;
                let boxed = Box::new(CastorConversationHandle {
                    poisoned: AtomicBool::new(false),
                    tokenizer: Some(tokenizer),
                    sentence_stream: None,
                });
                *out_handle = Box::into_raw(boxed);
                *out_begin_id = begin_id;
                *out_end_id = end_id;
                CASTOR_OK
            }
            Err(error) => kernel_status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Segments UTF-8 text (at most 4 MiB) into `CFTK` token ids using the
    /// loaded feeling tokenizer handle.
    fn castor_conversation_feeling_piece_ids(
        handle: *mut CastorConversationHandle,
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || data.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_input_len(data_length) {
            return kernel_status_for(error);
        }
        let tokenizer = match unsafe { &*handle }.tokenizer.as_ref() {
            Some(tokenizer) => tokenizer,
            None => return CASTOR_INVALID_STATE,
        };
        let input = slice::from_raw_parts(data, data_length);
        let text = match core::str::from_utf8(input) {
            Ok(text) => text,
            Err(_) => return CASTOR_CONVERSATION_MALFORMED,
        };
        let blob = match tokenizer.piece_ids(text).and_then(token_ids_blob) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Encodes UTF-8 text (at most 4 MiB) wrapped in `<s> … </s>`, at most
    /// `max_tokens` long, into a `CFTK` token-id result blob.
    fn castor_conversation_feeling_encode(
        handle: *mut CastorConversationHandle,
        data: *const u8,
        data_length: usize,
        max_tokens: i64,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || data.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_input_len(data_length) {
            return kernel_status_for(error);
        }
        let tokenizer = match unsafe { &*handle }.tokenizer.as_ref() {
            Some(tokenizer) => tokenizer,
            None => return CASTOR_INVALID_STATE,
        };
        let input = slice::from_raw_parts(data, data_length);
        let text = match core::str::from_utf8(input) {
            Ok(text) => text,
            Err(_) => return CASTOR_CONVERSATION_MALFORMED,
        };
        let blob = match tokenizer.encode(text, max_tokens).and_then(token_ids_blob) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}


crate::castor_ffi! {
    /// Evaluates the external-agent routing predicate for one UTF-8 prompt
    /// (at most 4 MiB) into a `CAGT` result blob with a flag.
    fn castor_conversation_agent_routing(
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let text = match utf8_input(data, data_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        let blob = match prompt_needs_external_agent(text).and_then(routing_blob) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Parses one model reply (UTF-8, at most 4 MiB) with the given fallback
    /// motion state (0..3) into a `CRPY` result blob.
    fn castor_conversation_reply_parse(
        data: *const u8,
        data_length: usize,
        fallback_motion: u32,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if fallback_motion > 3 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let text = match utf8_input(data, data_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        let blob = match parse_reply(text, fallback_motion).and_then(|reply| reply_blob(&reply)) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Reads, validates and canonicalizes one desktop preferences document
    /// (at most 4 MiB) into a `CPRF` JSON result blob.
    fn castor_conversation_preferences_read(
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if data.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_input_len(data_length) {
            return kernel_status_for(error);
        }
        let input = slice::from_raw_parts(data, data_length);
        let blob = match read_preferences(input).and_then(|json| preferences_blob(&json)) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Validates and canonicalizes preferences supplied for saving (at most
    /// 4 MiB) into a `CPRF` JSON result blob.
    fn castor_conversation_preferences_write(
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if data.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_input_len(data_length) {
            return kernel_status_for(error);
        }
        let input = slice::from_raw_parts(data, data_length);
        let blob = match write_preferences(input).and_then(|json| preferences_blob(&json)) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Creates a conversation handle holding one sentence-stream state
    /// initialized with optional pending text (at most 4 MiB).
    fn castor_conversation_sentence_stream_create(
        data: *const u8,
        data_length: usize,
        out_handle: *mut *mut CastorConversationHandle,
    ) -> i32 {
        if data.is_null() || out_handle.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let initial = match utf8_input(data, data_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        match SentenceStream::new(initial) {
            Ok(stream) => {
                let boxed = Box::new(CastorConversationHandle {
                    poisoned: AtomicBool::new(false),
                    tokenizer: None,
                    sentence_stream: Some(stream),
                });
                unsafe { *out_handle = Box::into_raw(boxed) };
                CASTOR_OK
            }
            Err(error) => kernel_status_for(error),
        }
    }
}

crate::castor_ffi! {
    /// Appends one streamed UTF-8 delta (at most 4 MiB) to a sentence-stream
    /// handle and returns a `CSST` blob with emitted sentences and the new
    /// pending text.
    fn castor_conversation_sentence_stream_append(
        handle: *mut CastorConversationHandle,
        data: *const u8,
        data_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || data.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let delta = match utf8_input(data, data_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        let stream = match unsafe { &mut *handle }.sentence_stream.as_mut() {
            Some(stream) => stream,
            None => return CASTOR_INVALID_STATE,
        };
        let blob = match stream.append(delta).and_then(|sentences| {
            sentence_append_blob(&sentences, stream.pending())
        }) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Flushes the trailing incomplete text of a sentence-stream handle into a
    /// `CSFL` blob (present flag, length, UTF-8 remainder).
    fn castor_conversation_sentence_stream_flush(
        handle: *mut CastorConversationHandle,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) handle(handle) -> i32 {
        if handle.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let stream = match unsafe { &mut *handle }.sentence_stream.as_mut() {
            Some(stream) => stream,
            None => return CASTOR_INVALID_STATE,
        };
        let blob = match stream.flush().and_then(|remainder| sentence_flush_blob(remainder.as_deref())) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Releases a result blob returned by a `castor_conversation_*` kernel.
    /// `blob_length` must be the length written by that call.
    fn castor_conversation_result_free(blob: *mut u8, blob_length: usize) -> () {
        if blob.is_null() || blob_length == 0 {
            return;
        }
        let slice = ptr::slice_from_raw_parts_mut(blob, blob_length);
        drop(Box::from_raw(slice));
    }
}

crate::castor_ffi! {
    /// Releases a conversation handle created by
    /// `castor_conversation_feeling_load`, even when poisoned.
    fn castor_conversation_handle_free(handle: *mut CastorConversationHandle) -> () {
        if handle.is_null() {
            return;
        }
        drop(Box::from_raw(handle));
    }
}
