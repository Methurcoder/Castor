//! Incremental sentence extractor matching `OllamaStreamingSentenceExtractor`
//! in CastorCore.
//!
//! The extractor keeps the pending, not-yet-emitted text in one state value
//! behind a C handle. Terminators are `.`, `!`, `?`, `。`, `！`, `？`; a period
//! between readable characters (letters/numbers in Swift's Character tables)
//! or at the end after a number is withheld until more text arrives. Closing
//! quotes/brackets present in the buffer are absorbed into the sentence, and
//! emitted sentences are trimmed with Foundation's whitespacesAndNewlines set.

use unicode_segmentation::UnicodeSegmentation;

use crate::alloc::{push, push_str, reserve, reserve_string};
use crate::limits::{check_input_len, ConversationError};
use crate::text::{first_scalar, is_letter, is_number, trim_swift_whitespace_and_newlines};

fn is_terminator(grapheme: &str) -> bool {
    matches!(grapheme, "." | "!" | "?" | "。" | "！" | "？")
}

fn is_closing(grapheme: &str) -> bool {
    matches!(grapheme, "\"" | "'" | "”" | "’" | "」" | "』" | "）" | ")" | "]" | "】")
}

fn is_readable(grapheme: &str) -> bool {
    first_scalar(grapheme)
        .map(|scalar| is_letter(scalar) || is_number(scalar))
        .unwrap_or(false)
}

#[derive(Debug, Clone)]
pub struct SentenceStream {
    pending: String,
}

impl SentenceStream {
    pub fn new(initial: &str) -> Result<Self, ConversationError> {
        check_input_len(initial.len())?;
        let mut pending = String::new();
        push_str(&mut pending, initial)?;
        Ok(Self { pending })
    }

    pub fn pending(&self) -> &str {
        &self.pending
    }

    fn is_sentence_ending(items: &[(usize, &str)], position: usize, start: usize) -> bool {
        let grapheme = items[position].1;
        if grapheme != "." {
            return true;
        }
        let previous = if position > start { Some(items[position - 1].1) } else { None };
        let next = if position + 1 < items.len() { Some(items[position + 1].1) } else { None };
        match next {
            // At the end of the buffer only a preceding Number withholds the
            // period (it could still become a decimal point); a preceding
            // letter does not.
            None => !previous
                .and_then(first_scalar)
                .map(is_number)
                .unwrap_or(false),
            Some(next) => {
                let embedded = previous.map(is_readable).unwrap_or(false) && is_readable(next);
                !embedded
            }
        }
    }

    /// Appends streamed text and returns newly complete sentences in order.
    pub fn append(&mut self, delta: &str) -> Result<Vec<String>, ConversationError> {
        check_input_len(delta.len())?;
        let mut emitted: Vec<String> = Vec::new();
        if delta.is_empty() {
            return Ok(emitted);
        }
        reserve_string(&mut self.pending, delta.len())?;
        self.pending.push_str(delta);

        let items: Vec<(usize, &str)> = {
            let mut collected: Vec<(usize, &str)> = Vec::new();
            let count = self.pending.grapheme_indices(true).count();
            reserve(&mut collected, count)?;
            for item in self.pending.grapheme_indices(true) {
                collected.push(item);
            }
            collected
        };
        if items.is_empty() {
            return Ok(emitted);
        }

        let mut start = 0usize;
        let mut search = 0usize;
        while search < items.len() {
            let grapheme = items[search].1;
            if is_terminator(grapheme) && Self::is_sentence_ending(&items, search, start) {
                let mut boundary = search + 1;
                while boundary < items.len() && is_closing(items[boundary].1) {
                    boundary += 1;
                }
                let sentence_start = items[start].0;
                let sentence_end = if boundary < items.len() {
                    items[boundary].0
                } else {
                    self.pending.len()
                };
                let trimmed = trim_swift_whitespace_and_newlines(&self.pending[sentence_start..sentence_end]);
                if !trimmed.is_empty() {
                    let mut sentence = String::new();
                    push_str(&mut sentence, trimmed)?;
                    push(&mut emitted, sentence)?;
                }
                start = boundary;
                search = boundary;
                continue;
            }
            search += 1;
        }

        if start > 0 {
            let remainder_start = if start < items.len() {
                items[start].0
            } else {
                self.pending.len()
            };
            let remainder = &self.pending[remainder_start..];
            let mut next = String::new();
            push_str(&mut next, remainder)?;
            self.pending = next;
        }
        Ok(emitted)
    }

    /// Flushes any trailing incomplete text as the final sentence.
    pub fn flush(&mut self) -> Result<Option<String>, ConversationError> {
        let trimmed = trim_swift_whitespace_and_newlines(&self.pending);
        if trimmed.is_empty() {
            self.pending.clear();
            return Ok(None);
        }
        let mut out = String::new();
        push_str(&mut out, trimmed)?;
        self.pending.clear();
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_sentences_incrementally_and_withholds_ambiguous_periods() {
        let mut stream = SentenceStream::new("").unwrap();
        assert!(stream.append("Hello").unwrap().is_empty());
        assert_eq!(stream.append(" there.").unwrap(), vec!["Hello there."]);
        assert_eq!(stream.append(" Next.").unwrap(), vec!["Next."]);

        let mut decimal = SentenceStream::new("").unwrap();
        assert!(decimal.append("Version 3").unwrap().is_empty());
        assert!(decimal.append(".").unwrap().is_empty());
        assert_eq!(decimal.append("14 is ready.").unwrap(), vec!["Version 3.14 is ready."]);

        let mut cost = SentenceStream::new("").unwrap();
        assert!(cost.append("It costs 5").unwrap().is_empty());
        assert!(cost.append(".").unwrap().is_empty());
        assert_eq!(cost.append(" Okay").unwrap(), vec!["It costs 5."]);

        let mut japanese = SentenceStream::new("").unwrap();
        assert_eq!(japanese.append("こんにちは。").unwrap(), vec!["こんにちは。"]);
    }

    #[test]
    fn absorbs_closing_quotes_and_trims_like_swift() {
        let mut stream = SentenceStream::new("").unwrap();
        let emitted = stream.append("She said, \"Give me a moment.\" Then she smiled!").unwrap();
        assert_eq!(emitted, vec!["She said, \"Give me a moment.\"", "Then she smiled!"]);
        let remainder = stream.flush().unwrap();
        assert_eq!(remainder, None);

        let mut stream = SentenceStream::new("  pre").unwrap();
        assert_eq!(stream.flush().unwrap().as_deref(), Some("pre"));
        assert_eq!(stream.flush().unwrap(), None);
    }

    #[test]
    fn cjk_numerals_and_combining_marks_affect_period_rules() {
        // Swift Character.isNumber includes CJK numerals, so "一." at buffer
        // end is withheld, while "a." is not.
        let mut cjk = SentenceStream::new("").unwrap();
        assert!(cjk.append("一.").unwrap().is_empty());
        assert_eq!(cjk.append(" ").unwrap(), vec!["一."]);
        let mut letter = SentenceStream::new("").unwrap();
        assert_eq!(letter.append("a.").unwrap(), vec!["a."]);

        // 'é' as e + combining acute is one readable Character; a period
        // followed by a space is still a sentence end.
        let mut combined = SentenceStream::new("").unwrap();
        assert_eq!(combined.append("e\u{301}. ").unwrap(), vec!["e\u{301}."]);
        let mut embedded = SentenceStream::new("").unwrap();
        assert!(embedded.append("e\u{301}.x").unwrap().is_empty());
    }

    #[test]
    fn rejects_over_limit_delta_without_changing_state() {
        let mut stream = SentenceStream::new("pending").unwrap();
        let huge = "a".repeat(4 * 1024 * 1024 + 1);
        assert!(matches!(stream.append(&huge), Err(ConversationError::Limit(_))));
        assert_eq!(stream.pending(), "pending");
    }
}
