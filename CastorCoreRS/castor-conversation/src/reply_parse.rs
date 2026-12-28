//! Model reply parser matching `OllamaResponseParser` in CastorCore.
//!
//! Tries the whole text as a JSON object first, then balanced `{`..`}`
//! candidate substrings in order. Payload score is `response` +100, `message`
//! +90, `motion_state` +10 and `tts` +5; equal scores keep the earlier
//! candidate. Known fields outside `tts` reject the whole object when their
//! type is wrong, while each field inside `tts` is decoded independently so
//! one malformed entry does not hide the valid ones. JSON is read through the
//! shared `castor-format::json` reader.

use unicode_segmentation::UnicodeSegmentation;

use castor_format::json::{parse_json, JsonValue};
use castor_format::FormatError;

use crate::alloc::push_str;
use crate::limits::{check_input_len, ConversationError};
use crate::text::{trim_swift_whitespace_and_newlines, try_swift_lowercased};

pub const MOTION_IDLE: u32 = 0;
pub const MOTION_THINKING: u32 = 1;
pub const MOTION_LISTENING: u32 = 2;
pub const MOTION_SURPRISED: u32 = 3;

pub const EMOTION_NEUTRAL: u32 = 0;
pub const EMOTION_HAPPY: u32 = 1;
pub const EMOTION_SAD: u32 = 2;
pub const EMOTION_ANGRY: u32 = 3;
pub const EMOTION_SURPRISED: u32 = 4;
pub const EMOTION_THOUGHTFUL: u32 = 5;
pub const EMOTION_EMBARRASSED: u32 = 6;
pub const EMOTION_FRUSTRATED: u32 = 7;
pub const EMOTION_JEALOUS: u32 = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct SpeechMetadata {
    pub emotion: u32,
    pub intensity: f64,
    pub speaking_rate: f64,
    pub performance_note: Option<String>,
}

impl SpeechMetadata {
    pub fn fallback() -> Self {
        Self { emotion: EMOTION_NEUTRAL, intensity: 0.5, speaking_rate: 1.0, performance_note: None }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OllamaReply {
    pub text: String,
    pub motion_state: u32,
    pub speech: SpeechMetadata,
}

#[derive(Debug, Default)]
struct SpeechPayload {
    emotion: Option<String>,
    intensity: Option<f64>,
    speaking_rate: Option<f64>,
    performance_note: Option<String>,
}

#[derive(Debug)]
struct Payload {
    response: Option<String>,
    message: Option<String>,
    motion_state: Option<String>,
    speech: Option<SpeechPayload>,
}

fn clone_string(text: &str) -> Result<String, ConversationError> {
    let mut out = String::new();
    push_str(&mut out, text)?;
    Ok(out)
}

fn malformed<T>() -> Result<T, ConversationError> {
    Err(ConversationError::Malformed("reply"))
}

/// Whether a JSON reader failure is one where Swift's JSONDecoder might
/// accept an ignored key that the schema-unaware reader rejects. The Swift
/// wrapper retries its own decoder without counting a fallback in that case.
fn is_numeric_strictness_error(error: &FormatError) -> bool {
    matches!(
        error,
        FormatError::Malformed("json number out of range")
            | FormatError::Malformed("json number underflow")
            | FormatError::Malformed("json number is not finite")
    )
}

fn decode_speech(object: &JsonValue) -> SpeechPayload {
    // Mirrors `SpeechPayload.init(from:)` where every field is `try?`:
    // wrong-typed entries become nil without failing the object.
    let mut speech = SpeechPayload::default();
    if let Some(value) = object.get("emotion") {
        if let JsonValue::String(text) = value {
            speech.emotion = Some(text.clone());
        }
    }
    if let Some(value) = object.get("intensity") {
        if let JsonValue::Number(number) = value {
            if let Ok(parsed) = number.as_f64() {
                speech.intensity = Some(parsed);
            }
        }
    }
    if let Some(value) = object.get("speaking_rate") {
        if let JsonValue::Number(number) = value {
            if let Ok(parsed) = number.as_f64() {
                speech.speaking_rate = Some(parsed);
            }
        }
    }
    if let Some(value) = object.get("performance_note") {
        if let JsonValue::String(text) = value {
            speech.performance_note = Some(text.clone());
        }
    }
    speech
}

fn decode_payload(value: &JsonValue) -> Result<Option<Payload>, ConversationError> {
    let JsonValue::Object(_) = value else {
        return Ok(None);
    };
    let optional_string = |key: &str| -> Result<Option<String>, ConversationError> {
        match value.get(key) {
            None | Some(JsonValue::Null) => Ok(None),
            Some(JsonValue::String(text)) => Ok(Some(clone_string(text)?)),
            Some(_) => malformed(),
        }
    };
    let response = optional_string("response")?;
    let message = optional_string("message")?;
    let motion_state = optional_string("motion_state")?;
    let speech = match value.get("tts") {
        None | Some(JsonValue::Null) => None,
        Some(tts @ JsonValue::Object(_)) => Some(decode_speech(tts)),
        Some(_) => return malformed(),
    };
    Ok(Some(Payload { response, message, motion_state, speech }))
}

fn payload_score(payload: &Payload) -> i32 {
    let mut score = 0;
    if payload.response.is_some() {
        score += 100;
    }
    if payload.message.is_some() {
        score += 90;
    }
    if payload.motion_state.is_some() {
        score += 10;
    }
    if payload.speech.is_some() {
        score += 5;
    }
    score
}

/// Parses one JSON document into a Payload. Returns:
/// - `Ok(Some(payload))` on a valid shape,
/// - `Ok(None)` when the JSON is not a valid payload object (candidate is skipped),
/// - `Err(ConversationError::Malformed(_))` when the text is valid JSON that
///   only the strict numeric reader rejected (the Swift wrapper retries),
/// - `Err(Allocation)` on allocation failure.
enum ParsedDocument {
    Payload(Payload),
    NotPayload,
    NeedsSwift,
    Failed(ConversationError),
}

fn parse_payload_document(text: &str) -> ParsedDocument {
    match parse_json(text.as_bytes()) {
        Ok(value) => match decode_payload(&value) {
            Ok(Some(payload)) => ParsedDocument::Payload(payload),
            Ok(None) => ParsedDocument::NotPayload,
            // Wrong shapes make `try? decoder.decode` fail and skip the
            // candidate; only allocation failures abort the kernel.
            Err(ConversationError::Allocation) => ParsedDocument::Failed(ConversationError::Allocation),
            Err(_) => ParsedDocument::NotPayload,
        },
        Err(error) => {
            if is_numeric_strictness_error(&error) {
                ParsedDocument::NeedsSwift
            } else if matches!(error, FormatError::Allocation) {
                ParsedDocument::Failed(ConversationError::Allocation)
            } else {
                ParsedDocument::NotPayload
            }
        }
    }
}

fn json_object_candidates(content: &str) -> Result<Vec<&str>, ConversationError> {
    let mut candidates: Vec<&str> = Vec::new();
    let mut object_start: Option<usize> = None;
    let mut depth = 0usize;
    let mut inside_string = false;
    let mut escaping = false;
    for (index, grapheme) in content.grapheme_indices(true) {
        if depth == 0 {
            if grapheme == "{" {
                object_start = Some(index);
                depth = 1;
                inside_string = false;
                escaping = false;
            }
            continue;
        }
        if inside_string {
            if escaping {
                escaping = false;
            } else if grapheme == "\\" {
                escaping = true;
            } else if grapheme == "\"" {
                inside_string = false;
            }
            continue;
        }
        if grapheme == "\"" {
            inside_string = true;
        } else if grapheme == "{" {
            depth += 1;
        } else if grapheme == "}" {
            depth -= 1;
            if depth == 0 {
                if let Some(start) = object_start {
                    let end = index + grapheme.len();
                    candidates
                        .try_reserve(1)
                        .map_err(|_| ConversationError::Allocation)?;
                    candidates.push(&content[start..end]);
                    object_start = None;
                }
            }
        }
    }
    Ok(candidates)
}

fn normalised_motion_key(value: &str) -> Result<String, ConversationError> {
    let trimmed = trim_swift_whitespace_and_newlines(value);
    let lowered = try_swift_lowercased(trimmed)?;
    let mut out = String::new();
    out.try_reserve(lowered.len()).map_err(|_| ConversationError::Allocation)?;
    for grapheme in lowered.graphemes(true) {
        if grapheme == "-" || grapheme == " " {
            out.push('_');
        } else {
            out.push_str(grapheme);
        }
    }
    Ok(out)
}

fn motion_state_code(value: Option<&str>, fallback: u32) -> Result<u32, ConversationError> {
    let Some(raw) = value else {
        return Ok(fallback);
    };
    let normalized = normalised_motion_key(raw)?;
    Ok(match normalized.as_str() {
        "idle" | "neutral" | "calm" => MOTION_IDLE,
        "thinking" | "think" | "pondering" => MOTION_THINKING,
        "listening" | "listen" | "attentive" => MOTION_LISTENING,
        "surprised" | "surprise" | "startled" => MOTION_SURPRISED,
        _ => fallback,
    })
}

fn speech_emotion_code(value: Option<&str>) -> Result<u32, ConversationError> {
    let Some(raw) = value else {
        return Ok(EMOTION_NEUTRAL);
    };
    let trimmed = trim_swift_whitespace_and_newlines(raw);
    let lowered = try_swift_lowercased(trimmed)?;
    Ok(match lowered.as_str() {
        "happy" => EMOTION_HAPPY,
        "sad" => EMOTION_SAD,
        "angry" => EMOTION_ANGRY,
        "surprised" => EMOTION_SURPRISED,
        "thoughtful" => EMOTION_THOUGHTFUL,
        "embarrassed" => EMOTION_EMBARRASSED,
        "frustrated" => EMOTION_FRUSTRATED,
        "jealous" => EMOTION_JEALOUS,
        "neutral" => EMOTION_NEUTRAL,
        _ => EMOTION_NEUTRAL,
    })
}

fn clamp(value: f64, lower: f64, upper: f64) -> f64 {
    crate::text::swift_clamp_f64(value, lower, upper)
}

fn speech_metadata(payload: Option<&SpeechPayload>) -> Result<SpeechMetadata, ConversationError> {
    let Some(payload) = payload else {
        return Ok(SpeechMetadata::fallback());
    };
    let note = match &payload.performance_note {
        Some(raw) => {
            let trimmed = trim_swift_whitespace_and_newlines(raw);
            if trimmed.is_empty() {
                None
            } else {
                Some(clone_string(trimmed)?)
            }
        }
        None => None,
    };
    Ok(SpeechMetadata {
        emotion: speech_emotion_code(payload.emotion.as_deref())?,
        intensity: clamp(payload.intensity.unwrap_or(0.5), 0.0, 1.0),
        speaking_rate: clamp(payload.speaking_rate.unwrap_or(1.0), 0.5, 1.5),
        performance_note: note,
    })
}

/// Parses one model reply; `fallback_motion` is used when no valid payload
/// names a recognised motion state.
pub fn parse_reply(content: &str, fallback_motion: u32) -> Result<OllamaReply, ConversationError> {
    check_input_len(content.len())?;
    if fallback_motion > MOTION_SURPRISED {
        return Err(ConversationError::InvalidArgument);
    }

    let mut decoded: Option<Payload> = None;
    match parse_payload_document(content) {
        ParsedDocument::Payload(payload) if payload_score(&payload) > 0 => decoded = Some(payload),
        ParsedDocument::Payload(_) | ParsedDocument::NotPayload => {}
        ParsedDocument::NeedsSwift => return malformed(),
        ParsedDocument::Failed(error) => return Err(error),
    }

    if decoded.is_none() {
        let mut best: Option<(Payload, i32)> = None;
        for candidate in json_object_candidates(content)? {
            match parse_payload_document(candidate) {
                ParsedDocument::Payload(payload) => {
                    let score = payload_score(&payload);
                    if score > best.as_ref().map(|(_, score)| *score).unwrap_or(0) {
                        best = Some((payload, score));
                    }
                }
                ParsedDocument::NotPayload => {}
                ParsedDocument::NeedsSwift => return malformed(),
                ParsedDocument::Failed(error) => return Err(error),
            }
        }
        decoded = best.map(|(payload, _)| payload);
    }

    let Some(payload) = decoded else {
        return Ok(OllamaReply {
            text: clone_string(trim_swift_whitespace_and_newlines(content))?,
            motion_state: fallback_motion,
            speech: SpeechMetadata::fallback(),
        });
    };

    let chosen_text = payload
        .response
        .as_deref()
        .or(payload.message.as_deref())
        .unwrap_or(content);
    let text = clone_string(trim_swift_whitespace_and_newlines(chosen_text))?;
    let motion_state = motion_state_code(payload.motion_state.as_deref(), fallback_motion)?;
    let speech = speech_metadata(payload.speech.as_ref())?;
    Ok(OllamaReply { text, motion_state, speech })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> OllamaReply {
        parse_reply(text, MOTION_IDLE).unwrap()
    }

    #[test]
    fn reads_structured_payload_and_speech() {
        let reply = parse(
            r#"{"response":"Oh, hello.","motion_state":"surprised","tts":{"emotion":"surprised","intensity":0.85,"speaking_rate":1.15,"performance_note":" A quick, warm intake. "}}"#,
        );
        assert_eq!(reply.text, "Oh, hello.");
        assert_eq!(reply.motion_state, MOTION_SURPRISED);
        assert_eq!(reply.speech.emotion, EMOTION_SURPRISED);
        assert_eq!(reply.speech.intensity, 0.85);
        assert_eq!(reply.speech.speaking_rate, 1.15);
        assert_eq!(reply.speech.performance_note.as_deref(), Some("A quick, warm intake."));
    }

    #[test]
    fn extracts_best_candidate_and_keeps_earlier_on_equal_score() {
        let reply = parse("{bad}\n{\"debug\":true}\n{\"message\":\"A weaker candidate.\"}\n{\"response\":\"Use the complete answer.\",\"motion_state\":\"surprised\"}");
        assert_eq!(reply.text, "Use the complete answer.");
        assert_eq!(reply.motion_state, MOTION_SURPRISED);
        assert_eq!(reply.speech.emotion, EMOTION_NEUTRAL);

        // Two equal-score response objects: the earlier one wins (`>`).
        let tied = parse(r#"{"response":"first"} {"response":"second"}"#);
        assert_eq!(tied.text, "first");

        let nested = parse("Result:\n{\"response\":\"Keep {this} text.\",\"motion_state\":\"idle\"}\nAdditional {non-JSON} notes.");
        assert_eq!(nested.text, "Keep {this} text.");
    }

    #[test]
    fn whole_document_score_zero_falls_through_to_candidates() {
        // Whole text parses as an object with score 0? `{"a":1}` is not a
        // payload field; a later object with response must be found.
        let reply = parse(r#"{"a":1} {"response":"later"}"#);
        assert_eq!(reply.text, "later");
    }

    #[test]
    fn malformed_tts_items_do_not_hide_other_fields() {
        let reply = parse(r#"{"response":"Still usable.","tts":{"emotion":42,"intensity":0.85,"speaking_rate":false,"performance_note":["softly"]}}"#);
        assert_eq!(reply.text, "Still usable.");
        assert_eq!(reply.speech.emotion, EMOTION_NEUTRAL);
        assert_eq!(reply.speech.intensity, 0.85);
        assert_eq!(reply.speech.speaking_rate, 1.0);
        assert_eq!(reply.speech.performance_note, None);
    }

    #[test]
    fn wrong_shape_outside_tts_rejects_the_object() {
        // First candidate has response wrong-typed and is rejected; later
        // candidate is valid.
        let reply = parse(r#"{"response":42} {"response":"ok"}"#);
        assert_eq!(reply.text, "ok");
        // tts wrong shape also rejects the object.
        let reply = parse(r#"{"response":"x","tts":[]}"#);
        assert_eq!(reply.text, r#"{"response":"x","tts":[]}"#);
        assert_eq!(reply.speech, SpeechMetadata::fallback());
    }

    #[test]
    fn normalizes_states_emotions_and_clamps_ranges() {
        let reply = parse(r#"{"response":"We can try again.","motion_state":" START-LED ","tts":{"emotion":"JEALOUS","intensity":4.0,"speaking_rate":0.1,"performance_note":"   "}}"#);
        assert_eq!(reply.text, "We can try again.");
        assert_eq!(reply.motion_state, MOTION_IDLE);
        assert_eq!(reply.speech.emotion, EMOTION_JEALOUS);
        assert_eq!(reply.speech.intensity, 1.0);
        assert_eq!(reply.speech.speaking_rate, 0.5);
        assert_eq!(reply.speech.performance_note, None);

        let reply = parse_reply(r#"{"response":"x","motion_state":"surprise"}"#, MOTION_THINKING).unwrap();
        assert_eq!(reply.motion_state, MOTION_SURPRISED);
        let unknown = parse_reply(r#"{"response":"x","motion_state":"dancing"}"#, MOTION_LISTENING).unwrap();
        assert_eq!(unknown.motion_state, MOTION_LISTENING);
    }

    #[test]
    fn plain_text_falls_back_and_trims() {
        let reply = parse("  A plain response.\n");
        assert_eq!(reply.text, "A plain response.");
        assert_eq!(reply.motion_state, MOTION_IDLE);
        assert_eq!(reply.speech, SpeechMetadata::fallback());

        // U+FEFF is not whitespaceAndNewlines (it stops trimming) while the
        // following U+0085 stays because trimming only strips the ends.
        let reply = parse("\u{feff}\u{85}No.1");
        assert_eq!(reply.text, "\u{feff}\u{85}No.1");
        let reply = parse("{\"response\":\"\u{feff}\u{85}No.1\",\"motion_state\":\"idle\"}");
        assert_eq!(reply.text, "\u{feff}\u{85}No.1");
        let reply = parse("{\"response\":\"\\ufeff\\u0085No.1\",\"motion_state\":\"idle\"}");
        assert_eq!(reply.text, "\u{feff}\u{85}No.1");
        let exact = "{\"response\": \"\u{feff}\\u0085No.\\u0031うん、\\u006fpen'Hello?三フォルダが\\u00A0Hello\\u4e00ＡＢＣ-\", \"motion_state\": \"calm\"}";
        let reply = parse(exact);
        assert_eq!(reply.text, "\u{feff}\u{85}No.1うん、open'Hello?三フォルダが\u{a0}Hello一ＡＢＣ-");
    }
}
