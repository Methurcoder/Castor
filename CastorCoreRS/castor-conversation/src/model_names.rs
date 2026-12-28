//! Model parameter-scale parser matching `OllamaModel.parameterScale` on Mac.
//!
//! The Swift implementation uses `NSRegularExpression` (ICU) with:
//!
//! ```text
//! (?i)(?<![a-z0-9.])([0-9]+(?:\.[0-9]+)?)\s*([bmt])(?=$|[^a-z0-9])
//! ```
//!
//! ICU's `(?i)` case-closes `[a-z]` to `A-Z`, U+212A KELVIN SIGN and U+017F
//! LATIN SMALL LETTER LONG S, so the same two scalars appear in the negative
//! lookbehind, the unit match and the trailing `[^a-z0-9]` check. `\s` is the
//! 25-scalar ICU whitespace set (including U+3000 IDEOGRAPHIC SPACE), and `$`
//! also matches before a final line terminator; in this pattern the
//! `[^a-z0-9]` alternative already accepts every non-alphanumeric scalar, so
//! the lookahead reduces to "end of input or next scalar outside the closed
//! `[a-z0-9]` set". The regular expression is hand-written here (no regex
//! crate) and keeps ICU's first-match and greedy-number behaviour.

use crate::alloc::{push as push_value, push_char, push_str, reserve_exact, reserve_string};
use crate::limits::{check_input_len, ConversationError};

/// Result of parsing one model name or reported parameter size.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelScale {
    /// Matched original number text plus the uppercased unit (`7B`, `1.5M`).
    pub label: String,
    /// Parameter count in billions.
    pub billions: f64,
}

fn is_ascii_digit(character: char) -> bool {
    character.is_ascii_digit()
}

/// Scalars matched by ICU `(?i)[a-z]`: ASCII letters plus Kelvin sign and
/// long s.
fn is_case_insensitive_ascii_letter(character: char) -> bool {
    character.is_ascii_lowercase()
        || character.is_ascii_uppercase()
        || character == '\u{212A}'
        || character == '\u{017F}'
}

fn is_word_class(character: char) -> bool {
    is_ascii_digit(character) || is_case_insensitive_ascii_letter(character)
}

/// Scalars matched by ICU `\s`.
fn is_icu_whitespace(character: char) -> bool {
    matches!(
        character as u32,
        0x0009..=0x000D
            | 0x0020
            | 0x0085
            | 0x00A0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
    )
}

/// Returns the ASCII unit letter (`b`, `m` or `t`) if `character` matches
/// `(?i)[bmt]`. The only non-ASCII simple case-fold equivalents of ASCII
/// letters are Kelvin K and long s, neither of which folds to b/m/t, so the
/// set is just ASCII letters.
fn unit_letter(character: char) -> Option<char> {
    match character {
        'b' | 'B' => Some('b'),
        'm' | 'M' => Some('m'),
        't' | 'T' => Some('t'),
        _ => None,
    }
}

/// Parses the first ICU-regex match in `text`. Invalid UTF-8 bytes cannot come
/// from a Swift `String` but are rejected as `Malformed`.
pub fn parameter_scale_text(text: &str) -> Result<Option<ModelScale>, ConversationError> {
    check_input_len(text.len())?;
    let mut scalars: Vec<char> = Vec::new();
    reserve_exact(&mut scalars, text.chars().count())?;
    for character in text.chars() {
        push_value(&mut scalars, character)?;
    }
    let length = scalars.len();
    let mut start = 0usize;
    while start < length {
        // Negative lookbehind: previous scalar must not be [a-z0-9.] under (?i).
        let lookbehind_ok = start == 0
            || (!is_word_class(scalars[start - 1]) && scalars[start - 1] != '.');
        if lookbehind_ok && is_ascii_digit(scalars[start]) {
            // Greedy [0-9]+.
            let mut number_end = start;
            while number_end < length && is_ascii_digit(scalars[number_end]) {
                number_end += 1;
            }
            // Optional (?:\.[0-9]+)? — only consumed when a digit follows '.'.
            let mut fraction_end = number_end;
            if fraction_end + 1 < length
                && scalars[fraction_end] == '.'
                && is_ascii_digit(scalars[fraction_end + 1])
            {
                fraction_end += 1;
                while fraction_end < length && is_ascii_digit(scalars[fraction_end]) {
                    fraction_end += 1;
                }
            }
            // Greedy \s*.
            let mut unit_index = fraction_end;
            while unit_index < length && is_icu_whitespace(scalars[unit_index]) {
                unit_index += 1;
            }
            if unit_index < length {
                if let Some(unit) = unit_letter(scalars[unit_index]) {
                    // Lookahead (?=$|[^a-z0-9]): end or next scalar outside the
                    // case-insensitive [a-z0-9] set.
                    let lookahead_ok = unit_index + 1 == length
                        || !is_word_class(scalars[unit_index + 1]);
                    if lookahead_ok {
                        let mut number_text = String::new();
                        reserve_string(&mut number_text, fraction_end - start)?;
                        for &character in &scalars[start..fraction_end] {
                            push_char(&mut number_text, character)?;
                        }
                        let parsed = match number_text.parse::<f64>() {
                            Ok(value) => value,
                            Err(_) => return Ok(None),
                        };
                        // Swift: guard number.isFinite, number > 0 else return nil.
                        if !parsed.is_finite() || parsed <= 0.0 {
                            return Ok(None);
                        }
                        let multiplier = match unit {
                            'm' => 0.001,
                            't' => 1_000.0,
                            _ => 1.0,
                        };
                        let mut label = String::new();
                        push_str(&mut label, &number_text)?;
                        let upper = match unit {
                            'b' => "B",
                            'm' => "M",
                            _ => "T",
                        };
                        push_str(&mut label, upper)?;
                        return Ok(Some(ModelScale {
                            label,
                            billions: parsed * multiplier,
                        }));
                    }
                }
            }
        }
        start += 1;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scale(text: &str) -> Option<(String, f64)> {
        parameter_scale_text(text).unwrap().map(|value| (value.label, value.billions))
    }

    #[test]
    fn matches_swift_examples_and_boundaries() {
        assert_eq!(scale("qwen2.5:0.5b"), Some(("0.5B".into(), 0.5)));
        assert_eq!(scale("model-270M"), Some(("270M".into(), 0.27)));
        assert_eq!(scale("model-3b-instruct"), Some(("3B".into(), 3.0)));
        assert_eq!(scale("model-6.9B"), Some(("6.9B".into(), 6.9)));
        assert_eq!(scale("model-7B"), Some(("7B".into(), 7.0)));
        assert_eq!(scale("model-8b-Q4_K_M"), Some(("8B".into(), 8.0)));
        assert_eq!(scale("model-30B-A3B"), Some(("30B".into(), 30.0)));
        assert_eq!(scale("model-1T"), Some(("1T".into(), 1000.0)));
        assert_eq!(scale("model-3.5m"), Some(("3.5M".into(), 0.0035)));
    }

    #[test]
    fn rejects_versions_quantization_and_active_counts() {
        for text in ["qwen2.5:latest", "model-4bit", "model-Q4_K_M", "model-A3B", "model-0B", "b"] {
            assert_eq!(scale(text), None, "{text}");
        }
    }

    #[test]
    fn icu_case_folding_and_lookbehind_cover_kelvin_and_long_s() {
        // K (U+212A) and long s (U+017F) count in [a-z] under (?i).
        assert_eq!(scale("K7B"), None);
        assert_eq!(scale("\u{017F}7B"), None);
        assert_eq!(scale("7BK"), None);
        assert_eq!(scale("7B\u{017F}"), None);
        assert_eq!(scale("a7B"), None);
        assert_eq!(scale("K7b"), None);
        assert_eq!(scale("K7b 8b"), Some(("8B".into(), 8.0)));
        // Fullwidth digits are not in [0-9], so the ASCII 7 starts a match.
        assert_eq!(scale("\u{FF10}7b"), Some(("7B".into(), 7.0)));
        assert_eq!(scale("7b\u{FF11}"), Some(("7B".into(), 7.0)));
        // Lookbehind excludes '.', 'a-z', '0-9' and their case closure only.
        assert_eq!(scale(".7b"), None);
        assert_eq!(scale("_7b"), Some(("7B".into(), 7.0)));
    }

    #[test]
    fn icu_whitespace_and_dollar_before_newline() {
        for space in [" ", "\t", "\n", "\r", "\u{000B}", "\u{000C}", "\u{0085}", "\u{00A0}", "\u{1680}",
                      "\u{2000}", "\u{200A}", "\u{2028}", "\u{2029}", "\u{202F}", "\u{205F}", "\u{3000}"] {
            let text = format!("7{space}b");
            assert!(parameter_scale_text(&text).unwrap().is_some(), "{space:?}");
        }
        // U+200B is not ICU \s.
        assert_eq!(scale("7\u{200B}b"), None);
        // Trailing newline is accepted (both $ and [^a-z0-9]).
        assert_eq!(scale("7b\n"), Some(("7B".into(), 7.0)));
        // First regex match wins even if its number is zero or non-finite.
        assert_eq!(scale("0b 7b"), None);
        let huge = format!("{}b 7b", "9".repeat(400));
        assert_eq!(scale(&huge), None);
        // "7 . 5b" skips the broken first number and matches 5b.
        assert_eq!(scale("7 . 5b"), Some(("5B".into(), 5.0)));
    }

    #[test]
    fn rejects_over_limit_input() {
        let huge = "a".repeat(4 * 1024 * 1024 + 1);
        assert_eq!(
            parameter_scale_text(&huge),
            Err(ConversationError::Limit("input bytes"))
        );
    }
}
