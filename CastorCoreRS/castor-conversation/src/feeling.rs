//! Unigram tokenizer for the feeling classifier, matching
//! `FeelingTokenizer` in CastorCore.
//!
//! Reads `tokenizer.json` through the shared `castor-format::json` reader,
//! builds one reusable tokenizer value (held behind the FFI handle), and runs
//! the same Viterbi segmentation as Swift: Metaspace spaces become `▁`,
//! duplicate vocabulary entries keep the first id, equal-score paths keep the
//! first one found (`>`), unknown scalars cost the vocabulary minimum minus
//! 10, and unknown spans fall back to `<0xNN>` UTF-8 byte pieces when every
//! byte has a vocabulary id. Dictionary lookup uses Unicode canonical
//! equivalence, like Swift `String` dictionary keys.

use std::collections::HashMap;

use castor_format::json::{parse_json, JsonNumber, JsonValue};
use castor_format::FormatError;

use crate::alloc::{
    push, push_char, push_str, reserve, reserve_exact, reserve_string,
};
use crate::canonical::normalize_nfd_into;
use crate::limits::{check_input_len, check_tokenizer_len, ConversationError};
use crate::space_tables::SPACE_PROTECTING;

fn malformed<T>() -> Result<T, ConversationError> {
    Err(ConversationError::Malformed("tokenizer"))
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    id: i32,
    score: f64,
}

/// Parsed and indexed `tokenizer.json` data. Immutable after construction.
#[derive(Debug)]
pub struct FeelingTokenizer {
    pieces: HashMap<String, Piece>,
    max_piece_scalars: usize,
    unknown_score: f64,
    unknown_id: i32,
    byte_ids: [Option<i32>; 256],
    pub begin_id: i32,
    pub end_id: i32,
}

fn number_value(value: &JsonValue) -> Result<f64, ConversationError> {
    match value {
        JsonValue::Number(number) => number.as_f64().map_err(|_| ConversationError::Malformed("tokenizer")),
        // JSONSerialization bridges JSON booleans to NSNumber; Swift's
        // `(entry[1] as? NSNumber)?.doubleValue` sees 1.0 / 0.0.
        JsonValue::Bool(flag) => Ok(if *flag { 1.0 } else { 0.0 }),
        _ => malformed(),
    }
}

/// `NSNumber.intValue` on a JSON number or boolean, as 64-bit.
fn ns_int_value_64(value: &JsonValue) -> Option<i64> {
    match value {
        JsonValue::Bool(flag) => Some(if *flag { 1 } else { 0 }),
        JsonValue::Number(number) => Some(match *number {
            JsonNumber::Int(value) => value,
            JsonNumber::UInt(value) => value as i64,
            JsonNumber::Float(value) => {
                if value >= i64::MAX as f64 {
                    i64::MAX
                } else if value <= i64::MIN as f64 {
                    i64::MIN
                } else {
                    value as i64
                }
            }
        }),
        _ => None,
    }
}

/// `NSNumber.int32Value`: truncates the 64-bit value to the low 32 bits.
fn ns_int32_value(value: &JsonValue) -> Option<i32> {
    ns_int_value_64(value).map(|value| value as i32)
}

/// Swift's `String.replacingOccurrences(of: " ", with: "▁")` leaves an ASCII
/// space untouched when Foundation treats the following scalar as attached to
/// it (for example a combining mark or variation selector). The generated
/// table lists exactly those scalars observed from Swift Foundation.
fn protects_preceding_space(character: char) -> bool {
    let value = character as u32;
    let mut low = 0usize;
    let mut high = SPACE_PROTECTING.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let (start, end) = SPACE_PROTECTING[middle];
        if value < start {
            high = middle;
        } else if value > end {
            low = middle + 1;
        } else {
            return true;
        }
    }
    false
}

fn canonical_vocab_key(piece: &str) -> Result<String, ConversationError> {
    let mut key = String::new();
    normalize_nfd_into(piece, &mut key)?;
    Ok(key)
}

fn piece_id(pieces: &HashMap<String, Piece>, target: &str) -> Option<i32> {
    // All vocabulary keys are stored in NFD; an ASCII special token is its own
    // NFD form, so the direct lookup is exact.
    pieces.get(target).map(|piece| piece.id)
}

fn special_id(
    root: &JsonValue,
    target: &str,
    pieces: &HashMap<String, Piece>,
) -> Result<Option<i32>, ConversationError> {
    let empty: &[JsonValue] = &[];
    let added: &[JsonValue] = match root.get("added_tokens") {
        Some(JsonValue::Array(items))
            if items.iter().all(|item| matches!(item, JsonValue::Object(_))) =>
        {
            items.as_slice()
        }
        _ => empty,
    };
    for token in added {
        // Swift compares content strings with canonical equivalence. `<s>`
        // and `</s>` are ASCII with no canonical compositions, so a canonical
        // match requires identical scalars.
        if token.get("content").and_then(|value| value.as_str().ok()) == Some(target) {
            if let Some(id_value) = token.get("id") {
                if let Some(id) = ns_int32_value(id_value) {
                    return Ok(Some(id));
                }
            }
            // A matching added token without a numeric id falls through to
            // the vocabulary lookup in Swift.
            return Ok(piece_id(pieces, target));
        }
    }
    Ok(piece_id(pieces, target))
}


/// Apple `JSONSerialization` (used by Swift's `FeelingTokenizer`) removes one
/// leading U+FEFF from every decoded string and object key, while JSONDecoder
/// preserves it. Post-process the unified reader's result so the Rust
/// tokenizer indexes the same vocabulary strings as the Swift fallback.
fn strip_leading_bom(text: &mut String) {
    if text.starts_with('\u{FEFF}') {
        text.drain(..'\u{FEFF}'.len_utf8());
    }
}

fn apply_json_serialization_string_rule(value: &mut JsonValue) {
    match value {
        JsonValue::String(text) => strip_leading_bom(text),
        JsonValue::Array(items) => {
            for item in items {
                apply_json_serialization_string_rule(item);
            }
        }
        JsonValue::Object(entries) => {
            for (key, item) in entries {
                strip_leading_bom(key);
                apply_json_serialization_string_rule(item);
            }
        }
        _ => {}
    }
}

fn map_json_error(error: FormatError) -> ConversationError {
    match error {
        FormatError::Allocation => ConversationError::Allocation,
        FormatError::Limit(_) | FormatError::Malformed(_) => ConversationError::Malformed("tokenizer"),
    }
}

impl FeelingTokenizer {
    /// Loads one `tokenizer.json` payload (at most 64 MiB).
    pub fn load(data: &[u8]) -> Result<Self, ConversationError> {
        check_tokenizer_len(data.len())?;
        let mut root = parse_json(data).map_err(map_json_error)?;
        apply_json_serialization_string_rule(&mut root);
        let JsonValue::Object(_) = &root else {
            return malformed();
        };
        let model = match root.get("model") {
            Some(model @ JsonValue::Object(_)) => model,
            _ => return malformed(),
        };
        match model.get("type").and_then(|value| value.as_str().ok()) {
            Some("Unigram") => {}
            _ => return malformed(),
        }
        let vocab = match model.get("vocab") {
            Some(JsonValue::Array(items))
                if !items.is_empty() && items.iter().all(|item| matches!(item, JsonValue::Array(_))) =>
            {
                items.as_slice()
            }
            _ => return malformed(),
        };

        let mut pieces: HashMap<String, Piece> = HashMap::new();
        pieces.try_reserve(vocab.len()).map_err(|_| ConversationError::Allocation)?;
        let mut min_score = f64::MAX;
        let mut longest = 1usize;
        for (index, entry) in vocab.iter().enumerate() {
            let JsonValue::Array(fields) = entry else {
                return malformed();
            };
            if fields.len() != 2 {
                return malformed();
            }
            let piece = match &fields[0] {
                JsonValue::String(text) => text.as_str(),
                _ => return malformed(),
            };
            let score = number_value(&fields[1])?;
            let id = i32::try_from(index).map_err(|_| ConversationError::Malformed("tokenizer"))?;
            if score < min_score {
                min_score = score;
            }
            let scalar_count = piece.chars().count();
            if scalar_count > longest {
                longest = scalar_count;
            }
            let key = canonical_vocab_key(piece)?;
            if !pieces.contains_key(&key) {
                pieces.insert(key, Piece { id, score });
            }
        }
        let unknown_score = min_score - 10.0;
        let unknown_id = match model.get("unk_id") {
            Some(value) if ns_int_value_64(value).is_some() => {
                let value = ns_int_value_64(value).unwrap_or(0);
                i32::try_from(value).map_err(|_| ConversationError::Malformed("tokenizer"))?
            }
            _ => 0,
        };
        let mut byte_ids: [Option<i32>; 256] = [None; 256];
        for byte in 0..256usize {
            let mut text = [0u8; 6];
            text[0] = b'<';
            text[1] = b'0';
            text[2] = b'x';
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            text[3] = HEX[(byte >> 4) & 0xF];
            text[4] = HEX[byte & 0xF];
            text[5] = b'>';
            let name = core::str::from_utf8(&text).map_err(|_| ConversationError::InvalidArgument)?;
            byte_ids[byte] = piece_id(&pieces, name);
        }
        let begin = special_id(&root, "<s>", &pieces)?;
        let end = special_id(&root, "</s>", &pieces)?;
        let (Some(begin_id), Some(end_id)) = (begin, end) else {
            return malformed();
        };
        Ok(Self {
            pieces,
            max_piece_scalars: longest,
            unknown_score,
            unknown_id,
            byte_ids,
            begin_id,
            end_id,
        })
    }

    /// The Viterbi segmentation of `text` into vocabulary ids (no specials).
    pub fn piece_ids(&self, text: &str) -> Result<Vec<i32>, ConversationError> {
        check_input_len(text.len())?;
        let mut scalars: Vec<char> = Vec::new();
        reserve_exact(&mut scalars, text.chars().count())?;
        let mut characters = text.chars().peekable();
        while let Some(character) = characters.next() {
            let replacement = if character == ' ' {
                match characters.peek() {
                    Some(&next) if protects_preceding_space(next) => ' ',
                    _ => '\u{2581}',
                }
            } else {
                character
            };
            push(&mut scalars, replacement)?;
        }
        let count = scalars.len();
        if count == 0 {
            return Ok(Vec::new());
        }
        let table_length = count.checked_add(1).ok_or(ConversationError::InvalidArgument)?;
        let mut best_score: Vec<f64> = Vec::new();
        reserve_exact(&mut best_score, table_length)?;
        let mut best_start: Vec<usize> = Vec::new();
        reserve_exact(&mut best_start, table_length)?;
        let mut best_id: Vec<i32> = Vec::new();
        reserve_exact(&mut best_id, table_length)?;
        for _ in 0..table_length {
            push(&mut best_score, 0.0)?;
            push(&mut best_start, usize::MAX)?;
            push(&mut best_id, 0)?;
        }
        best_start[0] = 0;

        let mut view = String::new();
        let mut key = String::new();
        let mut piece_string = String::new();
        for start in 0..count {
            let base = best_score[start];
            let mut has_single = false;
            view.clear();
            let max_end = count.min(start.saturating_add(self.max_piece_scalars));
            for end in (start + 1)..=max_end {
                push_char(&mut view, scalars[end - 1])?;
                key.clear();
                normalize_nfd_into(&view, &mut key)?;
                let Some(piece) = self.pieces.get(key.as_str()) else {
                    continue;
                };
                let candidate = base + piece.score;
                if best_start[end] == usize::MAX || candidate > best_score[end] {
                    best_score[end] = candidate;
                    best_start[end] = start;
                    best_id[end] = piece.id;
                }
                if end == start + 1 {
                    has_single = true;
                }
            }
            if !has_single {
                let candidate = base + self.unknown_score;
                if best_start[start + 1] == usize::MAX || candidate > best_score[start + 1] {
                    best_score[start + 1] = candidate;
                    best_start[start + 1] = start;
                    best_id[start + 1] = self.unknown_id;
                }
            }
        }

        let mut spans: Vec<(usize, usize, i32)> = Vec::new();
        let mut end = count;
        while end > 0 {
            let start = best_start[end];
            if start == usize::MAX || start >= end {
                return Err(ConversationError::InvalidState);
            }
            push(&mut spans, (start, end, best_id[end]))?;
            end = start;
        }
        let mut ids: Vec<i32> = Vec::new();
        reserve(&mut ids, spans.len())?;
        for &(start, end, id) in spans.iter().rev() {
            if id != self.unknown_id {
                push(&mut ids, id)?;
                continue;
            }
            piece_string.clear();
            for &character in &scalars[start..end] {
                push_char(&mut piece_string, character)?;
            }
            let bytes = piece_string.as_bytes();
            let all_known = bytes.iter().all(|&byte| self.byte_ids[byte as usize].is_some());
            if all_known {
                reserve(&mut ids, bytes.len())?;
                for &byte in bytes {
                    push(&mut ids, self.byte_ids[byte as usize].unwrap_or(self.unknown_id))?;
                }
            } else {
                push(&mut ids, self.unknown_id)?;
            }
        }
        Ok(ids)
    }

    /// Token ids wrapped in `<s> … </s>`, at most `max_tokens` long.
    pub fn encode(&self, text: &str, max_tokens: i64) -> Result<Vec<i32>, ConversationError> {
        check_input_len(text.len())?;
        let ids = self.piece_ids(text)?;
        let room = if max_tokens <= 2 {
            0usize
        } else {
            usize::try_from(max_tokens - 2).unwrap_or(usize::MAX)
        };
        let keep = ids.len().min(room);
        let capacity = keep.checked_add(2).ok_or(ConversationError::InvalidArgument)?;
        let mut encoded: Vec<i32> = Vec::new();
        reserve_exact(&mut encoded, capacity)?;
        push(&mut encoded, self.begin_id)?;
        for &id in &ids[..keep] {
            push(&mut encoded, id)?;
        }
        push(&mut encoded, self.end_id)?;
        Ok(encoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_json() -> Vec<u8> {
        let mut vocab = vec![
            "<unk>".to_string(), "<s>".to_string(), "</s>".to_string(),
        ];
        // Build the JSON by hand to avoid a serializer dependency.
        let mut entries: Vec<String> = vec![
            "[\"<unk>\",0.0]".into(),
            "[\"<s>\",0.0]".into(),
            "[\"</s>\",0.0]".into(),
        ];
        for byte in 0..256 {
            entries.push(format!("[\"<0x{:02X}>\",0.0]", byte));
            vocab.push(format!("<0x{:02X}>", byte));
        }
        for (piece, score) in [
            ("▁", -2.0), ("あ", -3.0), ("い", -3.0), ("あい", -4.0),
            ("う", -3.0), ("あいう", -9.0), ("a", -1.0), ("b", -1.0), ("ab", -1.5),
        ] {
            entries.push(format!("[\"{}\",{}]", piece, score));
        }
        let text = format!(
            "{{\"added_tokens\":[{{\"id\":1,\"content\":\"<s>\"}},{{\"id\":2,\"content\":\"</s>\"}}],\
             \"model\":{{\"type\":\"Unigram\",\"unk_id\":0,\"byte_fallback\":true,\"vocab\":[{}]}}}}",
            entries.join(",")
        );
        text.into_bytes()
    }

    fn load(json: &str) -> Result<FeelingTokenizer, ConversationError> {
        FeelingTokenizer::load(json.as_bytes())
    }

    #[test]
    fn picks_the_best_segmentation_like_swift() {
        let tokenizer = FeelingTokenizer::load(&tiny_json()).unwrap();
        // ids: ▁=259, あ=260, い=261, あい=262, う=263, あいう=264, a=265, b=266, ab=267
        assert_eq!(tokenizer.piece_ids("あいう").unwrap(), vec![262, 263]);
        assert_eq!(tokenizer.piece_ids("ab a").unwrap(), vec![267, 259, 265]);
        assert_eq!(tokenizer.encode("あ", 128).unwrap(), vec![1, 260, 2]);
        assert_eq!(tokenizer.encode("", 128).unwrap(), vec![1, 2]);
        assert_eq!(tokenizer.encode("a b", 0).unwrap(), vec![1, 2]);
        assert_eq!(tokenizer.encode("a b", 3).unwrap(), vec![1, 265, 2]);
        assert_eq!(tokenizer.encode("a b", 4).unwrap(), vec![1, 265, 259, 2]);
    }

    #[test]
    fn unknown_score_is_minimum_minus_ten() {
        let json = r#"{
            "added_tokens": [{"id":1,"content":"<s>"},{"id":2,"content":"</s>"}],
            "model": {"type":"Unigram","unk_id":0,"vocab":[
                ["<unk>",0.0],["<s>",0.0],["</s>",0.0],["あ",5.0],["あX",-10.0]
            ]}
        }"#;
        let tokenizer = load(json).unwrap();
        // "あX" (-10) beats "あ" + unknown X (5 - 20 = -15). If the unknown
        // score were the minimum itself (-10), "あ"+X would score -5 and win.
        assert_eq!(tokenizer.piece_ids("あX").unwrap(), vec![4]);
    }

    #[test]
    fn duplicate_vocab_keeps_first_and_equal_scores_keep_first_path() {
        let json = r#"{
            "added_tokens": [{"id":1,"content":"<s>"},{"id":2,"content":"</s>"}],
            "model": {"type":"Unigram","unk_id":0,"vocab":[
                ["<unk>",0.0],["<s>",0.0],["</s>",0.0],
                ["a",-1.0],["b",-1.0],["ab",-2.0],["a",100.0]
            ]}
        }"#;
        let tokenizer = load(json).unwrap();
        // Duplicate "a" after index 3 is ignored: id 3, not id 6.
        assert_eq!(tokenizer.piece_ids("a").unwrap(), vec![3]);
        // Whole piece "ab" (id 5, score -2) is discovered before the tied
        // "a"+"b" path from start 1; `>` keeps the first one.
        assert_eq!(tokenizer.piece_ids("ab").unwrap(), vec![5]);
    }

    #[test]
    fn unknown_characters_fall_back_to_utf8_bytes_or_unk() {
        let tokenizer = FeelingTokenizer::load(&tiny_json()).unwrap();
        // 猫 = E7 8C AB -> ids 3+0xE7=234, 3+0x8C=143, 3+0xAB=174.
        let expected = vec![234, 143, 174, 260];
        assert_eq!(tokenizer.piece_ids("猫あ").unwrap(), expected);

        let json = r#"{
            "added_tokens": [{"id":1,"content":"<s>"},{"id":2,"content":"</s>"}],
            "model": {"type":"Unigram","unk_id":0,"vocab":[
                ["<unk>",0.0],["<s>",0.0],["</s>",0.0],["あ",1.0]
            ]}
        }"#;
        let bare = load(json).unwrap();
        // No byte pieces: one unknown id for the whole span.
        assert_eq!(bare.piece_ids("猫あ").unwrap(), vec![0, 3]);
    }

    #[test]
    fn vocabulary_lookup_uses_canonical_equivalence() {
        let json = r#"{
            "added_tokens": [{"id":1,"content":"<s>"},{"id":2,"content":"</s>"}],
            "model": {"type":"Unigram","unk_id":0,"vocab":[
                ["<unk>",0.0],["<s>",0.0],["</s>",0.0],["が",1.0]
            ]}
        }"#;
        let tokenizer = load(json).unwrap();
        assert_eq!(tokenizer.piece_ids("が").unwrap(), vec![3]);
        assert_eq!(tokenizer.piece_ids("か\u{3099}").unwrap(), vec![3]);

        // Duplicate under canonical equivalence: the first entry wins.
        let json = r#"{
            "added_tokens": [{"id":1,"content":"<s>"},{"id":2,"content":"</s>"}],
            "model": {"type":"Unigram","unk_id":0,"vocab":[
                ["<unk>",0.0],["<s>",0.0],["</s>",0.0],["が",1.0],["か\u3099",2.0]
            ]}
        }"#;
        let tokenizer = load(json).unwrap();
        assert_eq!(tokenizer.piece_ids("か\u{3099}").unwrap(), vec![3]);
    }

    #[test]
    fn space_replacement_keeps_combining_mark_attached_to_space() {
        let json = r#"{
            "added_tokens": [{"id":1,"content":"<s>"},{"id":2,"content":"</s>"}],
            "model": {"type":"Unigram","unk_id":0,"vocab":[
                ["<unk>",0.0],["<s>",0.0],["</s>",0.0],
                ["<0x20>",0.0],["▁",-2.0],["<0x90>",0.0],["<0x83>",0.0]
            ]}
        }"#;
        let tokenizer = load(json).unwrap();
        // Space followed by combining acute (U+0301) is not replaced; space
        // falls back to <0x20> (id 3), and U+0301 falls back to bytes 0xCC 0x81.
        let ids = tokenizer.piece_ids(" \u{301}").unwrap();
        assert_eq!(ids.first().copied(), Some(3));
        // Space followed by DEVANAGARI SIGN VISARGA (U+0903) is replaced.

        let replaced = tokenizer.piece_ids(" \u{903}").unwrap();
        assert_eq!(replaced.first().copied(), Some(4));
    }

    #[test]
    fn json_serialization_strips_one_leading_bom_from_vocab_strings() {
        // Swift's JSONSerialization strips one leading U+FEFF from each string
        // (JSONDecoder does not). The real tokenizer contains such entries.
        let json = "{\n\"added_tokens\":[{\"id\":1,\"content\":\"<s>\"},{\"id\":2,\"content\":\"</s>\"}],\n\"model\":{\"type\":\"Unigram\",\"unk_id\":0,\"vocab\":[\n[\"<unk>\",0.0],[\"<s>\",0.0],[\"</s>\",0.0],\n[\"\u{FEFF}\",-1.0],[\"\u{FEFF}\u{FEFF}\",-2.0]\n]}}";
        let tokenizer = load(json).unwrap();
        // The single-BOM vocabulary entry became "", the double-BOM entry
        // became one BOM, so input one BOM matches id 4 (not id 3).
        assert_eq!(tokenizer.piece_ids("\u{FEFF}").unwrap(), vec![4]);
        // The stripped single-BOM entry is the empty piece; Viterbi does not
        // match empty pieces, so an empty input has no pieces.
        assert_eq!(tokenizer.piece_ids("").unwrap(), Vec::<i32>::new());
    }

    #[test]
    fn special_tokens_fallback_and_validation_follow_swift() {
        // Added token without id falls back to vocab; duplicate vocab first wins.
        let json = r#"{
            "added_tokens": [{"content":"<s>"}],
            "model": {"type":"Unigram","unk_id":0,"vocab":[
                ["<unk>",0.0],["<s>",0.0],["</s>",0.0]
            ]}
        }"#;
        let tokenizer = load(json).unwrap();
        assert_eq!((tokenizer.begin_id, tokenizer.end_id), (1, 2));

        // Bool score bridges to NSNumber 1.0 / 0.0 like JSONSerialization.
        let json = r#"{
            "added_tokens": [{"id":1,"content":"<s>"},{"id":2,"content":"</s>"}],
            "model": {"type":"Unigram","vocab":[["<unk>",false],["<s>",true],["</s>",false]]}
        }"#;
        let tokenizer = load(json).unwrap();
        assert_eq!((tokenizer.begin_id, tokenizer.end_id), (1, 2));

        // malformed forms
        for bad in [
            "not json",
            r#"[]"#,
            r#"{"model":[]}"#,
            r#"{"model":{"type":"BPE","vocab":[["<s>",0],["</s>",0]]}}"#,
            r#"{"model":{"type":"Unigram","vocab":[]}}"#,
            r#"{"model":{"type":"Unigram","vocab":[["<s>",0],"x"]}}"#,
            r#"{"model":{"type":"Unigram","vocab":[["<s>"],["</s>",0]]}}"#,
            r#"{"model":{"type":"Unigram","vocab":[["<s>","0"],["</s>",0]]}}"#,
            r#"{"model":{"type":"Unigram","vocab":[["<unk>",0]]}}"#,
        ] {
            assert!(load(bad).is_err(), "{bad}");
        }
    }
}
