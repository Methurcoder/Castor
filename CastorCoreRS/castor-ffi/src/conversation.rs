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
use castor_conversation::ai_alignment::{
    parse_alignment, request_markdown, validate_layout, AlignmentOutcome, PixelLayout, Rect,
};
use castor_conversation::desktop_preferences::{read_preferences, write_preferences};
use castor_conversation::feeling::FeelingTokenizer;
use castor_conversation::limits::{self, ConversationError};
use castor_conversation::model_names::parameter_scale_text;
use castor_conversation::reply_parse::{parse_reply, OllamaReply};
use castor_conversation::sentence_stream::SentenceStream;
use castor_conversation::speech_segments::{
    neural_join, neural_reply_segments, reader_current_line, reader_layout, segments_from,
    spoken_reply_segments, ReaderLayout,
};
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
const SPEECH_SEGMENTS_RESULT_VERSION: u32 = 1;
const NEURAL_JOIN_RESULT_VERSION: u32 = 1;
const READER_LAYOUT_RESULT_VERSION: u32 = 1;
const ALIGNMENT_RESULT_VERSION: u32 = 1;
const ALIGNMENT_VALIDATE_RESULT_VERSION: u32 = 1;
const ALIGNMENT_REQUEST_RESULT_VERSION: u32 = 1;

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

fn speech_segments_blob(segments: &[String]) -> Result<Vec<u8>, ConversationError> {
    let count = u32::try_from(segments.len()).map_err(|_| ConversationError::Limit("segments"))?;
    let mut total = 12usize;
    for segment in segments {
        let _ = u32::try_from(segment.len()).map_err(|_| ConversationError::Limit("segment"))?;
        total = total
            .checked_add(4)
            .and_then(|value| value.checked_add(segment.len()))
            .ok_or(ConversationError::InvalidArgument)?;
    }
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CSEG");
    bytes.extend_from_slice(&SPEECH_SEGMENTS_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    for segment in segments {
        let len = u32::try_from(segment.len()).map_err(|_| ConversationError::Limit("segment"))?;
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes.extend_from_slice(segment.as_bytes());
    }
    Ok(bytes)
}

fn neural_join_blob(joined: Option<&str>) -> Result<Vec<u8>, ConversationError> {
    let (present, text) = match joined {
        Some(text) => (1u32, text),
        None => (0u32, ""),
    };
    let len = u32::try_from(text.len()).map_err(|_| ConversationError::Limit("join"))?;
    let total = 16usize
        .checked_add(text.len())
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CSJN");
    bytes.extend_from_slice(&NEURAL_JOIN_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&present.to_le_bytes());
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(text.as_bytes());
    Ok(bytes)
}

fn layout_blob(layout: &ReaderLayout) -> Result<Vec<u8>, ConversationError> {
    let line_count = u32::try_from(layout.lines.len()).map_err(|_| ConversationError::Limit("lines"))?;
    let owner_count =
        u32::try_from(layout.segment_of_line.len()).map_err(|_| ConversationError::Limit("owners"))?;
    let mut total = 16usize;
    for line in &layout.lines {
        let _ = u32::try_from(line.len()).map_err(|_| ConversationError::Limit("line"))?;
        total = total
            .checked_add(4)
            .and_then(|value| value.checked_add(line.len()))
            .ok_or(ConversationError::InvalidArgument)?;
    }
    let owner_bytes = layout
        .segment_of_line
        .len()
        .checked_mul(4)
        .ok_or(ConversationError::InvalidArgument)?;
    total = total
        .checked_add(owner_bytes)
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CLAY");
    bytes.extend_from_slice(&READER_LAYOUT_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&line_count.to_le_bytes());
    bytes.extend_from_slice(&owner_count.to_le_bytes());
    for line in &layout.lines {
        let len = u32::try_from(line.len()).map_err(|_| ConversationError::Limit("line"))?;
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes.extend_from_slice(line.as_bytes());
    }
    for &owner in &layout.segment_of_line {
        let owner32 = i32::try_from(owner).map_err(|_| ConversationError::Limit("owner"))?;
        bytes.extend_from_slice(&owner32.to_le_bytes());
    }
    Ok(bytes)
}

fn parse_packed_strings(data: &[u8]) -> Result<Vec<String>, ConversationError> {
    let bad = || ConversationError::Malformed("speech segments");
    if data.len() < 4 {
        return Err(bad());
    }
    let count = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let mut offset = 4usize;
    if count > data.len().saturating_sub(4) / 4 {
        return Err(bad());
    }
    let mut values: Vec<String> = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| ConversationError::Allocation)?;
    for _ in 0..count {
        if offset + 4 > data.len() {
            return Err(bad());
        }
        let len = u32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]) as usize;
        offset += 4;
        let end = offset.checked_add(len).ok_or_else(bad)?;
        if end > data.len() {
            return Err(bad());
        }
        let text = core::str::from_utf8(&data[offset..end]).map_err(|_| bad())?;
        let mut owned = String::new();
        owned
            .try_reserve_exact(text.len())
            .map_err(|_| ConversationError::Allocation)?;
        owned.push_str(text);
        values
            .try_reserve(1)
            .map_err(|_| ConversationError::Allocation)?;
        values.push(owned);
        offset = end;
    }
    if offset != data.len() {
        return Err(bad());
    }
    Ok(values)
}

fn parse_layout_blob(data: &[u8]) -> Result<ReaderLayout, ConversationError> {
    let bad = || ConversationError::Malformed("reader layout");
    if data.len() < 16 || &data[0..4] != b"CLAY" {
        return Err(bad());
    }
    let version = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let line_count = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
    let owner_count = u32::from_le_bytes([data[12], data[13], data[14], data[15]]) as usize;
    if version != 1 || line_count != owner_count {
        return Err(bad());
    }
    let mut offset = 16usize;
    let mut lines: Vec<String> = Vec::new();
    lines.try_reserve_exact(line_count).map_err(|_| ConversationError::Allocation)?;
    for _ in 0..line_count {
        if offset + 4 > data.len() {
            return Err(bad());
        }
        let len = u32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]) as usize;
        offset += 4;
        let end = offset.checked_add(len).ok_or_else(bad)?;
        if end > data.len() {
            return Err(bad());
        }
        let text = core::str::from_utf8(&data[offset..end]).map_err(|_| bad())?;
        let mut owned = String::new();
        owned.try_reserve_exact(text.len()).map_err(|_| ConversationError::Allocation)?;
        owned.push_str(text);
        lines.try_reserve(1).map_err(|_| ConversationError::Allocation)?;
        lines.push(owned);
        offset = end;
    }
    let mut owners: Vec<i64> = Vec::new();
    owners.try_reserve_exact(owner_count).map_err(|_| ConversationError::Allocation)?;
    for _ in 0..owner_count {
        if offset + 4 > data.len() {
            return Err(bad());
        }
        let owner = i32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]);
        owners.try_reserve(1).map_err(|_| ConversationError::Allocation)?;
        owners.push(owner as i64);
        offset += 4;
    }
    if offset != data.len() {
        return Err(bad());
    }
    Ok(ReaderLayout { lines, segment_of_line: owners })
}

fn alignment_parse_blob(outcome: &AlignmentOutcome) -> Result<Vec<u8>, ConversationError> {
    let (code, payload_length): (u32, usize) = match outcome {
        AlignmentOutcome::Accepted(proposal) => {
            let explanation = usize::try_from(
                u32::try_from(proposal.explanation.len())
                    .map_err(|_| ConversationError::Limit("explanation"))?,
            )
            .map_err(|_| ConversationError::Limit("explanation"))?;
            (0u32, 144usize.checked_add(explanation).ok_or(ConversationError::InvalidArgument)?)
        }
        AlignmentOutcome::InvalidResponse => (1u32, 0usize),
        AlignmentOutcome::WrongOperation => (2u32, 0usize),
        AlignmentOutcome::InvalidGeometry(reason) => {
            (3u32, usize::try_from(u32::try_from(reason.len()).map_err(|_| ConversationError::Limit("reason"))?)
                .map_err(|_| ConversationError::Limit("reason"))?)
        }
    };
    let payload_u32 = u32::try_from(payload_length).map_err(|_| ConversationError::Limit("alignment result"))?;
    let total = 16usize
        .checked_add(payload_length)
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CAIA");
    bytes.extend_from_slice(&ALIGNMENT_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&code.to_le_bytes());
    bytes.extend_from_slice(&payload_u32.to_le_bytes());
    match outcome {
        AlignmentOutcome::Accepted(proposal) => {
            let layout = &proposal.layout;
            for rect in [&layout.head, &layout.eye_left, &layout.eye_right, &layout.mouth] {
                for value in [rect.x, rect.y, rect.width, rect.height] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
            bytes.extend_from_slice(&proposal.layout_confidence.to_bits().to_le_bytes());
            bytes.extend_from_slice(&proposal.confidence.to_bits().to_le_bytes());
            let explanation_len = u32::try_from(proposal.explanation.len())
                .map_err(|_| ConversationError::Limit("explanation"))?;
            bytes.extend_from_slice(&explanation_len.to_le_bytes());
            bytes.extend_from_slice(proposal.explanation.as_bytes());
        }
        AlignmentOutcome::InvalidGeometry(reason) => {
            bytes.extend_from_slice(reason.as_bytes());
        }
        AlignmentOutcome::InvalidResponse | AlignmentOutcome::WrongOperation => {}
    }
    Ok(bytes)
}

fn alignment_validate_blob(result: Result<(), &'static str>) -> Result<Vec<u8>, ConversationError> {
    let (valid, reason) = match result {
        Ok(()) => (1u32, ""),
        Err(reason) => (0u32, reason),
    };
    let reason_len = u32::try_from(reason.len()).map_err(|_| ConversationError::Limit("reason"))?;
    let total = 16usize
        .checked_add(reason.len())
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CAIV");
    bytes.extend_from_slice(&ALIGNMENT_VALIDATE_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&valid.to_le_bytes());
    bytes.extend_from_slice(&reason_len.to_le_bytes());
    bytes.extend_from_slice(reason.as_bytes());
    Ok(bytes)
}

fn alignment_request_blob(markdown: &str) -> Result<Vec<u8>, ConversationError> {
    let length = u32::try_from(markdown.len()).map_err(|_| ConversationError::Limit("markdown"))?;
    let total = 12usize
        .checked_add(markdown.len())
        .ok_or(ConversationError::InvalidArgument)?;
    let mut bytes = allocate_blob(total)?;
    bytes.extend_from_slice(b"CAIM");
    bytes.extend_from_slice(&ALIGNMENT_REQUEST_RESULT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(markdown.as_bytes());
    Ok(bytes)
}

fn rects_from_slice(values: &[f64]) -> Result<PixelLayout, ConversationError> {
    if values.len() != 16 {
        return Err(ConversationError::InvalidArgument);
    }
    let rect = |offset: usize| Rect {
        x: values[offset],
        y: values[offset + 1],
        width: values[offset + 2],
        height: values[offset + 3],
    };
    Ok(PixelLayout {
        head: rect(0),
        eye_left: rect(4),
        eye_right: rect(8),
        mouth: rect(12),
    })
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
    /// Segments UTF-8 reply text (at most 4 MiB) with optional target length
    /// and maximum length (in Swift Characters) into a `CSEG` blob.
    fn castor_conversation_speech_segments(
        data: *const u8,
        data_length: usize,
        has_target: u32,
        target: i64,
        maximum: i64,
        shrink_first: u32,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() || has_target > 1 || shrink_first > 1 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let text = match utf8_input(data, data_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        let target = if has_target == 1 { Some(target) } else { None };
        let blob = match segments_from(text, target, maximum, shrink_first == 1)
            .and_then(|segments| speech_segments_blob(&segments))
        {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Segments one spoken reply (14/18 Character tuning, first-segment
    /// shrink flag) into a `CSEG` blob.
    fn castor_conversation_speech_spoken(
        data: *const u8,
        data_length: usize,
        is_first: u32,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() || is_first > 1 {
            return CASTOR_INVALID_ARGUMENT;
        }
        let text = match utf8_input(data, data_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        let blob = match spoken_reply_segments(text, is_first == 1)
            .and_then(|segments| speech_segments_blob(&segments))
        {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Segments one neural reply (whole reply up to 400 Characters) into a
    /// `CSEG` blob.
    fn castor_conversation_speech_neural(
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
        let blob = match neural_reply_segments(text).and_then(|segments| speech_segments_blob(&segments)) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Joins two neural segments when the merged text is at most 400
    /// Characters, returning a `CSJN` blob (present flag, length, text).
    fn castor_conversation_speech_neural_join(
        first: *const u8,
        first_length: usize,
        second: *const u8,
        second_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let left = match utf8_input(first, first_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        let right = match utf8_input(second, second_length) {
            Ok(text) => text,
            Err(error) => return kernel_status_for(error),
        };
        let blob = match neural_join(left, right).and_then(|joined| neural_join_blob(joined.as_deref())) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Builds reader lines for a packed list of segment strings (u32 count,
    /// then u32 byte_length + UTF-8 bytes each; at most 4 MiB) into a `CLAY`
    /// blob: magic, version 1, u32 line_count, u32 owner_count, line strings
    /// (u32 length + bytes), then owner_count i32 segment indices.
    fn castor_conversation_reader_layout(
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
        let segments = match parse_packed_strings(input) {
            Ok(segments) => segments,
            Err(error) => return kernel_status_for(error),
        };
        let blob = match reader_layout(&segments).and_then(|layout| layout_blob(&layout)) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Returns the reader line index for one playback position inside a
    /// `CLAY` layout blob (at most 4 MiB).
    fn castor_conversation_reader_current_line(
        data: *const u8,
        data_length: usize,
        segment_index: i64,
        progress_bits: u64,
        out_line: *mut i64,
    ) -> i32 {
        if data.is_null() || out_line.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_input_len(data_length) {
            return kernel_status_for(error);
        }
        let input = slice::from_raw_parts(data, data_length);
        let layout = match parse_layout_blob(input) {
            Ok(layout) => layout,
            Err(error) => return kernel_status_for(error),
        };
        let line = reader_current_line(&layout, segment_index, f64::from_bits(progress_bits));
        unsafe { *out_line = line };
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// Parses and validates one AI alignment response (UTF-8, at most 4 MiB;
    /// the kernel itself rejects responses over 65,536 bytes as
    /// invalidResponse) into a `CAIA` result blob.
    fn castor_conversation_ai_alignment_parse(
        data: *const u8,
        data_length: usize,
        image_width: f64,
        image_height: f64,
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
        let blob = match parse_alignment(text, image_width, image_height)
            .and_then(|outcome| alignment_parse_blob(&outcome))
        {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Validates 16 layout doubles (head, eye_left, eye_right, mouth; each
    /// x, y, width, height in pixels) against an image size, returning a
    /// `CAIV` result blob.
    fn castor_conversation_ai_alignment_validate(
        rects: *const f64,
        rect_count: usize,
        image_width: f64,
        image_height: f64,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if rects.is_null() || out_blob.is_null() || out_length.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let values = unsafe { slice::from_raw_parts(rects, rect_count) };
        let layout = match rects_from_slice(values) {
            Ok(layout) => layout,
            Err(error) => return kernel_status_for(error),
        };
        let blob = match alignment_validate_blob(validate_layout(&layout, image_width, image_height)) {
            Ok(blob) => blob,
            Err(error) => return kernel_status_for(error),
        };
        write_blob(blob, out_blob, out_length)
    }
}

crate::castor_ffi! {
    /// Builds the alignment request markdown (layout rects, image size,
    /// review confidence f32 bits, packed issue strings) into a `CAIM` blob.
    fn castor_conversation_ai_alignment_request(
        image_width: f64,
        image_height: f64,
        rects: *const f64,
        rect_count: usize,
        review_confidence_bits: u32,
        issues_data: *const u8,
        issues_length: usize,
        out_blob: *mut *mut u8,
        out_length: *mut usize,
    ) -> i32 {
        if rects.is_null() || out_blob.is_null() || out_length.is_null()
            || (issues_length > 0 && issues_data.is_null())
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        if let Err(error) = limits::check_input_len(issues_length) {
            return kernel_status_for(error);
        }
        let values = unsafe { slice::from_raw_parts(rects, rect_count) };
        let layout = match rects_from_slice(values) {
            Ok(layout) => layout,
            Err(error) => return kernel_status_for(error),
        };
        let issues_bytes = if issues_length == 0 {
            &[][..]
        } else {
            unsafe { slice::from_raw_parts(issues_data, issues_length) }
        };
        let issues = match parse_packed_strings(issues_bytes) {
            Ok(issues) => issues,
            Err(error) => return kernel_status_for(error),
        };
        let blob = match request_markdown(
            image_width,
            image_height,
            &layout,
            f32::from_bits(review_confidence_bits),
            &issues,
        )
        .and_then(|text| alignment_request_blob(&text))
        {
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
