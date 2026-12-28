//! Unicode canonical equivalence (NFD) for Swift-compatible string equality,
//! substring search and dictionary lookup.
//!
//! Swift compares `String` values, dictionary keys and `contains` operands by
//! Unicode canonical equivalence: `が` equals `か\u{3099}`, `é` equals
//! `e\u{301}`, and Hangul syllables equal their jamo decomposition. Rust's
//! `str`/`String` compare scalars, so kernels that mirror Swift dictionary or
//! substring behaviour normalize both sides to NFD before comparing.

use crate::alloc::{push as push_value, push_char, reserve_string};
use crate::canonical_tables::{CCC_RANGES, DECOMP_DATA, DECOMP_KEYS, DECOMP_OFFSETS};
use crate::limits::ConversationError;

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

fn combining_class(character: char) -> u8 {
    let value = character as u32;
    let mut low = 0usize;
    let mut high = CCC_RANGES.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let (start, end, class) = CCC_RANGES[middle];
        if value < start {
            high = middle;
        } else if value > end {
            low = middle + 1;
        } else {
            return class;
        }
    }
    0
}

fn decomposition(value: u32) -> Option<&'static [u32]> {
    let mut low = 0usize;
    let mut high = DECOMP_KEYS.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let key = DECOMP_KEYS[middle];
        if value < key {
            high = middle;
        } else if value > key {
            low = middle + 1;
        } else {
            let start = DECOMP_OFFSETS[middle] as usize;
            let end = DECOMP_OFFSETS[middle + 1] as usize;
            return Some(&DECOMP_DATA[start..end]);
        }
    }
    None
}

fn decompose_into(character: char, out: &mut Vec<char>) -> Result<(), ConversationError> {
    let value = character as u32;
    if (S_BASE..S_BASE + S_COUNT).contains(&value) {
        let index = value - S_BASE;
        let leading = L_BASE + index / N_COUNT;
        let vowel = V_BASE + (index % N_COUNT) / T_COUNT;
        let trailing = T_BASE + index % T_COUNT;
        push_value(out, char::from_u32(leading).ok_or(ConversationError::InvalidArgument)?)?;
        push_value(out, char::from_u32(vowel).ok_or(ConversationError::InvalidArgument)?)?;
        if trailing != T_BASE {
            push_value(out, char::from_u32(trailing).ok_or(ConversationError::InvalidArgument)?)?;
        }
        return Ok(());
    }
    if let Some(mapping) = decomposition(value) {
        for &mapped in mapping {
            push_value(out, char::from_u32(mapped).ok_or(ConversationError::InvalidArgument)?)?;
        }
        return Ok(());
    }
    push_value(out, character)
}

/// Stably orders one run of non-starters by canonical combining class using a
/// counting sort (Unicode combining classes are 1...255).
fn order_marks(marks: &mut [char], scratch: &mut Vec<char>) -> Result<(), ConversationError> {
    let mut counts = [0usize; 256];
    for &character in marks.iter() {
        counts[combining_class(character) as usize] += 1;
    }
    let mut next = [0usize; 256];
    let mut total = 0usize;
    for class in 0..256 {
        next[class] = total;
        total += counts[class];
    }
    scratch.clear();
    scratch.try_reserve_exact(marks.len()).map_err(|_| ConversationError::Allocation)?;
    for _ in 0..marks.len() {
        scratch.push('\0');
    }
    for &character in marks.iter() {
        let class = combining_class(character) as usize;
        scratch[next[class]] = character;
        next[class] += 1;
    }
    marks.copy_from_slice(scratch);
    Ok(())
}

fn canonical_order(characters: &mut Vec<char>) -> Result<(), ConversationError> {
    let mut scratch: Vec<char> = Vec::new();
    let length = characters.len();
    let mut index = 0usize;
    while index < length {
        if combining_class(characters[index]) == 0 {
            index += 1;
            let start = index;
            while index < length && combining_class(characters[index]) != 0 {
                index += 1;
            }
            if index - start > 1 {
                order_marks(&mut characters[start..index], &mut scratch)?;
            }
        } else {
            let start = index;
            while index < length && combining_class(characters[index]) != 0 {
                index += 1;
            }
            if index - start > 1 {
                order_marks(&mut characters[start..index], &mut scratch)?;
            }
        }
    }
    Ok(())
}

/// Replaces `out` with the NFD (canonical decomposition + canonical ordering)
/// form of `text`. Returns `Allocation` if any buffer cannot grow.
pub fn normalize_nfd_into(text: &str, out: &mut String) -> Result<(), ConversationError> {
    out.clear();
    if text.is_ascii() {
        return crate::alloc::push_str(out, text);
    }
    let mut characters: Vec<char> = Vec::new();
    characters.try_reserve(text.chars().count()).map_err(|_| ConversationError::Allocation)?;
    for character in text.chars() {
        decompose_into(character, &mut characters)?;
    }
    canonical_order(&mut characters)?;
    reserve_string(out, characters.len())?;
    for character in characters {
        push_char(out, character)?;
    }
    Ok(())
}

/// Returns the NFD form of `text` in a freshly allocated string.
#[cfg(test)]
pub fn normalize_nfd(text: &str) -> Result<String, ConversationError> {
    let mut out = String::new();
    normalize_nfd_into(text, &mut out)?;
    Ok(out)
}

/// Swift `String` equality (Unicode canonical equivalence) for two values that
/// are already known to be valid UTF-8.
#[cfg(test)]
pub fn canonical_equal(left: &str, right: &str) -> Result<bool, ConversationError> {
    if left == right {
        return Ok(true);
    }
    let left_nfd = normalize_nfd(left)?;
    let right_nfd = normalize_nfd(right)?;
    Ok(left_nfd == right_nfd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_kana_latin_and_hangul_like_swift() {
        assert_eq!(normalize_nfd("が").unwrap(), "か\u{3099}");
        assert_eq!(normalize_nfd("か\u{3099}").unwrap(), "か\u{3099}");
        assert_eq!(normalize_nfd("é").unwrap(), "e\u{301}");
        assert_eq!(normalize_nfd("e\u{301}").unwrap(), "e\u{301}");
        assert_eq!(normalize_nfd("ガ").unwrap(), "カ\u{3099}");
        assert_eq!(normalize_nfd("각").unwrap(), "\u{1100}\u{1161}\u{11A8}");
        assert_eq!(normalize_nfd("가").unwrap(), "\u{1100}\u{1161}");
        assert!(canonical_equal("が", "か\u{3099}").unwrap());
        assert!(canonical_equal("é", "e\u{301}").unwrap());
        assert!(canonical_equal("각", "\u{1100}\u{1161}\u{11A8}").unwrap());
        assert!(!canonical_equal("が", "か").unwrap());
        assert!(canonical_equal("abc", "abc").unwrap());
    }

    #[test]
    fn orders_combining_marks_by_class_but_not_before_starters() {
        // U+031B (ccc 216) and U+0301 (ccc 230) reorder in NFD.
        let ordered = normalize_nfd("o\u{301}\u{31B}").unwrap();
        assert_eq!(ordered, "o\u{31B}\u{301}");
        // A starter acts as a barrier.
        let separated = normalize_nfd("a\u{301}b\u{31B}").unwrap();
        assert_eq!(separated, "a\u{301}b\u{31B}");
    }

    #[test]
    fn ascii_fast_path_and_empty_string() {
        assert_eq!(normalize_nfd("").unwrap(), "");
        assert_eq!(normalize_nfd("plain ASCII 123").unwrap(), "plain ASCII 123");
    }
}
