//! Safe grammar correction for dictated English.
//!
//! A small set of hand-written rules for the errors that show up in
//! dictation: subject-verb agreement ("they was"), verb forms after
//! auxiliaries ("have went", "did saw", "could of"), "a"/"an", doubled
//! words, a few homophones in unambiguous contexts (its/it's,
//! their/there/they're, your/you're, to/too, then/than) and contractions
//! spoken without an apostrophe ("dont", "im").
//!
//! [`suggestions`] returns everything the rules found, including fixes with
//! several possible replacements. [`correct`] applies only the safe subset
//! (see [`apply_safe`]): one replacement, no overlap, outside protected
//! spans (inline code, URLs, email addresses, decimals), with the same
//! numbers and negations before and after, no change of capitalization and
//! no spelling changes, so names and unknown words survive.
//!
//! All offsets are **byte offsets** into the input `&str`, always on
//! character boundaries, so `&text[s.start..s.end] == s.original`.
//!
//! [`clean`], separate and opt-in, leaves out words said but not meant:
//! stutters, restarts, and "you know" or "I mean" as fillers.
//!
//! Pure Rust, no data files, no allocation-heavy models: about 70 KB of
//! code and tables, a few microseconds per sentence.

mod clean;
mod lexicon;
mod rules;

pub use clean::{clean, unmeant};

/// What kind of problem a suggestion fixes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Agreement,
    VerbForm,
    Article,
    Homophone,
    Contraction,
    Repetition,
    /// A spelling change of a single word. Never applied by [`apply_safe`].
    Spelling,
    /// Style or wording preferences. Never applied by [`apply_safe`].
    Style,
    Other,
}

/// A proposed edit. `start..end` are byte offsets into the text that was
/// checked; `original` is exactly `&text[start..end]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub start: usize,
    pub end: usize,
    pub original: String,
    /// Possible replacements. More than one means the fix is ambiguous
    /// ("she go yesterday": goes or went) and it is never applied.
    pub replacements: Vec<String>,
    /// Name of the rule (or of the external checker's rule) that fired.
    pub rule: String,
    pub category: Category,
}

impl Suggestion {
    /// The single replacement, if there is exactly one.
    pub fn replacement(&self) -> Option<&str> {
        match self.replacements.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }
}

/// Everything the rules found, sorted by position. Includes ambiguous
/// suggestions (several replacements) that [`correct`] will not apply.
pub fn suggestions(text: &str) -> Vec<Suggestion> {
    rules::check(text)
}

/// Apply the safe subset of [`suggestions`]. Returns the corrected text and
/// the suggestions that were applied (offsets refer to the input `text`).
pub fn correct(text: &str) -> (String, Vec<Suggestion>) {
    apply_safe(text, &suggestions(text))
}

/// Why [`apply_safe`] refused a suggestion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Zero or several replacements.
    NotSingle,
    /// Offsets out of range, not on a character boundary, or `original`
    /// does not match the text.
    BadOffsets,
    /// Overlaps (or touches the same point as) another suggestion.
    Overlap,
    /// Touches inline code, a URL, an email address or a decimal.
    Protected,
    /// Would change a number, a number word or a negation.
    NumbersOrNegations,
    /// Would change capitalization, or change a capitalized word (a name).
    Capitalization,
    /// A spelling or style change, not grammar.
    NotGrammar,
    /// Replacement identical to the original.
    NoChange,
}

/// Check one suggestion against everything except overlap with others.
pub fn check_one(text: &str, s: &Suggestion) -> Result<(), Refusal> {
    let replacement = s.replacement().ok_or(Refusal::NotSingle)?;
    if s.start > s.end
        || s.end > text.len()
        || !text.is_char_boundary(s.start)
        || !text.is_char_boundary(s.end)
        || text[s.start..s.end] != s.original
    {
        return Err(Refusal::BadOffsets);
    }
    if matches!(s.category, Category::Spelling | Category::Style) {
        return Err(Refusal::NotGrammar);
    }
    if replacement == s.original {
        return Err(Refusal::NoChange);
    }
    if touches_protected(text, s.start, s.end) {
        return Err(Refusal::Protected);
    }
    if invariants(&s.original) != invariants(replacement) {
        return Err(Refusal::NumbersOrNegations);
    }
    if !same_case(text, s.start, &s.original, replacement) {
        return Err(Refusal::Capitalization);
    }
    Ok(())
}

/// Apply only the suggestions that pass every safety rule:
///
/// - exactly one replacement;
/// - valid offsets on character boundaries, `original` matching the text;
/// - no overlap with any other suggestion (all overlapping ones are dropped);
/// - not touching a protected span (inline code, URL, email, decimal, as
///   defined by `gtscribe-text`);
/// - numbers, number words and negations (no, not, never, n't, ...)
///   identical before and after;
/// - capitalization unchanged, and capitalized words inside a sentence
///   (names) left exactly as they were;
/// - grammar only: suggestions marked [`Category::Spelling`] or
///   [`Category::Style`] are never applied.
///
/// Works with suggestions from any engine. As a final guard, if the whole
/// result does not keep the numbers and negations of the input, the input
/// is returned unchanged.
pub fn apply_safe(text: &str, candidates: &[Suggestion]) -> (String, Vec<Suggestion>) {
    let mut ok: Vec<&Suggestion> = candidates
        .iter()
        .filter(|s| check_one(text, s).is_ok())
        .collect();
    ok.sort_by_key(|s| (s.start, s.end));
    // Drop every suggestion that overlaps another candidate, including
    // candidates that were refused for other reasons: two engines or rules
    // disagreeing about the same words is a sign that neither is sure.
    let overlaps = |a: &Suggestion, b: &Suggestion| {
        if a.start == a.end || b.start == b.end {
            // Insertions: same point, or strictly inside the other range.
            (a.start == b.start && a.end == b.end)
                || (a.start == a.end && b.start < a.start && a.start < b.end)
                || (b.start == b.end && a.start < b.start && b.start < a.end)
        } else {
            a.start < b.end && b.start < a.end
        }
    };
    let chosen: Vec<&Suggestion> = ok
        .iter()
        .copied()
        .filter(|s| {
            !candidates
                .iter()
                .any(|o| !std::ptr::eq(*s, o) && o != *s && overlaps(s, o))
        })
        .collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut at = 0;
    for s in &chosen {
        out.push_str(&text[at..s.start]);
        out.push_str(s.replacement().unwrap_or(&s.original));
        at = s.end;
    }
    out.push_str(&text[at..]);
    if invariants(text) != invariants(&out) {
        return (text.to_owned(), Vec::new());
    }
    (out, chosen.into_iter().cloned().collect())
}

// ---------------------------------------------------------------------------
// Tokens

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_apostrophe(c: char) -> bool {
    c == '\'' || c == '\u{2019}'
}

/// How a word is separated from the word before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gap {
    /// First word of a sentence (start of text, or after . ! ? or a line break).
    Sentence,
    /// Punctuation or a symbol in between (comma, colon, quote, emoji ...).
    Break,
    /// Joined by a hyphen or slash.
    Join,
    /// Only spaces.
    Space,
}

#[derive(Clone, Debug)]
pub(crate) struct Word<'a> {
    pub start: usize,
    pub end: usize,
    pub text: &'a str,
    /// Lower case, curly apostrophe made straight.
    pub lower: String,
    pub gap: Gap,
    /// Inside or touching a protected span.
    pub protected: bool,
}

impl Word<'_> {
    pub fn is(&self, w: &str) -> bool {
        self.lower == w
    }
    pub fn any(&self, list: &[&str]) -> bool {
        list.contains(&self.lower.as_str())
    }
    /// Starts a sentence or follows punctuation.
    #[allow(dead_code)]
    pub fn clause_start(&self) -> bool {
        matches!(self.gap, Gap::Sentence | Gap::Break)
    }
    pub fn has_digit(&self) -> bool {
        self.text.chars().any(|c| c.is_ascii_digit())
    }
}

/// Words with byte offsets. Apostrophes inside a word join its parts
/// (don't, y'all), like `gtscribe_text::word_signature`.
pub(crate) fn words(text: &str) -> Vec<Word<'_>> {
    let protected = protected_ranges(text);
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut gap = Gap::Sentence;
    let mut i = 0;
    while i < chars.len() {
        let (pos, c) = chars[i];
        if !is_word_char(c) {
            if matches!(c, '.' | '!' | '?' | '\n' | '\r') {
                // "3.5" never reaches here as two words with a sentence gap
                // that matters: numbers are never corrected.
                gap = Gap::Sentence;
            } else if !c.is_whitespace() && gap != Gap::Sentence {
                gap = if matches!(c, '-' | '/') && gap == Gap::Space {
                    Gap::Join
                } else {
                    Gap::Break
                };
            }
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_word_char(chars[i].1) {
            i += 1;
        }
        while i + 1 < chars.len() && is_apostrophe(chars[i].1) && is_word_char(chars[i + 1].1) {
            i += 1;
            while i < chars.len() && is_word_char(chars[i].1) {
                i += 1;
            }
        }
        let s = pos;
        let e = chars.get(i).map_or(text.len(), |&(p, _)| p);
        let _ = start;
        let w = &text[s..e];
        out.push(Word {
            start: s,
            end: e,
            text: w,
            lower: w.to_lowercase().replace('\u{2019}', "'"),
            gap,
            protected: protected.iter().any(|&(a, b)| s < b && a < e),
        });
        gap = Gap::Space;
    }
    out
}

/// Byte ranges that must not be touched: inline code between backticks,
/// and every whitespace-separated chunk that `gtscribe-text` considers to
/// contain a URL, an email address or a decimal (those never contain
/// spaces, so checking chunk by chunk finds the same spans).
fn protected_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    // Inline code: a backtick up to the next backtick (same rule as gtscribe-text).
    let ticks: Vec<usize> = text.match_indices('`').map(|(i, _)| i).collect();
    for pair in ticks.chunks(2) {
        if let [a, b] = pair {
            ranges.push((*a, b + 1));
        }
    }
    let mut start = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                let chunk = &text[s..i];
                if chunk.contains('`') || gtscribe_text::has_protected_span(chunk) {
                    ranges.push((s, i));
                }
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    ranges
}

fn touches_protected(text: &str, start: usize, end: usize) -> bool {
    // Widen to the surrounding whitespace-separated chunk.
    let a = text[..start]
        .rfind(char::is_whitespace)
        .map_or(0, |i| i + 1);
    let b = text[end..]
        .find(char::is_whitespace)
        .map_or(text.len(), |i| end + i);
    protected_ranges(text)
        .iter()
        .any(|&(x, y)| x < b.max(a + 1) && a < y)
}

/// Numbers, number words and negations, in order. A safe edit never
/// changes this sequence.
pub fn invariants(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for w in words(text) {
        let l = &w.lower;
        if w.has_digit() || lexicon::NUMBER_WORDS.contains(&l.as_str()) {
            out.push(l.clone());
        } else if lexicon::NEGATIONS.contains(&l.as_str()) {
            out.push(if l == "cannot" {
                "n't".into()
            } else {
                l.clone()
            });
        } else if l.ends_with("n't")
            || (lexicon::contraction(l).is_some_and(|c| c.ends_with("n't")))
        {
            out.push("n't".into());
        }
    }
    // Digits glued to symbols ("$5", "3:30") are inside words above; any
    // digit anywhere must survive too.
    out.push(text.chars().filter(char::is_ascii_digit).collect());
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Lower,
    Title,
    Upper,
    Mixed,
    NoLetters,
}

fn shape(w: &str) -> Shape {
    let letters: Vec<char> = w.chars().filter(|c| c.is_alphabetic()).collect();
    let Some(&first) = letters.first() else {
        return Shape::NoLetters;
    };
    let upper = letters.iter().filter(|c| c.is_uppercase()).count();
    if upper == 0 {
        Shape::Lower
    } else if upper == letters.len() && letters.len() > 1 {
        Shape::Upper
    } else if upper == 1 && first.is_uppercase() {
        Shape::Title
    } else {
        Shape::Mixed
    }
}

/// The pronoun "I" and its contractions are always capitalized.
fn is_pronoun_i(w: &str) -> bool {
    let l: String = w
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect();
    matches!(l.as_str(), "i" | "im" | "ive" | "id" | "ill")
}

fn is_subsequence(short: &[Shape], long: &[Shape]) -> bool {
    let mut it = long.iter();
    short.iter().all(|s| it.any(|l| l == s))
}

/// Capitalization is unchanged, and capitalized words in mid-sentence
/// (names) appear unchanged in the replacement.
fn same_case(text: &str, start: usize, original: &str, replacement: &str) -> bool {
    let ow: Vec<Word> = words(original);
    let rw: Vec<Word> = words(replacement);
    if ow.is_empty() && rw.is_empty() {
        return true;
    }
    let o: Vec<Shape> = ow
        .iter()
        .map(|w| {
            if is_pronoun_i(w.text) {
                Shape::Title
            } else {
                shape(w.text)
            }
        })
        .collect();
    let r: Vec<Shape> = rw
        .iter()
        .map(|w| {
            if is_pronoun_i(w.text) {
                Shape::Title
            } else {
                shape(w.text)
            }
        })
        .collect();
    // A lower-case "im" becoming "I'm" is the pronoun rule, not a case change.
    let o: Vec<Shape> = o
        .iter()
        .zip(&ow)
        .map(|(s, w)| {
            if is_pronoun_i(w.text) && w.text.chars().any(|c| c == 'i') && w.text.len() <= 3 {
                Shape::Title
            } else {
                *s
            }
        })
        .collect();
    let shapes_ok = match (o.first(), r.first()) {
        (Some(a), Some(b)) if a == b => {
            if o.len() == r.len() {
                o == r
            } else if r.len() < o.len() {
                is_subsequence(&r, &o)
            } else {
                is_subsequence(&o, &r)
                    && r.iter().skip(1).filter(|s| **s != Shape::Lower).count()
                        <= o.iter().skip(1).filter(|s| **s != Shape::Lower).count()
            }
        }
        (None, None) => true,
        _ => false,
    };
    if !shapes_ok {
        return false;
    }
    // Names: a capitalized word that does not start a sentence must survive.
    let sentence_start_at = |offset: usize| {
        let before = text[..start + offset].trim_end();
        before.is_empty() || before.ends_with(['.', '!', '?', '\n', '"', '\u{201c}'])
    };
    ow.iter().all(|w| {
        shape(w.text) == Shape::Lower
            || shape(w.text) == Shape::NoLetters
            || is_pronoun_i(w.text)
            || (shape(w.text) == Shape::Title && sentence_start_at(w.start))
            || rw.iter().any(|r| r.text == w.text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sug(text: &str, find: &str, repl: &[&str]) -> Suggestion {
        let start = text.find(find).unwrap();
        Suggestion {
            start,
            end: start + find.len(),
            original: find.into(),
            replacements: repl.iter().map(|s| s.to_string()).collect(),
            rule: "test".into(),
            category: Category::Other,
        }
    }

    #[test]
    fn needs_exactly_one_replacement() {
        let t = "she go yesterday";
        assert_eq!(
            check_one(t, &sug(t, "go", &["goes", "went"])),
            Err(Refusal::NotSingle)
        );
        assert_eq!(check_one(t, &sug(t, "go", &[])), Err(Refusal::NotSingle));
        assert_eq!(apply_safe(t, &[sug(t, "go", &["goes", "went"])]).0, t);
    }

    #[test]
    fn overlapping_suggestions_are_all_dropped() {
        let t = "he dont care";
        let a = sug(t, "dont", &["don't"]);
        let b = sug(t, "he dont", &["he doesn't"]);
        let (out, applied) = apply_safe(t, &[a.clone(), b]);
        assert_eq!(out, t);
        assert!(applied.is_empty());
        assert_eq!(apply_safe(t, &[a]).0, "he don't care");
    }

    #[test]
    fn protected_spans_are_never_touched() {
        for t in [
            "see www.the.com the",
            "mail the@the.com now",
            "run `the the` now",
        ] {
            let s = sug(t, "the", &["a"]);
            assert_eq!(check_one(t, &s), Err(Refusal::Protected), "{t}");
        }
        // Outside the protected chunk is fine.
        let t = "the the www.x.com";
        assert!(check_one(t, &sug(t, "the the", &["the"])).is_ok());
    }

    #[test]
    fn numbers_and_negations_are_kept() {
        for (t, f, r) in [
            ("I have two", "two", "three"),
            ("I have 2", "2", "3"),
            ("I do not care", "do not", "do"),
            ("I don't care", "don't", "do"),
            ("never mind", "never", "ever"),
            ("I can go", "can", "cannot"),
            ("I dont care", "dont", "do"),
        ] {
            assert_eq!(
                check_one(t, &sug(t, f, &[r])),
                Err(Refusal::NumbersOrNegations),
                "{t}"
            );
        }
        let t = "I dont care";
        assert!(check_one(t, &sug(t, "dont", &["don't"])).is_ok());
        let t = "he don't care";
        assert!(check_one(t, &sug(t, "don't", &["doesn't"])).is_ok());
    }

    #[test]
    fn capitalization_and_names_are_kept() {
        let t = "I met paris hilton";
        assert_eq!(
            check_one(t, &sug(t, "paris", &["Paris"])),
            Err(Refusal::Capitalization)
        );
        let t = "I met Jon today";
        assert_eq!(
            check_one(t, &sug(t, "Jon", &["John"])),
            Err(Refusal::Capitalization)
        );
        let t = "Its a day";
        assert_eq!(
            check_one(t, &sug(t, "Its", &["it's"])),
            Err(Refusal::Capitalization)
        );
        assert!(check_one(t, &sug(t, "Its", &["It's"])).is_ok());
        let t = "im here";
        assert!(check_one(t, &sug(t, "im", &["I'm"])).is_ok());
        let t = "The the end";
        assert!(check_one(t, &sug(t, "The the", &["The"])).is_ok());
        let t = "we saw the The";
        assert_eq!(
            check_one(t, &sug(t, "the The", &["the"])),
            Err(Refusal::Capitalization)
        );
    }

    #[test]
    fn spelling_and_style_are_not_applied() {
        let t = "teh cat";
        let mut s = sug(t, "teh", &["the"]);
        s.category = Category::Spelling;
        assert_eq!(check_one(t, &s), Err(Refusal::NotGrammar));
        s.category = Category::Style;
        assert_eq!(check_one(t, &s), Err(Refusal::NotGrammar));
    }

    #[test]
    fn bad_offsets_are_refused() {
        let t = "café ok";
        let s = Suggestion {
            start: 4,
            end: 5,
            original: "\u{e9}".into(),
            replacements: vec!["e".into()],
            rule: "t".into(),
            category: Category::Other,
        };
        assert_eq!(check_one(t, &s), Err(Refusal::BadOffsets));
        let s = Suggestion {
            start: 0,
            end: 99,
            ..s
        };
        assert_eq!(check_one(t, &s), Err(Refusal::BadOffsets));
    }

    #[test]
    fn non_ascii_offsets() {
        let t = "Zoë 🎉 has went to the the café ☕.";
        let (out, applied) = correct(t);
        assert_eq!(out, "Zoë 🎉 has gone to the café ☕.");
        for s in &applied {
            assert_eq!(&t[s.start..s.end], s.original);
        }
    }
}
