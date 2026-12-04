//! One call that turns a finished raw transcript into readable text.

use std::sync::OnceLock;

/// Add punctuation and capitalization to a finished transcript.
///
/// Text that already carries punctuation, line breaks or protected spans
/// (inline code, URLs, email addresses, decimals) is only capitalized. The
/// punctuated result is used only if it contains exactly the recognized
/// words in the same order; otherwise the capitalized text is returned.
pub fn auto_format(raw: &str) -> String {
    auto_format_timed(raw, &[])
}

/// [`auto_format`] for live speech: `pauses` holds the silence in seconds
/// after each whitespace-separated word of `raw` (0 for none or unknown;
/// it may be shorter than the text), from [`LivePunctuator::pause`] or the
/// application's own timing. A pause makes a sentence end or a comma after
/// that word more likely.
pub fn auto_format_timed(raw: &str, pauses: &[f32]) -> String {
    let plain = gtscribe_text::format(raw, gtscribe_text::Format::default());
    if left_alone(raw) {
        return plain;
    }
    let punctuated = model().punctuate_timed(raw, Some(pauses));
    let formatted = interjection_commas(&gtscribe_text::format(&punctuated, gtscribe_text::Format::default()));
    if gtscribe_text::word_signature(&formatted) == gtscribe_text::word_signature(raw) {
        formatted
    } else {
        plain
    }
}

/// True if the text is only capitalized, not punctuated: the recognizer
/// already punctuated it, or it holds inline code, a URL or an email
/// address. Numbers do not count: a `.`, `,` or `:` between two digits
/// (`3.50`, `3,000`, `6:00`) is part of the number.
fn left_alone(raw: &str) -> bool {
    let b = raw.as_bytes();
    let in_number = |i: usize| i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(u8::is_ascii_digit);
    let mut without_numbers = String::with_capacity(raw.len());
    for (i, c) in raw.char_indices() {
        match c {
            '.' | ',' | ':' if in_number(i) => {}
            '.' | '?' | '!' | ';' | ',' | ':' | '\n' => return true,
            c => without_numbers.push(c),
        }
    }
    gtscribe_text::has_protected_span(&without_numbers)
}

/// Interjections that are always set off when they open a sentence.
const INTERJECTIONS: &[&str] = &["yeah", "nah", "ugh", "wow", "yep", "nope", "hmm", "um", "uh"];
/// "Hey" is set off only before these, so "hey siri set a timer" is left alone.
const AFTER_HEY: &[&str] =
    &["what", "what's", "how", "how's", "are", "is", "can", "do", "did", "i", "you", "where", "when", "why", "guys"];

/// "Yeah I'm leaving." becomes "Yeah, I'm leaving.": a comma after an
/// interjection that opens a sentence and is followed by more words.
fn interjection_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut sentence_start = true;
    let mut rest = text;
    while !rest.is_empty() {
        let word_len = rest.find(|c: char| !(c.is_alphanumeric() || c == '\'')).unwrap_or(rest.len());
        if word_len == 0 {
            let c = rest.chars().next().unwrap();
            if matches!(c, '.' | '?' | '!' | '\n') {
                sentence_start = true;
            } else if !c.is_whitespace() {
                sentence_start = false;
            }
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let (word, tail) = rest.split_at(word_len);
        out.push_str(word);
        if sentence_start && tail.starts_with(' ') {
            let lower = word.to_lowercase();
            let next = tail[1..].split(|c: char| !(c.is_alphanumeric() || c == '\'')).next().unwrap_or("").to_lowercase();
            if !next.is_empty() && (INTERJECTIONS.contains(&lower.as_str()) || (lower == "hey" && AFTER_HEY.contains(&next.as_str()))) {
                out.push(',');
            }
        }
        sentence_start = false;
        rest = tail;
    }
    out
}

/// [`auto_format`], then the safe grammar fixes of `gtscribe-grammar`
/// ("they was" becomes "they were"). Unlike [`auto_format`] this can change
/// words; numbers, negations, names and protected spans never change.
pub fn auto_format_corrected(raw: &str) -> String {
    gtscribe_grammar::correct(&auto_format(raw)).0
}

fn model() -> &'static gtscribe_punct::Model {
    static MODEL: OnceLock<gtscribe_punct::Model> = OnceLock::new();
    MODEL.get_or_init(gtscribe_punct::english)
}

/// Words at the end of a partial result that get no punctuation yet: the
/// model has seen nothing after them, so its guesses there flip as the
/// speaker goes on.
pub const LIVE_HOLD_WORDS: usize = 4;

/// Punctuation for partial results that does not flicker.
///
/// Feed every partial to [`LivePunctuator::partial`] and the final text to
/// [`LivePunctuator::finish`]. A mark is shown only once at least
/// [`LIVE_HOLD_WORDS`] words follow it, and once shown it stays as long as
/// the recognizer keeps the words around it; when it revises them, the marks
/// after the revised point are decided again. The last words are only
/// capitalized, so the text never ends in a period that the next partial
/// takes back. Words are never changed, as with [`auto_format`].
#[derive(Debug, Clone)]
pub struct LivePunctuator {
    words: Vec<String>,
    marks: Vec<gtscribe_punct::Mark>,
    /// Silence in seconds after each of `words`.
    pauses: Vec<f32>,
    hold: usize,
}

impl Default for LivePunctuator {
    fn default() -> Self {
        Self::with_hold(LIVE_HOLD_WORDS)
    }
}

impl LivePunctuator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Hold back marks on the last `hold` words instead of
    /// [`LIVE_HOLD_WORDS`] (at least 1).
    pub fn with_hold(hold: usize) -> Self {
        LivePunctuator { words: Vec::new(), marks: Vec::new(), pauses: Vec::new(), hold: hold.max(1) }
    }

    /// The speaker paused for `seconds` and has gone on: the pause follows
    /// the last word of the latest partial result. Call it when
    /// `gtscribe_core::PauseDetector` reports a pause, fed the same audio
    /// as the session.
    pub fn pause(&mut self, seconds: f32) {
        if let Some(last) = self.pauses.last_mut() {
            *last = last.max(seconds);
        }
    }

    /// Text to show for this partial result.
    pub fn partial(&mut self, raw: &str) -> String {
        use gtscribe_punct::Mark;
        let plain = gtscribe_text::format(raw, gtscribe_text::Format::default());
        if left_alone(raw) {
            self.words.clear();
            self.marks.clear();
            self.pauses.clear();
            return plain;
        }
        let words: Vec<String> = raw.split_whitespace().map(str::to_lowercase).collect();
        // The mark after word i depends on the word after it, so it is kept
        // only while words 0..=i+1 are unchanged.
        let same = self.words.iter().zip(&words).take_while(|(a, b)| a == b).count();
        self.marks.truncate(same.saturating_sub(1));
        // A pause stays with its word while the words up to it are kept.
        self.pauses.truncate(same);
        self.pauses.resize(words.len(), 0.0);
        let settled = words.len().saturating_sub(self.hold);
        if settled > self.marks.len() {
            let refs: Vec<&str> = words.iter().map(String::as_str).collect();
            let predicted = model().predict_timed(&refs, Some(&self.pauses));
            self.marks.extend_from_slice(&predicted[self.marks.len()..settled]);
        }
        self.words = words;
        let mut out = String::with_capacity(raw.len() + 8);
        for (i, word) in raw.split_whitespace().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            out.push_str(word);
            match self.marks.get(i) {
                Some(Mark::Comma) => out.push(','),
                Some(Mark::Period) => out.push('.'),
                Some(Mark::Question) => out.push('?'),
                _ => {}
            }
        }
        let formatted = interjection_commas(&gtscribe_text::format(&out, gtscribe_text::Format::default()));
        if gtscribe_text::word_signature(&formatted) == gtscribe_text::word_signature(raw) {
            formatted
        } else {
            plain
        }
    }

    /// Text to show for the final result ([`auto_format_timed`] with the
    /// pauses reported so far); the punctuator is then ready for the next
    /// utterance.
    pub fn finish(&mut self, raw: &str) -> String {
        // Pauses carry over to the final text as far as its words are the
        // same as the last partial's.
        let same = self.words.iter().zip(raw.split_whitespace()).take_while(|(a, b)| **a == b.to_lowercase()).count();
        let pauses: Vec<f32> = self.pauses[..same].to_vec();
        self.words.clear();
        self.marks.clear();
        self.pauses.clear();
        auto_format_timed(raw, &pauses)
    }
}

#[cfg(test)]
mod tests {
    use super::{auto_format, auto_format_corrected, LivePunctuator, LIVE_HOLD_WORDS};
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
    fn numbers_with_commas_or_colons_are_not_punctuation() {
        assert_eq!(auto_format("it costs 3,000 dollars i think we should wait"), "It costs 3,000 dollars. I think we should wait.");
        assert_eq!(word_signature(&auto_format("the train leaves at 6:00 do you want to come")), word_signature("the train leaves at 6:00 do you want to come"));
        assert!(auto_format("the train leaves at 6:00 do you want to come").ends_with('?'));
        let decimal = auto_format("it costs 3.50 today i think");
        assert!(decimal.starts_with("It costs 3.50 today") && decimal.ends_with('.'), "{decimal}");
        for punctuated in ["hello, world", "note: buy milk", "wait, 3,000", "1, 2 and 3", "a:b", "go to www.example.com now"] {
            assert_eq!(auto_format(punctuated), gtscribe_text::format(punctuated, gtscribe_text::Format::default()), "{punctuated}");
        }
        assert!(!super::left_alone("3,000 and 6:00 and 12:30:45 and 3.50 and 1.2.3"));
        for alone in [",3", "3,", "3, 4", "3.", "x@y.com", "`a`"] {
            assert!(super::left_alone(alone), "{alone}");
        }
    }

    #[test]
    fn interjections_are_set_off() {
        use super::interjection_commas as f;
        assert_eq!(f("Yeah I'm gonna head out now."), "Yeah, I'm gonna head out now.");
        assert_eq!(f("Ok. Ugh I'm so tired. Hey what's up?"), "Ok. Ugh, I'm so tired. Hey, what's up?");
        for same in ["Hey Siri set a timer.", "Yeah.", "Yeah, right.", "I said yeah to it.", "Wow!", "Ünï yeah ok 🙂", ""] {
            assert_eq!(f(same), same);
        }
    }

    #[test]
    fn leaves_structured_or_punctuated_text_to_the_formatter() {
        for raw in ["hello. how are you", "mail me at john@example.com today", "open www.example.com now", "line one\nline two", "use `git push` now"] {
            let out = auto_format(raw);
            assert_eq!(out, gtscribe_text::format(raw, gtscribe_text::Format::default()), "{raw}");
        }
    }

    /// Marks shown after words that are still present (and not last) in
    /// the next display but have lost or changed their mark.
    fn retractions(shown: &[String]) -> usize {
        let split = |s: &str| -> Vec<(String, char)> {
            s.split_whitespace()
                .map(|w| {
                    let m = w.chars().last().filter(|c| matches!(c, '.' | '?' | ',')).unwrap_or(' ');
                    (w.trim_end_matches(['.', '?', ',']).to_lowercase(), m)
                })
                .collect()
        };
        shown
            .windows(2)
            .map(|p| {
                let (a, b) = (split(&p[0]), split(&p[1]));
                (0..a.len().min(b.len().saturating_sub(1))).filter(|&i| a[i].0 == b[i].0 && a[i].1 != ' ' && a[i].1 != b[i].1).count()
            })
            .sum()
    }

    #[test]
    fn live_partials_grow_without_taking_marks_back() {
        let text = "what time is it i think we should leave now because the traffic gets bad after five \
                    do you want to drive or should i call a taxi";
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut live = LivePunctuator::new();
        let shown: Vec<String> = (1..=words.len()).map(|n| live.partial(&words[..n].join(" "))).collect();
        assert_eq!(retractions(&shown), 0, "{shown:#?}");
        for (n, s) in shown.iter().enumerate() {
            assert_eq!(word_signature(s), word_signature(&words[..=n].join(" ")));
            assert!(!s.ends_with(['.', '?', ',']), "the newest words carry no mark: {s}");
        }
        // The first sentence end shows up once enough words follow it.
        assert!(shown.last().unwrap().starts_with("What time is it? I think"), "{}", shown.last().unwrap());
        let naive: Vec<String> = (1..=words.len()).map(|n| auto_format(&words[..n].join(" "))).collect();
        assert!(retractions(&naive) > 5, "the problem this solves: {naive:#?}");
        assert_eq!(live.finish(text), auto_format(text));
    }

    #[test]
    fn live_marks_wait_for_the_hold_words_and_survive_until_revised() {
        let mut live = LivePunctuator::new();
        let first = "what time is it i think";
        assert_eq!(live.partial("what time is it"), "What time is it");
        let shown = live.partial(&format!("{first} we should"));
        assert!(shown.starts_with("What time is it? I think"), "{shown}");
        assert_eq!(shown.split_whitespace().rev().take(LIVE_HOLD_WORDS).filter(|w| w.ends_with(['.', '?', ','])).count(), 0);
        // The recognizer revises a word after the question: the mark stays.
        let revised = live.partial("what time is it i thought we should go");
        assert!(revised.starts_with("What time is it? I thought"), "{revised}");
        // It revises the word right after the mark: decided again from scratch.
        let again = live.partial("what time is the meeting tomorrow morning at the office");
        assert!(!again.starts_with("What time is it?"), "{again}");
        assert_eq!(word_signature(&again), word_signature("what time is the meeting tomorrow morning at the office"));
    }

    #[test]
    fn live_leaves_punctuated_or_structured_partials_alone_and_resets() {
        let mut live = LivePunctuator::new();
        live.partial("what time is it i think we should leave now");
        for raw in ["it costs 3,000 dollars i think we", "mail me at john@example.com now please ok"] {
            assert_eq!(live.partial(raw), gtscribe_text::format(raw, gtscribe_text::Format::default()), "{raw}");
        }
        assert_eq!(live.partial(""), "");
        assert_eq!(live.finish(""), "");
    }

    #[test]
    fn live_never_changes_the_words() {
        let mut seed = 0x2468_ace0_1357_9bdfu64;
        let vocabulary = ["i", "you", "what", "is", "the", "and", "NASA", "don't", "école", "x", "42", "why", "ß", "ok", "yeah", "hey"];
        for _ in 0..300 {
            let mut live = LivePunctuator::new();
            let mut words = Vec::new();
            for _ in 0..1 + seed % 30 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                // Sometimes the recognizer revises an earlier word.
                if seed % 7 == 0 && !words.is_empty() {
                    let at = (seed >> 8) as usize % words.len();
                    words[at] = vocabulary[(seed >> 16) as usize % vocabulary.len()];
                }
                words.push(vocabulary[(seed % vocabulary.len() as u64) as usize]);
                let raw = words.join(" ");
                assert_eq!(word_signature(&live.partial(&raw)), word_signature(&raw), "{raw}");
            }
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

    #[test]
    fn pauses_follow_their_word_through_revisions_and_into_the_final_text() {
        let mut live = LivePunctuator::new();
        live.pause(1.0); // nothing recognized yet: ignored
        live.partial("so my fellow");
        live.pause(0.3);
        live.partial("so my fellow americans");
        live.pause(1.2);
        live.pause(0.5); // the longer of two reports for the same word
        assert_eq!(live.pauses, [0.0, 0.0, 0.3, 1.2]);
        live.partial("so my fellow americans ask not");
        assert_eq!(live.pauses, [0.0, 0.0, 0.3, 1.2, 0.0, 0.0]);
        // The recognizer revises "fellow": pauses from there on go.
        live.partial("so my fellows americans ask");
        assert_eq!(live.pauses, [0.0, 0.0, 0.0, 0.0, 0.0]);
        live.pause(0.8);
        let done = live.finish("so my fellows americans ask what");
        assert!(live.pauses.is_empty() && live.words.is_empty());
        assert_eq!(word_signature(&done), word_signature("so my fellows americans ask what"));
        // With no pauses the final text is exactly auto_format's.
        assert_eq!(LivePunctuator::new().finish("what time is it i think we should leave now"), auto_format("what time is it i think we should leave now"));
        assert_eq!(super::auto_format_timed("what time is it i think we should leave now", &[]), auto_format("what time is it i think we should leave now"));
    }
}
