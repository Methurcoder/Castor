//! External-agent routing predicate matching
//! `CastorAgentPreferences.promptNeedsExternalAgent` in CastorCore.
//!
//! The prompt is lowercased with Swift's per-scalar mapping, Japanese signals
//! are matched as canonically equivalent substrings (Swift `String.contains`),
//! and English signals are matched against complete words split on Swift
//! `Character` (extended grapheme cluster) boundaries so combining marks never
//! turn one character into a separator.

use unicode_segmentation::UnicodeSegmentation;

use crate::alloc::{push, push_str};
use crate::canonical::normalize_nfd_into;
use crate::limits::{check_input_len, ConversationError};
use crate::text::{first_scalar, is_letter, is_number, try_swift_lowercased};

const JAPANESE_SIGNALS: [&str; 11] = [
    "ファイル", "フォルダ", "ターミナル", "コマンド", "実行して",
    "開いて", "クリック", "操作して", "修正して", "実装して", "テストして",
];

const ENGLISH_SIGNALS: [&str; 15] = [
    "code", "repository", "repo", "terminal", "command", "run", "open",
    "click", "edit", "implement", "build", "test", "debug", "browser", "desktop",
];

fn is_english_signal(word: &str) -> bool {
    ENGLISH_SIGNALS.iter().any(|signal| *signal == word)
}

/// Swift `String.contains` canonical substring search: both sides compare by
/// canonical equivalence, but matches align with Swift `Character` (grapheme
/// cluster) boundaries. Normalize the haystack cluster by cluster so a match
/// ending inside a cluster such as `タ\u{3099}\u{200D}` is rejected.
fn swift_canonical_contains(haystack: &str, needle: &str) -> Result<bool, ConversationError> {
    let mut haystack_nfd = String::new();
    let mut boundaries: Vec<usize> = Vec::new();
    push(&mut boundaries, 0)?;
    let mut grapheme_nfd = String::new();
    for grapheme in haystack.graphemes(true) {
        normalize_nfd_into(grapheme, &mut grapheme_nfd)?;
        push_str(&mut haystack_nfd, &grapheme_nfd)?;
        push(&mut boundaries, haystack_nfd.len())?;
    }
    let mut needle_nfd = String::new();
    normalize_nfd_into(needle, &mut needle_nfd)?;
    if needle_nfd.is_empty() {
        return Ok(true);
    }
    let mut offset = 0usize;
    while offset < haystack_nfd.len() {
        let Some(relative) = haystack_nfd[offset..].find(needle_nfd.as_str()) else {
            break;
        };
        let start = offset + relative;
        let end = start + needle_nfd.len();
        if boundaries.binary_search(&start).is_ok() && boundaries.binary_search(&end).is_ok() {
            return Ok(true);
        }
        let step = haystack_nfd[start..]
            .chars()
            .next()
            .map(|character| character.len_utf8())
            .unwrap_or(1);
        offset = start + step;
    }
    Ok(false)
}

/// Returns true when the prompt should leave the device for an external
/// agent, using the same signals and ordering as the Swift implementation.
pub fn prompt_needs_external_agent(prompt: &str) -> Result<bool, ConversationError> {
    check_input_len(prompt.len())?;
    let normalized = try_swift_lowercased(prompt)?;

    // Swift's `String.contains` uses canonical equivalence at Character
    // (grapheme cluster) boundaries.
    for signal in JAPANESE_SIGNALS {
        if swift_canonical_contains(&normalized, signal)? {
            return Ok(true);
        }
    }

    // Split on Swift Character boundaries: a grapheme is a word character
    // when its first scalar is a letter or number (matching the generated
    // Swift classification tables), otherwise it is a separator.
    let mut current = String::new();
    for grapheme in normalized.graphemes(true) {
        let word_character = first_scalar(grapheme)
            .map(|scalar| is_letter(scalar) || is_number(scalar))
            .unwrap_or(false);
        if word_character {
            push_str(&mut current, grapheme)?;
        } else if !current.is_empty() {
            if is_english_signal(&current) {
                return Ok(true);
            }
            current.clear();
        }
    }
    if !current.is_empty() && is_english_signal(&current) {
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(text: &str) -> bool {
        prompt_needs_external_agent(text).unwrap()
    }

    #[test]
    fn matches_same_japanese_and_english_signals_as_swift() {
        assert!(route("このファイルを開いて"));
        assert!(route("フォルダを整理して"));
        assert!(route("ターミナルを起動"));
        assert!(route("コマンドを実行"));
        assert!(route("実行して"));
        assert!(route("開いて"));
        assert!(route("クリック"));
        assert!(route("操作して"));
        assert!(route("修正して"));
        assert!(route("実装して"));
        assert!(route("テストして"));
        assert!(route("Please RUN this"));
        assert!(route("open the browser"));
        assert!(route("a quick debug session"));
        assert!(route("desktop automation"));
        assert!(!route("latest news"));
        assert!(!route("a contest result"));
        assert!(!route(""));
    }

    #[test]
    fn english_signals_require_complete_words() {
        assert!(route("run"));
        assert!(route("RUN"));
        assert!(route("run,"));
        assert!(route("(test)"));
        assert!(!route("running"));
        assert!(!route("tested"));
        assert!(!route("codec"));
        // '_' is not a letter or number, so it separates words in Swift too.
        assert!(route("my_repo"));
    }

    #[test]
    fn japanese_signals_use_canonical_equivalence() {
        // フォルダ with decomposed ダ (タ + combining dakuten).
        assert!(route("フォルタ\u{3099}を開く"));
        // コマンド with decomposed ド (ト + combining dakuten).
        assert!(route("コマント\u{3099}"));
    }

    #[test]
    fn canonical_contains_respects_character_boundaries() {
        // フォルダ (decomposed タ+U+3099) appears, but the trailing ZWJ makes
        // the last Character タ+U+3099+ZWJ which is not equal to ダ.
        assert!(!route("二テストフォルタ\u{3099}\u{200D}"));
        // Without the ZWJ it matches canonically.
        assert!(route("二テストフォルタ\u{3099}"));
    }

    #[test]
    fn combining_marks_do_not_split_characters() {
        // A naive scalar split would treat U+0301 as a separator and find
        // the word "test"; Swift Character semantics keep one word.
        assert!(!route("test\u{301}"));
        assert!(!route("te\u{301}st"));
        // Whole decomposed kana are one Character and still route.
        assert!(route("ファイルを開いて"));
        assert!(!route("tests"));
    }

    #[test]
    fn rejects_over_limit_input() {
        let huge = "a".repeat(4 * 1024 * 1024 + 1);
        assert_eq!(
            prompt_needs_external_agent(&huge),
            Err(ConversationError::Limit("input bytes"))
        );
    }
}
