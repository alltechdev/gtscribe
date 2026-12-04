//! One call that turns a finished raw transcript into readable text.

use std::sync::OnceLock;

/// Add punctuation and capitalization to a finished transcript.
///
/// Text that already carries punctuation, line breaks or protected spans
/// (inline code, URLs, email addresses, decimals) is only capitalized. The
/// punctuated result is used only if it contains exactly the recognized
/// words in the same order; otherwise the capitalized text is returned.
pub fn auto_format(raw: &str) -> String {
    static MODEL: OnceLock<gtscribe_punct::Model> = OnceLock::new();
    let plain = gtscribe_text::format(raw, gtscribe_text::Format::default());
    if raw.contains(['.', '?', '!', ',', ';', ':', '\n']) || gtscribe_text::has_protected_span(raw) {
        return plain;
    }
    let punctuated = MODEL.get_or_init(gtscribe_punct::english).punctuate(raw);
    let formatted = gtscribe_text::format(&punctuated, gtscribe_text::Format::default());
    if gtscribe_text::word_signature(&formatted) == gtscribe_text::word_signature(raw) {
        formatted
    } else {
        plain
    }
}

/// [`auto_format`], then the safe grammar fixes of `gtscribe-grammar`
/// ("they was" becomes "they were"). Unlike [`auto_format`] this can change
/// words; numbers, negations, names and protected spans never change.
pub fn auto_format_corrected(raw: &str) -> String {
    gtscribe_grammar::correct(&auto_format(raw)).0
}

#[cfg(test)]
mod tests {
    use super::{auto_format, auto_format_corrected};
    use gtscribe_text::word_signature;

    #[test]
    fn punctuates_plain_dictation() {
        assert_eq!(auto_format("what time is it i think we should leave now"), "What time is it? I think we should leave now.");
        assert_eq!(auto_format(""), "");
    }

    #[test]
    fn grammar_is_fixed_after_punctuation() {
        assert_eq!(auto_format_corrected("they was late and i have went home"), "They were late and I have gone home.");
        assert_eq!(auto_format_corrected("it costs 3.50 today"), auto_format("it costs 3.50 today"));
    }

    #[test]
    fn leaves_structured_or_punctuated_text_to_the_formatter() {
        for raw in ["hello. how are you", "mail me at john@example.com today", "open www.example.com now", "it costs 3.50 today", "line one\nline two", "use `git push` now"] {
            let out = auto_format(raw);
            assert_eq!(out, gtscribe_text::format(raw, gtscribe_text::Format::default()), "{raw}");
        }
    }

    #[test]
    fn never_changes_the_words() {
        let mut seed = 0x1357_9bdf_2468_ace0u64;
        let vocabulary = ["i", "you", "what", "is", "the", "and", "NASA", "don't", "école", "x", "42", "why", "ß", "ok", "McDonald's", "e-mail"];
        for _ in 0..3000 {
            let mut words = Vec::new();
            for _ in 0..1 + seed % 25 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                words.push(vocabulary[(seed % vocabulary.len() as u64) as usize]);
            }
            let raw = words.join(" ");
            assert_eq!(word_signature(&auto_format(&raw)), word_signature(&raw), "{raw}");
        }
    }
}
