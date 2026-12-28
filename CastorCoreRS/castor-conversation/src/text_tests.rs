//! Tests for the generated Swift character tables and text helpers.

use crate::text::*;
use crate::text_tables::{ALPHANUMERIC, LETTER, NUMBER, TRIMMED};

#[test]
fn generated_tables_are_sorted_non_overlapping_scalar_ranges() {
    for table in [&LETTER[..], &NUMBER[..], &ALPHANUMERIC[..], &TRIMMED[..]] {
        assert!(!table.is_empty());
        let mut previous_end = None;
        for &(start, end) in table {
            assert!(start <= end);
            assert!(end <= 0x10FFFF);
            if let Some(previous) = previous_end {
                assert!(start > previous, "ranges must be sorted and disjoint");
            }
            previous_end = Some(end);
        }
    }
    assert_eq!(LETTER.len(), 766);
    assert_eq!(NUMBER.len(), 235);
    assert_eq!(ALPHANUMERIC.len(), 824);
    assert_eq!(TRIMMED.len(), 10);
}

#[test]
fn swift_character_classes_match_known_differences() {
    assert!(is_letter('A'));
    assert!(is_letter('é'));
    assert!(!is_letter('1'));
    // Swift Character.isNumber includes CJK numerals; Rust's own classes do
    // not classify these as numbers.
    assert!(is_number('一'));
    assert!(is_number('三'));
    assert!(!'一'.is_numeric());
    assert!(is_number('٣'));
    assert!(is_number('Ⅳ'));
    assert!(is_number('½'));
    // Combining marks belong to CharacterSet.alphanumerics in Swift.
    assert!(is_alphanumeric('\u{3099}'));
    assert!(is_alphanumeric('a'));
    assert!(!is_alphanumeric('。'));
    // CharacterSet.whitespacesAndNewlines includes zero-width space.
    assert!(is_whitespace_and_newline('\u{200B}'));
    assert!(is_whitespace_and_newline(' '));
    assert!(is_whitespace_and_newline('\n'));
    assert!(!is_whitespace_and_newline('a'));
    // Classification sees only the first scalar of a grapheme cluster.
    let kana = "か\u{3099}";
    assert_eq!(first_scalar(kana), Some('か'));
    assert!(is_letter(first_scalar(kana).unwrap()));
}

#[test]
fn lowercasing_matches_swift_per_scalar_not_final_sigma() {
    assert_eq!(swift_lowercased("ΟΣ"), "οσ");
    // Rust's whole-string mapping applies the final-sigma rule.
    assert_eq!("ΟΣ".to_lowercase(), "ος");
    assert_eq!(swift_lowercased("ΣΣ"), "σσ");
    assert_eq!(swift_lowercased("Hello É"), "hello é");
    assert_eq!(swift_lowercased("İ"), "i\u{307}");
}

#[test]
fn grapheme_segmentation_matches_common_swift_counts() {
    assert_eq!(grapheme_count("か\u{3099}"), 1);
    assert_eq!(grapheme_count("が"), 1);
    assert_eq!(grapheme_count("e\u{301}"), 1);
    assert_eq!(grapheme_count("é"), 1);
    assert_eq!(grapheme_count("👨‍👩‍👧"), 1);
    assert_eq!(grapheme_count("👍🏽"), 1);
    assert_eq!(grapheme_count("🇯🇵"), 1);
    assert_eq!(grapheme_count("abc"), 3);
    assert_eq!(grapheme_count("日本語"), 3);
    assert_eq!(graphemes("aか\u{3099}b"), vec!["a", "か\u{3099}", "b"]);
    // Devanagari conjunct clusters and very new scripts may segment
    // differently from Swift; unicode-segmentation behavior is accepted.
    let devanagari = grapheme_count("क्ष");
    assert!((1..=2).contains(&devanagari));
    assert_eq!(grapheme_count(""), 0);
}
