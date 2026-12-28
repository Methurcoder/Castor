//! Speech segmentation and response-reader line layout matching
//! `PetSpeechSegmenter` and `PetReaderLines` in CastorCore.
//!
//! Every length is measured in Swift `Character`s (extended grapheme clusters)
//! using `unicode-segmentation`. Limits are 14/18 for spoken replies, 16/22
//! for reader lines and 400 for neural voice segments. Whitespace splitting
//! and trimming follow Swift's `Character.isWhitespace` (Unicode White_Space)
//! and `CharacterSet.whitespacesAndNewlines` (which includes U+200B).

use unicode_segmentation::UnicodeSegmentation;

use crate::alloc::{push, push_char, push_str, reserve, reserve_string};
use crate::limits::{check_input_len, ConversationError};
use crate::text::{
    first_scalar, grapheme_count, is_alphanumeric, is_letter, is_number, is_swift_ascii,
    is_swift_whitespace, swift_clamp_f64, trim_swift_whitespace_and_newlines,
};

pub const SPOKEN_TARGET: i64 = 14;
pub const SPOKEN_MAXIMUM: i64 = 18;
pub const READER_TARGET: i64 = 16;
pub const READER_MAXIMUM: i64 = 22;
pub const NEURAL_SEGMENT_LENGTH: i64 = 400;

fn grapheme_spans(text: &str) -> Result<Vec<(usize, &str)>, ConversationError> {
    let mut spans: Vec<(usize, &str)> = Vec::new();
    for item in text.grapheme_indices(true) {
        reserve(&mut spans, 1)?;
        spans.push(item);
    }
    Ok(spans)
}

fn clone_text(text: &str) -> Result<String, ConversationError> {
    let mut out = String::new();
    push_str(&mut out, text)?;
    Ok(out)
}

fn join_graphemes(items: &[&str]) -> Result<String, ConversationError> {
    let mut out = String::new();
    let bytes: usize = items.iter().map(|item| item.len()).sum();
    reserve_string(&mut out, bytes)?;
    for item in items {
        out.push_str(item);
    }
    Ok(out)
}

/// Swift `Set<Character>.contains` membership (canonical equivalence).
fn grapheme_in(grapheme: &str, targets: &[&str]) -> bool {
    if targets.contains(&grapheme) {
        return true;
    }
    for target in targets {
        if crate::text::swift_character_equals(grapheme, target) {
            return true;
        }
    }
    false
}

fn is_ending(grapheme: &str) -> bool {
    grapheme_in(grapheme, &[".", "!", "?", "。", "！", "？"])
}

fn is_closing(grapheme: &str) -> bool {
    grapheme_in(grapheme, &["\"", "'", "”", "’", "」", "』", "）", ")", "]", "】"])
}

fn is_preferred_break(grapheme: &str) -> bool {
    // Includes canonical equivalents such as U+037E GREEK QUESTION MARK == ";".
    grapheme_in(grapheme, &[",", "，", "、", ";", "；", ":", "："])
}

fn is_japanese_phrase_break(grapheme: &str) -> bool {
    // Canonical equivalence matches decomposed が/で too.
    grapheme_in(grapheme, &["は", "が", "を", "に", "で", "と", "へ", "も"])
}

fn is_readable(grapheme: &str) -> bool {
    first_scalar(grapheme)
        .map(|scalar| is_letter(scalar) || is_number(scalar))
        .unwrap_or(false)
}

fn has_readable_content(text: &str) -> bool {
    // Swift's `CharacterSet(charactersIn: "\u{3040}-\u{30FF}\u{3400}-\u{9FFF}")`
    // contains the literal characters of that string (not expanded ranges):
    // U+3040, "-", U+30FF, U+3400 and U+9FFF.
    text.chars().any(|character| {
        is_alphanumeric(character)
            || matches!(
                character,
                '\u{3040}' | '-' | '\u{30FF}' | '\u{3400}' | '\u{9FFF}'
            )
    })
}

fn append_segment(result: &mut Vec<String>, candidate: &str) -> Result<(), ConversationError> {
    let trimmed = trim_swift_whitespace_and_newlines(candidate);
    if trimmed.is_empty() {
        return Ok(());
    }
    let readable = has_readable_content(trimmed);
    if !readable {
        if let Some(last) = result.last_mut() {
            push_str(last, trimmed)?;
            return Ok(());
        }
    }
    let mut segment = String::new();
    push_str(&mut segment, trimmed)?;
    push(result, segment)
}

fn normalize_text(text: &str) -> Result<String, ConversationError> {
    let mut out = String::new();
    let mut started = false;
    let mut pending_space = false;
    for grapheme in text.graphemes(true) {
        if is_swift_whitespace(grapheme) {
            if started {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            push_char(&mut out, ' ')?;
            pending_space = false;
        }
        push_str(&mut out, grapheme)?;
        started = true;
    }
    let trimmed = trim_swift_whitespace_and_newlines(&out);
    clone_text(trimmed)
}

fn is_sentence_ending_at(spans: &[(usize, &str)], position: usize) -> bool {
    let grapheme = spans[position].1;
    if grapheme != "." {
        return true;
    }
    let previous_readable = position > 0 && is_readable(spans[position - 1].1);
    let next_readable = position + 1 < spans.len() && is_readable(spans[position + 1].1);
    !(previous_readable && next_readable)
}

fn split_sentences(normalized: &str) -> Result<Vec<String>, ConversationError> {
    let spans = grapheme_spans(normalized)?;
    let mut sentences: Vec<String> = Vec::new();
    let mut current_start = 0usize;
    let mut just_ended = false;
    for (position, (byte_index, grapheme)) in spans.iter().enumerate() {
        if just_ended && !is_closing(grapheme) {
            let candidate = &normalized[current_start..*byte_index];
            append_segment(&mut sentences, candidate)?;
            current_start = *byte_index;
            just_ended = false;
        }
        if is_ending(grapheme) && is_sentence_ending_at(&spans, position) {
            just_ended = true;
        }
    }
    append_segment(&mut sentences, &normalized[current_start..])?;
    Ok(sentences)
}

fn natural_break_index(items: &[&str], target: i64, maximum: i64) -> Option<usize> {
    let count = items.len() as i64;
    let search_end = (maximum - 1).min(count - 1);
    let minimum_break = 6i64.min(search_end);
    if search_end < minimum_break {
        return None;
    }
    let mut best: Option<(i64, i64)> = None;
    let mut index = minimum_break;
    while index <= search_end {
        let grapheme = items[index as usize];
        let candidate = if is_preferred_break(grapheme) {
            Some((index + 1, 0i64))
        } else if is_swift_whitespace(grapheme) {
            Some((index, 2i64))
        } else if is_japanese_phrase_break(grapheme) {
            Some((index + 1, 4i64))
        } else {
            None
        };
        if let Some((candidate_index, priority)) = candidate {
            if candidate_index >= minimum_break && candidate_index < count {
                let score = (candidate_index - target).abs() + priority;
                if best.map(|(_, best_score)| score < best_score).unwrap_or(true) {
                    best = Some((candidate_index, score));
                }
            }
        }
        index += 1;
    }
    best.map(|(candidate, _)| candidate as usize)
}

fn legacy_break_index(items: &[&str], maximum: i64) -> Option<usize> {
    let count = items.len() as i64;
    let search_end = (maximum - 1).min(count - 1);
    let minimum_break = 6i64.min(search_end);
    if search_end < minimum_break {
        return None;
    }
    let mut index = search_end;
    while index >= minimum_break {
        if is_preferred_break(items[index as usize]) {
            return Some((index + 1) as usize);
        }
        index -= 1;
    }
    index = search_end;
    while index >= minimum_break {
        if is_swift_whitespace(items[index as usize]) {
            return Some(index as usize);
        }
        index -= 1;
    }
    None
}

fn join_span_range(
    spans: &[(usize, &str)],
    start: usize,
    end: usize,
) -> Result<String, ConversationError> {
    let mut out = String::new();
    let mut bytes = 0usize;
    for (_, grapheme) in &spans[start..end] {
        bytes = bytes
            .checked_add(grapheme.len())
            .ok_or(ConversationError::InvalidArgument)?;
    }
    reserve_string(&mut out, bytes)?;
    for (_, grapheme) in &spans[start..end] {
        out.push_str(grapheme);
    }
    Ok(out)
}

fn split_long_segment(
    segment: &str,
    target: Option<i64>,
    maximum: i64,
) -> Result<Vec<String>, ConversationError> {
    let spans = grapheme_spans(segment)?;
    let items: Vec<&str> = {
        let mut values: Vec<&str> = Vec::new();
        reserve(&mut values, spans.len())?;
        for (_, grapheme) in &spans {
            values.push(*grapheme);
        }
        values
    };
    let count = items.len();
    let mut start = 0usize;
    let mut result: Vec<String> = Vec::new();
    while (count - start) as i64 > maximum {
        let remaining = &items[start..];
        let break_index = target
            .and_then(|value| natural_break_index(remaining, value, maximum))
            .or_else(|| legacy_break_index(remaining, maximum));
        let split = match break_index {
            Some(index) => index,
            None => {
                if maximum <= 0 {
                    remaining.len()
                } else {
                    (maximum as usize).min(remaining.len())
                }
            }
        };
        let candidate = join_graphemes(&items[start..start + split])?;
        append_segment(&mut result, &candidate)?;
        start += split;
        while start < count && is_swift_whitespace(items[start]) {
            start += 1;
        }
    }
    let tail = join_graphemes(&items[start..])?;
    append_segment(&mut result, &tail)?;
    Ok(result)
}

fn shrink_leading_segment(segment: &str) -> Result<Vec<String>, ConversationError> {
    let spans = grapheme_spans(segment)?;
    let count = spans.len();
    if count <= 10 {
        return Ok(vec![clone_text(segment)?]);
    }
    let search_limit = (count - 2).min(6usize.max(24usize.min(count / 2)));
    if search_limit < 2 {
        return Ok(vec![clone_text(segment)?]);
    }
    for index in 0..=search_limit {
        if !is_preferred_break(spans[index].1) {
            continue;
        }
        let break_index = index + 1;
        let head_raw = join_span_range(&spans, 0, break_index)?;
        let tail_raw = join_span_range(&spans, break_index, spans.len())?;
        let head = trim_swift_whitespace_and_newlines(&head_raw);
        let tail = trim_swift_whitespace_and_newlines(&tail_raw);
        if !head.is_empty() && !tail.is_empty() {
            let mut result: Vec<String> = Vec::new();
            push(&mut result, clone_text(head)?)?;
            push(&mut result, clone_text(tail)?)?;
            return Ok(result);
        }
    }
    Ok(vec![clone_text(segment)?])
}

/// Core segmentation matching `PetSpeechSegmenter.segments(from:targetLength:maximumLength:shrinkFirstSegment:)`.
pub fn segments_from(
    text: &str,
    target_length: Option<i64>,
    maximum_length: i64,
    shrink_first_segment: bool,
) -> Result<Vec<String>, ConversationError> {
    check_input_len(text.len())?;
    let maximum = maximum_length.max(12);
    let target = target_length.map(|value| value.max(8).min(maximum));
    let normalized = normalize_text(text)?;
    if normalized.is_empty() {
        return Ok(Vec::new());
    }
    let sentences = split_sentences(&normalized)?;
    let mut result: Vec<String> = Vec::new();
    for sentence in &sentences {
        let parts = split_long_segment(sentence, target, maximum)?;
        for part in parts {
            push(&mut result, part)?;
        }
    }
    if shrink_first_segment {
        if let Some(first) = result.first() {
            let shrunk = shrink_leading_segment(first)?;
            if shrunk.len() > 1 {
                let mut out = shrunk;
                for piece in result.into_iter().skip(1) {
                    push(&mut out, piece)?;
                }
                return Ok(out);
            }
        }
    }
    Ok(result)
}

pub fn spoken_reply_segments(text: &str, is_first_spoken_text: bool) -> Result<Vec<String>, ConversationError> {
    segments_from(
        text,
        Some(SPOKEN_TARGET),
        SPOKEN_MAXIMUM,
        is_first_spoken_text,
    )
}

fn neural_join_kernel(first: &str, second: &str) -> Result<Option<String>, ConversationError> {
    let needs_space = first
        .graphemes(true)
        .next_back()
        .map(is_swift_ascii)
        .unwrap_or(false);
    let mut merged = String::new();
    let extra = if needs_space { 1 } else { 0 };
    let capacity = first
        .len()
        .checked_add(extra)
        .and_then(|value| value.checked_add(second.len()))
        .ok_or(ConversationError::InvalidArgument)?;
    reserve_string(&mut merged, capacity)?;
    push_str(&mut merged, first)?;
    if needs_space {
        push_char(&mut merged, ' ')?;
    }
    push_str(&mut merged, second)?;
    Ok(if grapheme_count(&merged) as i64 <= NEURAL_SEGMENT_LENGTH {
        Some(merged)
    } else {
        None
    })
}

/// Public neural join (`first` and `second` are each checked for the 4 MiB
/// input limit by the caller; this kernel checks the combined result only by
/// Character count).
pub fn neural_join(first: &str, second: &str) -> Result<Option<String>, ConversationError> {
    check_input_len(first.len())?;
    check_input_len(second.len())?;
    neural_join_kernel(first, second)
}

pub fn neural_reply_segments(text: &str) -> Result<Vec<String>, ConversationError> {
    let sentences = segments_from(text, None, NEURAL_SEGMENT_LENGTH, false)?;
    let mut joined: Vec<String> = Vec::new();
    for sentence in sentences {
        if let Some(last) = joined.last() {
            if let Some(merged) = neural_join_kernel(last, &sentence)? {
                joined.pop();
                push(&mut joined, merged)?;
                continue;
            }
        }
        push(&mut joined, sentence)?;
    }
    Ok(joined)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReaderLayout {
    pub lines: Vec<String>,
    pub segment_of_line: Vec<i64>,
}

pub fn reader_layout(segments: &[String]) -> Result<ReaderLayout, ConversationError> {
    let mut lines: Vec<String> = Vec::new();
    let mut segment_of_line: Vec<i64> = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        let mut pieces = segments_from(segment, Some(READER_TARGET), READER_MAXIMUM, false)?;
        if pieces.is_empty() {
            push(&mut pieces, clone_text(segment)?)?;
        }
        for piece in pieces {
            push(&mut lines, piece)?;
            push(&mut segment_of_line, index as i64)?;
        }
    }
    Ok(ReaderLayout { lines, segment_of_line })
}

pub fn reader_current_line(layout: &ReaderLayout, segment_index: i64, progress: f64) -> i64 {
    if layout.lines.is_empty() {
        return 0;
    }
    let first = match layout.segment_of_line.iter().position(|&owner| owner >= segment_index) {
        Some(index) => index,
        None => return (layout.lines.len() - 1) as i64,
    };
    if layout.segment_of_line[first] != segment_index {
        return first as i64;
    }
    let last = layout
        .segment_of_line
        .iter()
        .rposition(|&owner| owner == segment_index)
        .unwrap_or(first);
    let mut total: u64 = 0;
    for line in &layout.lines[first..=last] {
        total += grapheme_count(line) as u64;
    }
    let reached = swift_clamp_f64(progress, 0.0, 1.0) * (total as f64);
    let mut start: u64 = 0;
    for (offset, line) in layout.lines[first..=last].iter().enumerate() {
        let count = grapheme_count(line) as u64;
        if reached < ((start + count) as f64) {
            return (first + offset) as i64;
        }
        start += count;
    }
    last as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spoken(text: &str, first: bool) -> Vec<String> {
        spoken_reply_segments(text, first).unwrap()
    }

    fn segments(text: &str, target: Option<i64>, maximum: i64, shrink: bool) -> Vec<String> {
        segments_from(text, target, maximum, shrink).unwrap()
    }

    #[test]
    fn splits_japanese_and_english_sentences_like_swift() {
        assert_eq!(
            segments("こんにちは。今日は少し考えています！でも、ちゃんとここにいます？", None, 80, false),
            vec!["こんにちは。", "今日は少し考えています！", "でも、ちゃんとここにいます？"]
        );
        assert_eq!(
            segments(
                r#"She said, "Give me a moment." Then she smiled! Are you still there?"#,
                None,
                80,
                false
            ),
            vec![r#"She said, "Give me a moment.""#, "Then she smiled!", "Are you still there?"]
        );
        assert_eq!(
            segments("Version 2.1 is ready. Visit example.com/docs. 次へ。", None, 80, false),
            vec!["Version 2.1 is ready.", "Visit example.com/docs.", "次へ。"]
        );
        assert_eq!(
            segments("  Hello,\n\nthere.   Still here. ", None, 80, false),
            vec!["Hello, there.", "Still here."]
        );
        assert_eq!(segments(" \n\t ", None, 80, false), Vec::<String>::new());
    }

    #[test]
    fn long_segments_break_at_natural_pauses() {
        assert_eq!(
            segments(
                "まず状況を確認して、必要な情報をゆっくり整理して、それから次にできることを一緒に考えてみましょう。",
                None,
                24,
                false
            ),
            vec![
                "まず状況を確認して、",
                "必要な情報をゆっくり整理して、",
                "それから次にできることを一緒に考えてみましょう。"
            ]
        );
        assert_eq!(
            segments("Googleの本社は、カリフォルニア州マウンテンビューにあります。", Some(14), 18, false),
            vec!["Googleの本社は、", "カリフォルニア州マウンテンビューに", "あります。"]
        );
    }

    #[test]
    fn shrinks_only_the_first_leading_segment() {
        let text = "今日は天気がとても良くて、公園には人がたくさん集まっていました。それでみんなでお弁当を食べました。";
        let baseline = segments(text, None, 80, false);
        assert_eq!(baseline.len(), 2);
        let shrunk = segments(text, None, 80, true);
        assert_eq!(shrunk[0], "今日は天気がとても良くて、");
        assert_eq!(shrunk.len(), baseline.len() + 1);
        assert_eq!(format!("{}{}", shrunk[0], shrunk[1]), baseline[0]);
        assert_eq!(segments("こんにちは。今日は少し考えています！", None, 80, true), baseline_or(vec!["こんにちは。", "今日は少し考えています！"]));
        assert_eq!(spoken("はい、今日はとても天気が良いですね。", true).first().map(String::as_str), Some("はい、"));
        assert_ne!(spoken("はい、今日はとても天気が良いですね。", false).first().map(String::as_str), Some("はい、"));
    }

    fn baseline_or(values: Vec<&str>) -> Vec<String> {
        values.into_iter().map(String::from).collect()
    }

    #[test]
    fn neural_merges_sentences_up_to_400_characters() {
        let text = "こんにちは。今日はまず状況を確認して、必要な情報をゆっくり整理して、それから次にできることを一緒に考えてみましょう。焦らなくて大丈夫です。";
        assert_eq!(neural_reply_segments(text).unwrap(), vec![text.to_string()]);
        let sentence = format!("{}おわり。", "あいうえおかきくけこ、".repeat(40));
        let combined = format!("{}次の文です。", sentence);
        let segments = neural_reply_segments(&combined).unwrap();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments.concat(), combined);
        assert_eq!(neural_join("Hello there.", "How are you?").unwrap().as_deref(), Some("Hello there. How are you?"));
        assert_eq!(neural_join(&sentence, "次の文です。").unwrap(), None);
        // A trailing non-ASCII Character joins without a space; an ASCII one
        // gets a separating space.
        assert_eq!(neural_join("こんにちは。", "次です。").unwrap().as_deref(), Some("こんにちは。次です。"));
    }

    #[test]
    fn reader_layout_and_current_line_count_characters() {
        let reply = "今日はお鍋にしましょう。具材を食べやすい大きさに切って、だしと合わせて、刻んだネギをかけてください。あたたかいうちにどうぞ。";
        let layout = reader_layout(&[reply.to_string(), "ほかに何か作りますか？".to_string()]).unwrap();
        assert!(layout.lines.len() > 3);
        assert!(layout.lines.iter().all(|line| grapheme_count(line) <= 22));
        let own_lines = layout.segment_of_line.iter().filter(|&&owner| owner == 0).count();
        assert_eq!(reader_current_line(&layout, 0, 0.0), 0);
        assert_eq!(reader_current_line(&layout, 0, 0.5), 0 + reader_current_line_expected(&layout, 0, 0.5));
        assert_eq!(reader_current_line(&layout, 0, 1.0), (own_lines - 1) as i64);
        assert_eq!(reader_current_line(&layout, 1, 0.0), own_lines as i64);
        let short = reader_layout(&["こんにちは。".to_string(), "元気です。".to_string()]).unwrap();
        assert_eq!(short.lines, vec!["こんにちは。", "元気です。"]);
        assert_eq!(reader_current_line(&short, 1, 0.3), 1);
        assert_eq!(reader_current_line(&reader_layout(&[]).unwrap(), 0, 0.0), 0);
    }

    fn reader_current_line_expected(layout: &ReaderLayout, segment: i64, progress: f64) -> i64 {
        let own: Vec<u64> = layout
            .lines
            .iter()
            .zip(layout.segment_of_line.iter())
            .filter(|(_, owner)| **owner == segment)
            .map(|(line, _)| grapheme_count(line) as u64)
            .collect();
        let total: u64 = own.iter().sum();
        let reached = swift_clamp_f64(progress, 0.0, 1.0) * total as f64;
        let mut start = 0u64;
        for (index, count) in own.iter().enumerate() {
            if reached < (start + count) as f64 {
                return index as i64;
            }
            start += count;
        }
        own.len() as i64 - 1
    }

    #[test]
    fn swift_character_set_quirks_match_swift() {
        // CharacterSet(charactersIn: "\u{3040}-\u{30FF}\u{3400}-\u{9FFF}")
        // contains the literal "-" (and range endpoints), not the ranges.
        assert!(has_readable_content("-\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{3011}?"));
        assert!(!has_readable_content("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{3011}?"));
        assert!(has_readable_content("\u{3040}"));
        // Kana/kanji are already letters in CharacterSet.alphanumerics.
        assert!(has_readable_content("\u{3041}"));
        // Canonical equivalents participate in Set<Character> membership.
        assert!(is_preferred_break("\u{37e}"));
        assert!(is_japanese_phrase_break("か\u{3099}"));
        assert!(is_japanese_phrase_break("て\u{3099}"));
    }

    #[test]
    fn character_counts_handle_emoji_and_combining_kana() {
        // Emoji family counts as one Character; a 14-character target breaks
        // after the comma at Character 6.
        let family = "👨‍👩‍👧";
        let text = format!("{}{}{}{}、{}", family, family, family, family, "あ".repeat(20));
        assert_eq!(grapheme_count(&family), 1);
        let parts = spoken(&text, false);
        // The comma at Character 5 is before the minimum break index (6), so
        // this segment splits at maximumLength 18 instead of the comma.
        assert_eq!(grapheme_count(&parts[0]), 18);
        assert!(parts.iter().all(|part| grapheme_count(part) <= 18));
        assert_eq!(parts.concat(), text);
        // Combining kana is one Character and does not split.
        let combined = "か\u{3099}".repeat(20);
        let parts = spoken(&combined, false);
        assert!(parts.iter().all(|part| grapheme_count(part) <= 18));
        assert!(!parts.iter().any(|part| part.starts_with('\u{3099}')));
        assert_eq!(parts.concat(), combined);
    }

    #[test]
    fn rejects_over_limit_input() {
        let huge = "a".repeat(4 * 1024 * 1024 + 1);
        assert!(matches!(
            segments_from(&huge, None, 80, false),
            Err(ConversationError::Limit(_))
        ));
    }
}
