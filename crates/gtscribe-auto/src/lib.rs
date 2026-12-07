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
    auto_format_in(raw, pauses, Language::english())
}

/// What automatic formatting knows about a language: its punctuation
/// model, and which of the steps written for English apply.
pub struct Language {
    model: gtscribe_punct::Model,
    /// Capitals put right from English word lists, commas after English
    /// interjections.
    english: bool,
    /// Questions open with an inverted mark (Spanish).
    opening_marks: bool,
    /// A no-break space goes before a question mark (French outside
    /// Canada).
    space_before_marks: bool,
    /// The capital of "i" is "İ" (Turkish, Azerbaijani).
    dotted_capital: bool,
    /// The sentence marks the script writes.
    marks: Marks,
    /// Words the language all but never capitalizes inside a sentence,
    /// if the model file brought them: the recognizer's stray capitals
    /// on them are undone.
    lower: Option<Words>,
    /// A capitals model for names inside sentences (English).
    names: Option<gtscribe_punct::Model>,
}

/// A sorted list of words, one to a line, as it came in a file.
struct Words {
    text: Box<str>,
    starts: Vec<u32>,
}

impl Words {
    fn new(text: &str) -> Result<Words, &'static str> {
        const BAD: &str = "word list in the language file is not sorted text";
        if text.len() > u32::MAX as usize {
            return Err(BAD);
        }
        let mut starts = Vec::new();
        let mut at = 0;
        let mut before = "";
        for line in text.split_terminator('\n') {
            if line.is_empty() || line <= before {
                return Err(BAD);
            }
            starts.push(at as u32);
            at += line.len() + 1;
            before = line;
        }
        Ok(Words {
            text: text.into(),
            starts,
        })
    }

    fn word(&self, k: usize) -> &str {
        let from = self.starts[k] as usize;
        let rest = &self.text[from..];
        &rest[..rest.find('\n').unwrap_or(rest.len())]
    }

    fn contains(&self, word: &str) -> bool {
        let (mut low, mut high) = (0, self.starts.len());
        while low < high {
            let mid = (low + high) / 2;
            match self.word(mid).cmp(word) {
                std::cmp::Ordering::Equal => return true,
                std::cmp::Ordering::Less => low = mid + 1,
                std::cmp::Ordering::Greater => high = mid,
            }
        }
        false
    }
}

/// A language file: a punctuation model and, after it, the language's
/// lower-case words. Eight bytes of magic, the model's length as four
/// bytes (little-endian), the model, then the words, sorted, one to a
/// line.
const PACK: &[u8; 8] = b"GTSLANG1";

impl std::fmt::Debug for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Language")
            .field("english", &self.english)
            .field("opening_marks", &self.opening_marks)
            .field("space_before_marks", &self.space_before_marks)
            .field("marks", &self.marks)
            .finish_non_exhaustive()
    }
}

impl Language {
    /// English, with the built-in model.
    pub fn english() -> &'static Language {
        static ENGLISH: OnceLock<Language> = OnceLock::new();
        ENGLISH.get_or_init(|| Language {
            model: gtscribe_punct::english(),
            english: true,
            opening_marks: false,
            space_before_marks: false,
            dotted_capital: false,
            marks: Marks::Plain,
            lower: None,
            names: None,
        })
    }

    /// English with a capitals model for names inside sentences (see
    /// [`fix_capitals_with`]).
    pub fn english_with_names(names: gtscribe_punct::Model) -> Language {
        Language {
            model: gtscribe_punct::english(),
            english: true,
            opening_marks: false,
            space_before_marks: false,
            dotted_capital: false,
            marks: Marks::Plain,
            lower: None,
            names: Some(names),
        }
    }

    /// Another language, from a model file trained on its text (`nn`
    /// example of gtscribe-punct; `models/` holds some). `locale` is the
    /// recognition locale ("es_ES", "de-DE", "fr"): Spanish questions get
    /// their opening mark, French ones outside Canada a no-break space
    /// before the question mark. Sentence starts are capitalized. A file
    /// that also holds the language's lower-case words (those in `models/`
    /// do; `gtscribe-tools language-file`) has the recognizer's stray
    /// capitals on such words undone ("po czym Rzucając"); nothing else
    /// about capitals is changed.
    pub fn from_model(model: &[u8], locale: &str) -> Result<Language, &'static str> {
        let (model, lower) = if model.starts_with(PACK) {
            const BAD: &str = "language file is truncated or corrupt";
            let length = model.get(8..12).ok_or(BAD)?;
            let length = u32::from_le_bytes([length[0], length[1], length[2], length[3]]) as usize;
            let rest = &model[12..];
            if length > rest.len() {
                return Err(BAD);
            }
            let words = std::str::from_utf8(&rest[length..]).map_err(|_| BAD)?;
            (&rest[..length], Some(Words::new(words)?))
        } else {
            (model, None)
        };
        let mut model = gtscribe_punct::Model::from_bytes(model)?;
        model.options.english_rules = false;
        let mut parts = locale.split(['_', '-']);
        let language = parts.next().unwrap_or("").to_lowercase();
        let region = parts.next().unwrap_or("").to_uppercase();
        model.options.dotted_capital = language == "tr" || language == "az";
        // The voice cues are fitted on English speech; untried elsewhere.
        model.options.cue_weight = 0.0;
        // Measured per language on recordings recognized live, alone and
        // in long dictation (docs/text-quality.md): the most comma F1 with
        // at least about half the commas written right; sentence ends
        // never change.
        model.options.comma_lean = match language.as_str() {
            "fr" | "id" | "vi" | "ar" | "hi" | "ko" => 1.0,
            "es" | "it" | "nl" | "tr" | "he" => 0.75,
            "pl" | "pt" | "ru" => 0.5,
            _ => 0.0,
        };
        if matches!(
            language.as_str(),
            "de" | "ru" | "uk" | "tr" | "vi" | "ko" | "hi"
        ) {
            // German commas follow the grammar, and the model finds most
            // of them in the words; pauses count for less than in English
            // (fitted on 363 German recordings and 59 long ones recognized
            // live, docs/text-quality.md). Russian and Ukrainian ones do
            // too, and their recordings score best with the same weights; so do the
            // Turkish ones, where the verb at the end of a sentence says
            // more than any pause, and the Hindi ones for the same reason.
            model.options.pause = gtscribe_punct::PauseWeights {
                min: 0.15,
                cap: 0.5,
                end_per_second: 2.0,
                end_below: -3.0,
                comma_per_second: 2.0,
                comma_below: -0.5,
                end_from: 0.5,
                end_cap: 2.0,
            };
        }
        if matches!(language.as_str(), "nl" | "pl" | "ar") {
            // The same for Dutch, where the 171 recordings there are to
            // measure on stop often in the middle of a sentence, and for
            // Polish, whose commas follow the grammar as German ones do;
            // and for Arabic, whose readers stop inside a sentence as
            // often (294 recordings and 24 long ones: sentence end F1
            // 85.3 % and 79.0 %, against 81.3 % and 79.7 % with the
            // English weights and 90.9 % and 48.5 % with none).
            model.options.pause = gtscribe_punct::PauseWeights {
                min: 0.15,
                cap: 0.6,
                end_per_second: 3.0,
                end_below: -3.0,
                comma_per_second: 3.0,
                comma_below: 0.0,
                end_from: 0.6,
                end_cap: 2.0,
            };
        }
        Ok(Language {
            model,
            english: false,
            opening_marks: language == "es",
            space_before_marks: language == "fr" && region != "CA",
            dotted_capital: language == "tr" || language == "az",
            marks: match language.as_str() {
                "hi" | "mr" | "ne" => Marks::Danda,
                "ar" | "fa" | "ur" => Marks::Arabic,
                _ => Marks::Plain,
            },
            lower,
            names: None,
        })
    }

    /// The last step before text is handed out: spacing that belongs to
    /// the language's marks, and the marks of its own that a script has. Not done earlier because the live punctuator
    /// lines up words by the spaces between them.
    fn spaced(&self, text: String) -> String {
        if self.marks != Marks::Plain {
            return self.marks.written(&text);
        }
        if !self.space_before_marks || !text.contains('?') {
            return text;
        }
        let mut out = String::with_capacity(text.len() + 4);
        let mut before = ' ';
        let mut rest = text.chars().peekable();
        while let Some(c) = rest.next() {
            // Only a mark that closes a word: not the "?" inside a web
            // address.
            let closes = rest.peek().is_none_or(|next| next.is_whitespace());
            if c == '?' && before.is_alphanumeric() && closes {
                out.push('\u{a0}');
            }
            out.push(c);
            before = c;
        }
        out
    }

    /// Capitals at sentence starts; the pronoun "I" in English only (the
    /// word is "and" in Polish and "the" in Italian).
    fn sentences(&self, text: &str) -> String {
        let options = gtscribe_text::Format::default();
        if self.english {
            return gtscribe_text::format(text, options);
        }
        let formatted = gtscribe_text::format_other_language(text, options);
        if !self.dotted_capital {
            return formatted;
        }
        // Where an "i" was given its capital, it is the dotted one.
        if formatted.chars().count() != text.chars().count() {
            return formatted;
        }
        formatted
            .chars()
            .zip(text.chars())
            .map(|(now, before)| {
                if (now, before) == ('I', 'i') {
                    'İ'
                } else {
                    now
                }
            })
            .collect()
    }

    /// Capitals and the marks that go with the sentence marks, for text
    /// that has its sentence marks. `continues`: the text goes on in the
    /// middle of a sentence begun before it.
    fn finish(&self, punctuated: &str, continues: bool) -> String {
        let formatted = self.sentences(punctuated);
        if self.english {
            let formatted = interjection_commas(&formatted);
            return match &self.names {
                Some(names) => fix_capitals_with(&formatted, names),
                None => fix_capitals(&formatted),
            };
        }
        let formatted = match &self.lower {
            // (With a dotted capital, a word in "I" or "İ" is left as it
            // is: which small letter it would get is not ours to say.)
            Some(lower) => fix_capitals_by(
                &formatted,
                |w| lower.contains(w) && !(self.dotted_capital && w.starts_with('i')),
                |_| false,
                None,
            ),
            None => formatted,
        };
        if self.opening_marks {
            return opening_marks(&formatted, continues);
        }
        formatted
    }
}

/// The marks a script writes where the model, and everything up to the
/// last step, has `.` `,` and `?`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Marks {
    /// `.` `,` `?` as they are.
    Plain,
    /// Hindi, Marathi, Nepali: the danda ends a sentence.
    Danda,
    /// Arabic, Persian, Urdu: their own comma and question mark (and in
    /// Urdu its own full stop, which this does not write).
    Arabic,
}

impl Marks {
    /// `text` with this script's marks: only marks that close a word, so
    /// that a decimal point, a time or a web address stays as it is.
    fn written(self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 8);
        let mut before = ' ';
        let mut rest = text.chars().peekable();
        while let Some(c) = rest.next() {
            let closes = !before.is_whitespace()
                && rest
                    .peek()
                    .is_none_or(|next| next.is_whitespace() || matches!(next, '"' | ')'));
            out.push(match (self, c, closes) {
                (Marks::Danda, '.', true) => '\u{964}',
                (Marks::Arabic, ',', true) => '\u{60c}',
                (Marks::Arabic, '?', true) => '\u{61f}',
                _ => c,
            });
            before = c;
        }
        out
    }
}

/// Put the inverted question mark in front of every sentence that ends
/// with a question mark. `continues`: the first sentence began before this
/// text, so its opening is not here to mark.
fn opening_marks(text: &str, continues: bool) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut start = 0;
    let mut first = true;
    for (i, word) in words.iter().enumerate() {
        out.push((*word).to_owned());
        let ends = word.ends_with(['.', '?', '!']);
        if ends || i + 1 == words.len() {
            if word.ends_with('?') && !(first && continues) && !words[start].starts_with('\u{bf}') {
                out[start].insert(0, '\u{bf}');
            }
            start = i + 1;
            first = false;
        }
    }
    out.join(" ")
}

/// [`auto_format_timed`] in a language other than English.
pub fn auto_format_in(raw: &str, pauses: &[f32], language: &Language) -> String {
    language.spaced(format_part(raw, pauses, &[], language, false))
}

/// `continues`: `raw` goes on in the middle of a sentence begun before it.
fn format_part(
    raw: &str,
    pauses: &[f32],
    cues: &[f32],
    language: &Language,
    continues: bool,
) -> String {
    let plain = language.sentences(raw);
    if left_alone(raw) {
        return plain;
    }
    let punctuated = language.model.punctuate_cued(raw, Some(pauses), cues);
    let formatted = language.finish(&punctuated, continues);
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
    let in_number = |i: usize| {
        i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(u8::is_ascii_digit)
    };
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
const INTERJECTIONS: &[&str] = &[
    "yeah", "nah", "ugh", "wow", "yep", "nope", "hmm", "um", "uh",
];
/// "Hey" is set off only before these, so "hey siri set a timer" is left alone.
const AFTER_HEY: &[&str] = &[
    "what", "what's", "how", "how's", "are", "is", "can", "do", "did", "i", "you", "where", "when",
    "why", "guys",
];

/// "Yeah I'm leaving." becomes "Yeah, I'm leaving.": a comma after an
/// interjection that opens a sentence and is followed by more words.
fn interjection_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut sentence_start = true;
    let mut rest = text;
    while !rest.is_empty() {
        let word_len = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '\''))
            .unwrap_or(rest.len());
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
            let next = tail[1..]
                .split(|c: char| !(c.is_alphanumeric() || c == '\''))
                .next()
                .unwrap_or("")
                .to_lowercase();
            if !next.is_empty()
                && (INTERJECTIONS.contains(&lower.as_str())
                    || (lower == "hey" && AFTER_HEY.contains(&next.as_str())))
            {
                out.push(',');
            }
        }
        sentence_start = false;
        rest = tail;
    }
    out
}

/// A sorted word list packed by build.rs: each entry is the number of
/// leading bytes shared with the previous word, the length of the rest, and
/// the rest; every `restart`-th word is stored whole and indexed.
pub(crate) struct Packed {
    count: usize,
    restart: usize,
    data: &'static [u8],
    restarts: &'static [u32],
}

impl Packed {
    /// The word stored whole at a restart point.
    fn word_at(&self, pos: usize) -> &[u8] {
        &self.data[pos + 2..pos + 2 + usize::from(self.data[pos + 1])]
    }

    /// Calls `each` with every word of block `r` in order until it returns
    /// false.
    fn scan(&self, r: usize, mut each: impl FnMut(&[u8]) -> bool) {
        let mut pos = self.restarts[r] as usize;
        let mut word = [0u8; 256];
        for _ in 0..self.restart.min(self.count - r * self.restart) {
            let (shared, len) = (usize::from(self.data[pos]), usize::from(self.data[pos + 1]));
            word[shared..shared + len].copy_from_slice(&self.data[pos + 2..pos + 2 + len]);
            pos += 2 + len;
            if !each(&word[..shared + len]) {
                return;
            }
        }
    }

    pub(crate) fn contains(&self, word: &str) -> bool {
        let w = word.as_bytes();
        // The block holding `word`, if any: the last one whose first word
        // is not after it.
        let r = self
            .restarts
            .partition_point(|&pos| self.word_at(pos as usize) <= w);
        let r = match r.checked_sub(1) {
            Some(r) => r,
            None => return false,
        };
        let mut found = false;
        self.scan(r, |x| {
            found = x == w;
            x < w
        });
        found
    }

    #[cfg(test)]
    fn words(&self) -> Vec<String> {
        let mut out = Vec::new();
        for r in 0..self.restarts.len() {
            self.scan(r, |x| {
                out.push(String::from_utf8(x.to_vec()).unwrap());
                true
            });
        }
        out
    }
}

// Words that written English almost never capitalizes inside a sentence,
// and words it almost always does (data/*.txt, from `gtscribe-tools case-words`).
include!(concat!(env!("OUT_DIR"), "/case_words.rs"));

/// The recognizer sometimes capitalizes ordinary words inside a sentence
/// ("a cold Lucid indifference"), and now and then leaves a capital out
/// ("my fellow americans"). A stray capital goes back to lower case unless
/// the word starts a sentence or stands next to another capitalized word (a
/// name or a title); a word that is all but always capitalized gets its
/// capital.
pub fn fix_capitals(text: &str) -> String {
    fix_capitals_by(
        text,
        |w| LOWER_CASE_WORDS.contains(w),
        |w| UPPER_CASE_WORDS.contains(w),
        None,
    )
}

/// [`fix_capitals`] that also asks a capitals model which words inside a
/// sentence are names (one trained from `caps_text` output): an ordinary
/// word it calls a name keeps its capital ("said Grace"), and a word it
/// calls a name gets one.
pub fn fix_capitals_with(text: &str, names: &gtscribe_punct::Model) -> String {
    fix_capitals_by(
        text,
        |w| LOWER_CASE_WORDS.contains(w),
        |w| UPPER_CASE_WORDS.contains(w),
        Some(names),
    )
}

/// [`fix_capitals`] with a language's own words: `lower` says whether a
/// word (given in lower case) is all but never capitalized inside a
/// sentence, `upper` whether one is all but always.
fn fix_capitals_by(
    text: &str,
    lower_case: impl Fn(&str) -> bool,
    upper_case: impl Fn(&str) -> bool,
    names: Option<&gtscribe_punct::Model>,
) -> String {
    // Word spans with whether each starts a sentence.
    let mut spans: Vec<(usize, usize, bool)> = Vec::new();
    let mut sentence_start = true;
    let mut word_start: Option<usize> = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        if c.is_alphanumeric() || c == '\'' {
            word_start.get_or_insert(i);
            continue;
        }
        if let Some(s) = word_start.take() {
            spans.push((s, i, sentence_start));
            sentence_start = false;
        }
        if matches!(c, '.' | '?' | '!' | '\n') {
            sentence_start = true;
        }
    }
    // Which words a capitals model calls names: its "comma" after a word
    // says the next one is, sentence by sentence.
    let mut name = vec![false; spans.len()];
    if let Some(model) = names {
        let mut from = 0;
        for k in 1..=spans.len() {
            if k < spans.len() && !spans[k].2 {
                continue;
            }
            let words: Vec<String> = spans[from..k]
                .iter()
                .map(|&(s, e, _)| text[s..e].to_lowercase())
                .collect();
            let refs: Vec<&str> = words.iter().map(String::as_str).collect();
            for (i, mark) in model
                .predict_timed(&refs, None)
                .iter()
                .enumerate()
                .take(k - from - 1)
            {
                name[from + i + 1] = *mark == gtscribe_punct::Mark::Comma;
            }
            from = k;
        }
    }
    let capital = |k: usize| -> bool {
        let w = &text[spans[k].0..spans[k].1];
        w.chars().next().is_some_and(char::is_uppercase) && w != "I" && !w.starts_with("I'")
    };
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for k in 0..spans.len() {
        let (s, e, start) = spans[k];
        let w = &text[s..e];
        let mut chars = w.chars();
        let Some(first) = chars.next() else { continue };
        let rest = chars.as_str();
        if start || rest.is_empty() || rest.chars().any(char::is_uppercase) {
            continue;
        }
        let fixed = if first.is_uppercase() {
            // A capital beside another one is left alone; at a sentence
            // start that one counts only if it is not an ordinary word
            // ("Buffalo Place", but "The free choice").
            let name_before = k > 0 && capital(k - 1) && {
                let (ps, pe, p_start) = spans[k - 1];
                !p_start || !lower_case(&text[ps..pe].to_lowercase())
            };
            if name_before || (k + 1 < spans.len() && capital(k + 1)) {
                continue;
            }
            let lower = w.to_lowercase();
            if !lower_case(&lower) || name[k] {
                continue;
            }
            lower
        } else {
            if !upper_case(w) && !name[k] {
                continue;
            }
            first.to_uppercase().chain(rest.chars()).collect()
        };
        out.push_str(&text[copied..s]);
        out.push_str(&fixed);
        copied = e;
    }
    out.push_str(&text[copied..]);
    out
}

/// [`auto_format`], then the safe grammar fixes of `gtscribe-grammar`
/// ("they was" becomes "they were"). Unlike [`auto_format`] this can change
/// words; numbers, negations, names and protected spans never change.
pub fn auto_format_corrected(raw: &str) -> String {
    gtscribe_grammar::correct(&auto_format(raw)).0
}

/// Words at the end of a partial result that get no punctuation yet: the
/// model has seen nothing after them, so its guesses there flip as the
/// speaker goes on. Two: marks come soon after the word they follow, and of
/// those shown, 17.8 % differ in the final text on single LibriSpeech
/// utterances (14.1 % holding three, 11.1 % holding four); none is taken back
/// while the words stay, whichever is held (docs/text-quality.md).
pub const LIVE_HOLD_WORDS: usize = 2;

/// A partial result is from before a pause if it reaches no further into
/// the audio than the pause's end plus this many seconds. Negative: the
/// position the service reports runs a little ahead of the words it has
/// written. Of -0.3 to 0.1, this did best on 400 LibriSpeech utterances
/// (docs/text-quality.md).
const PAUSE_REACH_SLACK: f64 = -0.2;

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
    /// The voice cue at each of those pauses ([`Self::cue_at`]; 0: none).
    cues: Vec<f32>,
    /// Where in the audio each of those pauses ended, in seconds, when
    /// that is known (NaN otherwise): how a cue finds its word.
    ends: Vec<f64>,
    /// Pauses reported with their place in the audio ([`Self::pause_at`])
    /// that the partial results have not reached yet: where each ends, in
    /// seconds of audio, how long it is, and its cue if that came already.
    ahead: std::collections::VecDeque<(f64, f32, f32)>,
    hold: usize,
    /// The beginning of a long dictation, up to a sentence end well behind
    /// the newest words, is not gone through again for every partial
    /// result: the recognizer's text for it exactly as it came, how it is
    /// shown, and the pause after each of its words. `words`, `marks` and
    /// `pauses` are then those of the rest only.
    frozen_raw: String,
    frozen_text: String,
    frozen_pauses: Vec<f32>,
    frozen_cues: Vec<f32>,
    frozen_ends: Vec<f64>,
    /// `None`: English.
    language: Option<std::sync::Arc<Language>>,
    /// The last partial result given, as the recognizer wrote it.
    last_raw: String,
}

/// Words at the end that are always gone through again; a sentence end
/// further back than this can close the part that is left alone.
const LIVE_OPEN_WORDS: usize = 48;

/// With no sentence end shown among this many words before the open ones,
/// the beginning is settled at a comma, or failing that anywhere.
const LIVE_UNSETTLED_MAX: usize = 64;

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
        LivePunctuator {
            words: Vec::new(),
            marks: Vec::new(),
            pauses: Vec::new(),
            cues: Vec::new(),
            ends: Vec::new(),
            ahead: std::collections::VecDeque::new(),
            hold: hold.max(1),
            frozen_raw: String::new(),
            frozen_text: String::new(),
            frozen_pauses: Vec::new(),
            frozen_cues: Vec::new(),
            frozen_ends: Vec::new(),
            language: None,
            last_raw: String::new(),
        }
    }

    /// For speech in another language than English.
    pub fn in_language(mut self, language: std::sync::Arc<Language>) -> Self {
        self.language = Some(language);
        self
    }

    fn language(&self) -> &Language {
        match &self.language {
            Some(language) => language,
            None => Language::english(),
        }
    }

    /// The settled beginning stops in the middle of a sentence.
    fn mid_sentence(&self) -> bool {
        !self.frozen_text.is_empty() && !self.frozen_text.ends_with(['.', '?', '!'])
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

    /// As [`Self::pause`], for a pause whose place in the audio is known:
    /// it ended `end_seconds` into the audio. Together with
    /// [`Self::partial_at`] the pause goes to the right word however fast
    /// the audio is sent and however late results arrive: a recording
    /// uploaded in a tenth of its length gets the same commas as live
    /// speech. Report pauses in the order they occur.
    pub fn pause_at(&mut self, seconds: f32, end_seconds: f64) {
        self.ahead.push_back((end_seconds, seconds, 0.0));
    }

    /// The voice cue for the pause that ended `end_seconds` into the audio
    /// (`gtscribe_core::PauseDetector::take_cues`), reported with
    /// [`Self::pause_at`] before: positive speaks for a sentence end
    /// there, negative for a comma. It comes a third of a second after its
    /// pause; a mark already shown stays as it is, the final text uses it.
    pub fn cue_at(&mut self, end_seconds: f64, cue: f32) {
        let same = |e: f64| (e - end_seconds).abs() < 1e-6;
        if let Some(waiting) = self.ahead.iter_mut().find(|a| same(a.0)) {
            waiting.2 = cue;
        } else if let Some(i) = self.ends.iter().rposition(|&e| same(e)) {
            self.cues[i] = cue;
        } else if let Some(i) = self.frozen_ends.iter().rposition(|&e| same(e)) {
            self.frozen_cues[i] = cue;
        }
    }

    /// As [`Self::partial`], for a partial result that reaches
    /// `reach_seconds` into the audio (`Options::audio_micros` in
    /// `gtscribe_core`). Pauses given to [`Self::pause_at`] that ended
    /// before that point followed the words shown until now.
    pub fn partial_at(&mut self, raw: &str, reach_seconds: f64) -> String {
        self.settle_pauses(reach_seconds);
        let shown = self.show(raw);
        self.language().spaced(shown)
    }

    /// Pauses that ended before `reach` belong after the last word shown.
    fn settle_pauses(&mut self, reach: f64) {
        while let Some(&(end, seconds, cue)) = self.ahead.front() {
            if end + PAUSE_REACH_SLACK >= reach {
                break;
            }
            self.ahead.pop_front();
            self.pause_ended(seconds, end, cue);
        }
    }

    /// A pause after the last word shown, with where it ended and its cue.
    fn pause_ended(&mut self, seconds: f32, end: f64, cue: f32) {
        if let Some(last) = self.pauses.last_mut() {
            if seconds >= *last {
                *last = seconds;
                *self.ends.last_mut().expect("as long as pauses") = end;
                *self.cues.last_mut().expect("as long as pauses") = cue;
            }
        }
    }

    /// Text to show for this partial result. Without a position in the
    /// audio, every pause reported so far counts as before these words'
    /// newest: right while audio is sent as it is spoken.
    pub fn partial(&mut self, raw: &str) -> String {
        self.settle_pauses(f64::INFINITY);
        let shown = self.show(raw);
        self.language().spaced(shown)
    }

    /// The part of `raw` after what is left alone, if `raw` still begins
    /// with exactly that.
    fn open_part<'a>(&self, raw: &'a str) -> Option<&'a str> {
        if self.frozen_raw.is_empty() {
            return Some(raw);
        }
        let rest = raw.strip_prefix(self.frozen_raw.as_str())?;
        rest.starts_with(char::is_whitespace)
            .then(|| rest.trim_start())
    }

    /// Go back to treating the whole text as open: the recognizer changed
    /// something in the part that was left alone, or the text is final.
    fn thaw(&mut self) {
        if self.frozen_raw.is_empty() {
            return;
        }
        let mut words: Vec<String> = self
            .frozen_raw
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        words.append(&mut self.words);
        self.words = words;
        let mut pauses = std::mem::take(&mut self.frozen_pauses);
        pauses.append(&mut self.pauses);
        self.pauses = pauses;
        let mut cues = std::mem::take(&mut self.frozen_cues);
        cues.append(&mut self.cues);
        self.cues = cues;
        let mut ends = std::mem::take(&mut self.frozen_ends);
        ends.append(&mut self.ends);
        self.ends = ends;
        // Decided again from the start.
        self.marks.clear();
        self.frozen_raw.clear();
        self.frozen_text.clear();
    }

    fn show(&mut self, whole: &str) -> String {
        whole.clone_into(&mut self.last_raw);
        let raw = match self.open_part(whole) {
            Some(rest) => rest,
            None => {
                self.thaw();
                whole
            }
        };
        let open = self.show_open(raw);
        let open = self.continued(open, raw);
        let all = self.after_frozen(&open);
        // Leave alone what lies before a sentence end well behind the
        // newest words: a long dictation then costs no more per partial
        // result than a short one.
        if self.words.len() > LIVE_OPEN_WORDS + 16 && !self.marks.is_empty() {
            use gtscribe_punct::Mark;
            let limit = (self.words.len() - LIVE_OPEN_WORDS).min(self.marks.len());
            let mut end = (0..limit)
                .rev()
                .find(|&j| matches!(self.marks[j], Mark::Period | Mark::Question));
            // Speech that goes on and on without a sentence end is settled
            // all the same, at a comma if there is one: the part gone
            // through for every partial result must not grow without limit.
            if end.is_none() && self.words.len() > LIVE_OPEN_WORDS + LIVE_UNSETTLED_MAX {
                end = (0..limit)
                    .rev()
                    .find(|&j| self.marks[j] == Mark::Comma)
                    .or(limit.checked_sub(1));
            }
            let shown: Vec<&str> = open.split_whitespace().collect();
            let last = end.and_then(|j| raw.split_whitespace().nth(j));
            // (Only if the text shown has that mark: when the marks
            // disturbed the words it is shown without them.)
            let closed = end.is_some_and(|j| {
                shown.len() == self.words.len()
                    && match self.marks[j] {
                        Mark::Period | Mark::Question => shown[j].ends_with(['.', '?']),
                        Mark::Comma => shown[j].ends_with(','),
                        Mark::None => true,
                    }
            });
            if let (Some(j), Some(last), true) = (end, last, closed) {
                // Where that word ends in the whole text.
                let upto = last.as_ptr() as usize + last.len() - whole.as_ptr() as usize;
                self.frozen_raw = whole[..upto].to_owned();
                if !self.frozen_text.is_empty() {
                    self.frozen_text.push(' ');
                }
                self.frozen_text.push_str(&shown[..=j].join(" "));
                self.frozen_pauses.extend(self.pauses.drain(..=j));
                self.frozen_cues.extend(self.cues.drain(..=j));
                self.frozen_ends.extend(self.ends.drain(..=j));
                self.words.drain(..=j);
                self.marks.drain(..=j);
            }
        }
        all
    }

    /// The text to show for `raw`, the part that is not left alone.
    fn show_open(&mut self, raw: &str) -> String {
        use gtscribe_punct::Mark;
        // Only capitalized: for text that is left alone, and if the marks
        // should ever disturb the words.
        let english = self.language().english;
        let plain = || {
            let options = gtscribe_text::Format::default();
            if english {
                gtscribe_text::format(raw, options)
            } else {
                gtscribe_text::format_other_language(raw, options)
            }
        };
        if left_alone(raw) {
            self.words.clear();
            self.marks.clear();
            self.pauses.clear();
            self.cues.clear();
            self.ends.clear();
            return plain();
        }
        let words: Vec<String> = raw.split_whitespace().map(str::to_lowercase).collect();
        // The mark after word i depends on the word after it, so it is kept
        // only while words 0..=i+1 are unchanged.
        let same = self
            .words
            .iter()
            .zip(&words)
            .take_while(|(a, b)| a == b)
            .count();
        self.marks.truncate(same.saturating_sub(1));
        // A pause stays with its word while the words up to it are kept.
        self.pauses.truncate(same);
        self.pauses.resize(words.len(), 0.0);
        self.cues.truncate(same);
        self.cues.resize(words.len(), 0.0);
        self.ends.truncate(same);
        self.ends.resize(words.len(), f64::NAN);
        let settled = words.len().saturating_sub(self.hold);
        if settled > self.marks.len() {
            let refs: Vec<&str> = words.iter().map(String::as_str).collect();
            // Only the marks not yet shown are worked out.
            let predicted = self.language().model.predict_cued_from(
                &refs,
                Some(&self.pauses),
                &self.cues,
                self.marks.len(),
            );
            self.marks
                .extend_from_slice(&predicted[self.marks.len()..settled]);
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
        let formatted = self.language().finish(&out, self.mid_sentence());
        if gtscribe_text::word_signature(&formatted) == gtscribe_text::word_signature(raw) {
            formatted
        } else {
            plain()
        }
    }

    /// `open`, the text shown for `raw_open`, as it follows the settled
    /// beginning: where that stops in the middle of a sentence, the first
    /// word loses the sentence capital it was given.
    fn continued(&self, open: String, raw_open: &str) -> String {
        let mid_sentence =
            !self.frozen_text.is_empty() && !self.frozen_text.ends_with(['.', '?', '!']);
        let lower = raw_open.chars().next().is_some_and(char::is_lowercase);
        let first = open.split_whitespace().next().unwrap_or("");
        if mid_sentence && lower && first != "I" && !first.starts_with("I'") {
            let mut chars = open.chars();
            let head: String = chars
                .next()
                .into_iter()
                .flat_map(char::to_lowercase)
                .collect();
            return format!("{head}{}", chars.as_str());
        }
        open
    }

    fn after_frozen(&self, open: &str) -> String {
        if self.frozen_text.is_empty() {
            open.to_owned()
        } else if open.is_empty() {
            self.frozen_text.clone()
        } else {
            format!("{} {open}", self.frozen_text)
        }
    }

    /// Text to show for the final result ([`auto_format_timed`] with the
    /// pauses reported so far); the punctuator is then ready for the next
    /// utterance.
    /// Text to show while the speaker is quiet after the newest words: the
    /// last partial result punctuated as if it were the final one, its last
    /// sentence's end (a question mark too) included. Nothing is kept: the
    /// next partial result is shown as usual. `None` before any words.
    pub fn at_rest(&self) -> Option<String> {
        (!self.last_raw.trim().is_empty()).then(|| self.clone().finish(&self.last_raw))
    }

    /// The last partial result given, as the recognizer wrote it.
    pub fn last_raw(&self) -> &str {
        &self.last_raw
    }

    pub fn finish(&mut self, raw: &str) -> String {
        self.last_raw.clear();
        // Pauses carry over to the final text as far as its words are the
        // same as the last partial's.
        // The final text covers all the audio: a pause still waiting was
        // after the last words shown.
        if let Some(&(end, seconds, cue)) = self.ahead.front() {
            self.pause_ended(seconds, end, cue);
        }
        self.ahead.clear();
        // The beginning of a long dictation that was settled while it was
        // spoken stays as it was shown: only the part still open is read
        // again as a whole. (Measured on long dictation from three kinds
        // of text: sentence ends closer to the references on two, a little
        // further on one, and half as many marks changed at the end;
        // docs/text-quality.md.)
        if !self.frozen_raw.is_empty() {
            if let Some(open) = self.open_part(raw).map(str::to_owned) {
                let same = self
                    .words
                    .iter()
                    .zip(open.split_whitespace())
                    .take_while(|(a, b)| **a == b.to_lowercase())
                    .count();
                let pauses: Vec<f32> = self.pauses[..same.min(self.pauses.len())].to_vec();
                let cues: Vec<f32> = self.cues[..same.min(self.cues.len())].to_vec();
                let text = format_part(&open, &pauses, &cues, self.language(), self.mid_sentence());
                let text = self.continued(text, &open);
                let all = self.after_frozen(&text);
                self.words.clear();
                self.marks.clear();
                self.pauses.clear();
                self.cues.clear();
                self.ends.clear();
                self.frozen_raw.clear();
                self.frozen_text.clear();
                self.frozen_pauses.clear();
                self.frozen_cues.clear();
                self.frozen_ends.clear();
                return self.language().spaced(all);
            }
        }
        self.thaw();
        let same = self
            .words
            .iter()
            .zip(raw.split_whitespace())
            .take_while(|(a, b)| **a == b.to_lowercase())
            .count();
        let pauses: Vec<f32> = self.pauses[..same].to_vec();
        let cues: Vec<f32> = self.cues[..same].to_vec();
        self.words.clear();
        self.marks.clear();
        self.pauses.clear();
        self.cues.clear();
        self.ends.clear();
        let language = self.language();
        language.spaced(format_part(raw, &pauses, &cues, language, false))
    }
}

#[cfg(test)]
mod tests {
    use super::{auto_format, auto_format_corrected, LivePunctuator, LIVE_HOLD_WORDS};
    use gtscribe_text::word_signature;

    #[test]
    fn punctuates_plain_dictation() {
        assert_eq!(
            auto_format("what time is it i think we should leave now"),
            "What time is it? I think we should leave now."
        );
        assert_eq!(auto_format(""), "");
    }

    #[test]
    fn grammar_is_fixed_after_punctuation() {
        assert_eq!(
            auto_format_corrected("they was late and i have went home"),
            "They were late and I have gone home."
        );
        assert_eq!(
            auto_format_corrected("it costs 3.50 today"),
            auto_format("it costs 3.50 today")
        );
    }

    #[test]
    fn numbers_with_commas_or_colons_are_not_punctuation() {
        assert_eq!(
            auto_format("it costs 3,000 dollars i think we should wait"),
            "It costs 3,000 dollars. I think we should wait."
        );
        assert_eq!(
            word_signature(&auto_format("the train leaves at 6:00 do you want to come")),
            word_signature("the train leaves at 6:00 do you want to come")
        );
        assert!(auto_format("the train leaves at 6:00 do you want to come").ends_with('?'));
        let decimal = auto_format("it costs 3.50 today i think");
        assert!(
            decimal.starts_with("It costs 3.50 today") && decimal.ends_with('.'),
            "{decimal}"
        );
        for punctuated in [
            "hello, world",
            "note: buy milk",
            "wait, 3,000",
            "1, 2 and 3",
            "a:b",
            "go to www.example.com now",
        ] {
            assert_eq!(
                auto_format(punctuated),
                gtscribe_text::format(punctuated, gtscribe_text::Format::default()),
                "{punctuated}"
            );
        }
        assert!(!super::left_alone(
            "3,000 and 6:00 and 12:30:45 and 3.50 and 1.2.3"
        ));
        for alone in [",3", "3,", "3, 4", "3.", "x@y.com", "`a`"] {
            assert!(super::left_alone(alone), "{alone}");
        }
    }

    #[test]
    fn interjections_are_set_off() {
        use super::interjection_commas as f;
        assert_eq!(
            f("Yeah I'm gonna head out now."),
            "Yeah, I'm gonna head out now."
        );
        assert_eq!(
            f("Ok. Ugh I'm so tired. Hey what's up?"),
            "Ok. Ugh, I'm so tired. Hey, what's up?"
        );
        for same in [
            "Hey Siri set a timer.",
            "Yeah.",
            "Yeah, right.",
            "I said yeah to it.",
            "Wow!",
            "Ünï yeah ok 🙂",
            "",
        ] {
            assert_eq!(f(same), same);
        }
    }

    #[test]
    fn leaves_structured_or_punctuated_text_to_the_formatter() {
        for raw in [
            "hello. how are you",
            "mail me at john@example.com today",
            "open www.example.com now",
            "line one\nline two",
            "use `git push` now",
        ] {
            let out = auto_format(raw);
            assert_eq!(
                out,
                gtscribe_text::format(raw, gtscribe_text::Format::default()),
                "{raw}"
            );
        }
    }

    /// Marks shown after words that are still present (and not last) in
    /// the next display but have lost or changed their mark.
    fn retractions(shown: &[String]) -> usize {
        let split = |s: &str| -> Vec<(String, char)> {
            s.split_whitespace()
                .map(|w| {
                    let m = w
                        .chars()
                        .last()
                        .filter(|c| matches!(c, '.' | '?' | ','))
                        .unwrap_or(' ');
                    (w.trim_end_matches(['.', '?', ',']).to_lowercase(), m)
                })
                .collect()
        };
        shown
            .windows(2)
            .map(|p| {
                let (a, b) = (split(&p[0]), split(&p[1]));
                (0..a.len().min(b.len().saturating_sub(1)))
                    .filter(|&i| a[i].0 == b[i].0 && a[i].1 != ' ' && a[i].1 != b[i].1)
                    .count()
            })
            .sum()
    }

    #[test]
    fn live_partials_grow_without_taking_marks_back() {
        let text =
            "what time is it i think we should leave now because the traffic gets bad after five \
                    do you want to drive or should i call a taxi";
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut live = LivePunctuator::new();
        let shown: Vec<String> = (1..=words.len())
            .map(|n| live.partial(&words[..n].join(" ")))
            .collect();
        assert_eq!(retractions(&shown), 0, "{shown:#?}");
        for (n, s) in shown.iter().enumerate() {
            assert_eq!(word_signature(s), word_signature(&words[..=n].join(" ")));
            assert!(
                !s.ends_with(['.', '?', ',']),
                "the newest words carry no mark: {s}"
            );
        }
        // The first sentence end shows up once enough words follow it.
        assert!(
            shown
                .last()
                .unwrap()
                .starts_with("What time is it? I think"),
            "{}",
            shown.last().unwrap()
        );
        let naive: Vec<String> = (1..=words.len())
            .map(|n| auto_format(&words[..n].join(" ")))
            .collect();
        assert!(
            retractions(&naive) > 5,
            "the problem this solves: {naive:#?}"
        );
        assert_eq!(live.finish(text), auto_format(text));
    }

    #[test]
    fn live_marks_wait_for_the_hold_words_and_survive_until_revised() {
        let mut live = LivePunctuator::new();
        let first = "what time is it i think";
        assert_eq!(live.partial("what time is it"), "What time is it");
        let shown = live.partial(&format!("{first} we should"));
        assert!(shown.starts_with("What time is it? I think"), "{shown}");
        assert_eq!(
            shown
                .split_whitespace()
                .rev()
                .take(LIVE_HOLD_WORDS)
                .filter(|w| w.ends_with(['.', '?', ',']))
                .count(),
            0
        );
        // The recognizer revises a word after the question: the mark stays.
        let revised = live.partial("what time is it i thought we should go");
        assert!(
            revised.starts_with("What time is it? I thought"),
            "{revised}"
        );
        // It revises the word right after the mark: decided again from scratch.
        let again = live.partial("what time is the meeting tomorrow morning at the office");
        assert!(!again.starts_with("What time is it?"), "{again}");
        assert_eq!(
            word_signature(&again),
            word_signature("what time is the meeting tomorrow morning at the office")
        );
    }

    #[test]
    fn at_rest_ends_the_sentence_without_keeping_it() {
        let mut live = LivePunctuator::new();
        assert_eq!(live.at_rest(), None);
        let shown = live.partial("what time is it");
        assert!(!shown.ends_with('?'), "{shown}");
        assert_eq!(live.at_rest().as_deref(), Some("What time is it?"));
        // The speaker goes on: shown as usual, nothing carried over.
        let more = live.partial("what time is it going to be when we get there");
        assert!(!more.contains("it?"), "{more}");
        live.finish("what time is it going to be when we get there");
        assert_eq!(live.at_rest(), None);
    }

    #[test]
    fn live_leaves_punctuated_or_structured_partials_alone_and_resets() {
        let mut live = LivePunctuator::new();
        live.partial("what time is it i think we should leave now");
        for raw in [
            "it costs 3,000 dollars. i think we",
            "mail me at john@example.com now please ok",
        ] {
            assert_eq!(
                live.partial(raw),
                gtscribe_text::format(raw, gtscribe_text::Format::default()),
                "{raw}"
            );
        }
        assert_eq!(live.partial(""), "");
        assert_eq!(live.finish(""), "");
    }

    #[test]
    fn live_never_changes_the_words() {
        let mut seed = 0x2468_ace0_1357_9bdfu64;
        let vocabulary = [
            "i", "you", "what", "is", "the", "and", "NASA", "don't", "école", "x", "42", "why",
            "ß", "ok", "yeah", "hey",
        ];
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
                assert_eq!(
                    word_signature(&live.partial(&raw)),
                    word_signature(&raw),
                    "{raw}"
                );
            }
        }
    }

    #[test]
    fn never_changes_the_words() {
        let mut seed = 0x1357_9bdf_2468_ace0u64;
        let vocabulary = [
            "i",
            "you",
            "what",
            "is",
            "the",
            "and",
            "NASA",
            "don't",
            "école",
            "x",
            "42",
            "why",
            "ß",
            "ok",
            "McDonald's",
            "e-mail",
        ];
        for _ in 0..3000 {
            let mut words = Vec::new();
            for _ in 0..1 + seed % 25 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                words.push(vocabulary[(seed % vocabulary.len() as u64) as usize]);
            }
            let raw = words.join(" ");
            assert_eq!(
                word_signature(&auto_format(&raw)),
                word_signature(&raw),
                "{raw}"
            );
        }
    }

    #[test]
    fn a_voice_cue_finds_the_word_of_its_pause() {
        let raw = "and so my fellow americans ask not what your country can do for you ask what you can do for your country";
        // The pause after "americans" ends 3.28 s into the audio; its cue
        // comes a third of a second later, before or after the partial
        // that puts the pause in its place.
        let run = |cue: f32, cue_first: bool| {
            let mut live = LivePunctuator::new();
            live.partial_at("and so my fellow americans", 2.9);
            live.pause_at(1.16, 3.28);
            if cue_first {
                live.cue_at(3.28, cue);
            }
            live.partial_at("and so my fellow americans ask", 3.7);
            if !cue_first {
                live.cue_at(3.28, cue);
            }
            assert_eq!(live.pauses[4], 1.16);
            assert_eq!(live.cues[4], cue);
            // A cue for no pause known is ignored.
            live.cue_at(1.0, 9.0);
            assert_eq!(
                live.cues.iter().filter(|&&c| c != 0.0).count(),
                usize::from(cue != 0.0)
            );
            live.finish(raw)
        };
        // (A pause of more than a second ends the sentence by itself; a
        // cue against it turns it back into a comma.)
        assert!(run(0.0, true).contains("Americans. Ask not"));
        for first in [true, false] {
            assert!(
                run(6.0, first).contains("Americans. Ask not"),
                "{}",
                run(6.0, first)
            );
            assert!(run(-6.0, first).contains("Americans, ask not"));
        }
        // Other languages leave the cues out (fitted on English speech).
        let bytes = include_bytes!("../../gtscribe-punct/model/en.bin");
        let other = std::sync::Arc::new(super::Language::from_model(bytes, "de_DE").unwrap());
        let mut live = LivePunctuator::new().in_language(other);
        live.partial_at("and so my fellow americans", 2.9);
        live.pause_at(1.16, 3.28);
        live.cue_at(3.28, 6.0);
        live.partial_at("and so my fellow americans ask", 3.7);
        let plain = super::auto_format_in(
            raw,
            &[0.0, 0.0, 0.0, 0.0, 1.16],
            &super::Language::from_model(bytes, "de_DE").unwrap(),
        );
        assert_eq!(live.finish(raw), plain);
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
        assert_eq!(
            word_signature(&done),
            word_signature("so my fellows americans ask what")
        );
        // With no pauses the final text is exactly auto_format's.
        assert_eq!(
            LivePunctuator::new().finish("what time is it i think we should leave now"),
            auto_format("what time is it i think we should leave now")
        );
        assert_eq!(
            super::auto_format_timed("what time is it i think we should leave now", &[]),
            auto_format("what time is it i think we should leave now")
        );
    }

    #[test]
    fn pauses_placed_by_their_position_in_the_audio() {
        // As when a recording is uploaded much faster than it plays: every
        // pause is known before the first words come back.
        let mut live = LivePunctuator::new();
        live.pause_at(0.6, 2.0);
        live.pause_at(0.9, 5.0);
        live.pause_at(0.4, 7.5);
        live.partial_at("so my", 0.8);
        assert_eq!(live.pauses, [0.0, 0.0]);
        live.partial_at("so my fellow americans", 1.6);
        // Up to a fifth of a second before the pause's end is before it.
        live.partial_at("so my fellow americans", 1.8);
        assert_eq!(live.pauses, [0.0; 4]);
        live.partial_at("so my fellow americans ask", 2.6);
        assert_eq!(live.pauses, [0.0, 0.0, 0.0, 0.6, 0.0]);
        // One result passes two pauses: both go to the words before it.
        live.partial_at("so my fellow americans ask not what your", 4.0);
        live.partial_at(
            "so my fellow americans ask not what your country can do",
            8.0,
        );
        assert_eq!(
            live.pauses,
            [0.0, 0.0, 0.0, 0.6, 0.0, 0.0, 0.0, 0.9, 0.0, 0.0, 0.0]
        );
        assert!(live.ahead.is_empty());
        // A pause the partials never passed is settled by the final text.
        live.pause_at(1.1, 9.0);
        let done = live.finish("so my fellow americans ask not what your country can do for you");
        assert!(live.ahead.is_empty() && live.pauses.is_empty());
        assert_eq!(
            word_signature(&done),
            word_signature("so my fellow americans ask not what your country can do for you")
        );
        // The same pauses given as they happen (live) give the same marks.
        let mut by_arrival = LivePunctuator::new();
        by_arrival.partial("so my fellow americans");
        by_arrival.pause(0.6);
        by_arrival.partial("so my fellow americans ask not what your");
        by_arrival.pause(0.9);
        by_arrival.partial("so my fellow americans ask not what your country can do");
        by_arrival.pause(1.1);
        assert_eq!(
            by_arrival.finish("so my fellow americans ask not what your country can do for you"),
            done
        );
    }

    #[test]
    fn packed_word_lists_hold_exactly_the_listed_words() {
        let plain = [
            include_str!("../data/lower-case-words.txt"),
            include_str!("../data/upper-case-words.txt"),
        ];
        for (packed, plain) in [&super::LOWER_CASE_WORDS, &super::UPPER_CASE_WORDS]
            .into_iter()
            .zip(plain)
        {
            let lines: Vec<&str> = plain.lines().collect();
            assert_eq!(packed.words(), lines);
            for w in &lines {
                assert!(packed.contains(w), "{w}");
                assert!(!packed.contains(&format!("{w}qz")));
                assert_eq!(
                    packed.contains(&w[..w.len() - 1]),
                    lines.binary_search(&&w[..w.len() - 1]).is_ok()
                );
            }
            assert!(
                !packed.contains("") && !packed.contains("aaaaaa") && !packed.contains("zzzzzzzz")
            );
        }
    }

    #[test]
    fn spanish_questions_get_their_opening_mark() {
        assert_eq!(
            super::opening_marks("Qué hora es? Creo que nos vamos. Vienes?", false),
            "\u{bf}Qué hora es? Creo que nos vamos. \u{bf}Vienes?"
        );
        // A question that began before this text has its opening elsewhere;
        // one already marked is not marked twice; an unfinished one waits.
        assert_eq!(
            super::opening_marks("hora es? \u{bf}Vienes? Y tú", true),
            "hora es? \u{bf}Vienes? Y tú"
        );
    }

    #[test]
    fn long_pauses_between_sentences_end_them() {
        // Dictation with a stop of two seconds between sentences: full
        // stops, not one sentence strung together with commas.
        let raw = "the meeting went well and everyone agreed on the budget \
                   the next step is hiring two engineers before the summer \
                   after that we will look at the office again";
        let mut pauses = vec![0.0; raw.split_whitespace().count()];
        pauses[9] = 2.0;
        pauses[19] = 2.2;
        let text = super::auto_format_timed(raw, &pauses);
        assert!(text.contains("budget. The next step"), "{text}");
        assert!(text.contains("summer. After that"), "{text}");
        // Stops of a third of a second in the same places may give
        // commas, and must not give sentence ends the words do not have.
        pauses[9] = 0.35;
        pauses[19] = 0.35;
        let short = super::auto_format_timed(raw, &pauses);
        assert!(
            short.matches('.').count() <= auto_format(raw).matches('.').count(),
            "{short}"
        );
    }

    #[test]
    fn german_counts_pauses_for_less() {
        let bytes = include_bytes!("../../gtscribe-punct/model/en.bin");
        let german = super::Language::from_model(bytes, "de_DE").unwrap();
        let other = super::Language::from_model(bytes, "es_ES").unwrap();
        let (end, comma) = german.model.options.pause.logits(0.6);
        let (other_end, other_comma) = other.model.options.pause.logits(0.6);
        assert!(comma < other_comma && end < other_end);
    }

    #[test]
    fn turkish_sentences_start_with_a_dotted_capital() {
        // (The English model stands in for a Turkish one.)
        let bytes = include_bytes!("../../gtscribe-punct/model/en.bin");
        let turkish = super::Language::from_model(bytes, "tr_TR").unwrap();
        assert_eq!(
            turkish.sentences("istanbul güzel. ılık bir gün"),
            "İstanbul güzel. Ilık bir gün"
        );
        let other = super::Language::from_model(bytes, "pl_PL").unwrap();
        assert_eq!(other.sentences("i tak. i nie"), "I tak. I nie");
        assert!(super::auto_format_in("istanbul is far", &[], &turkish).starts_with("İstanbul"));
    }

    #[test]
    fn hindi_and_arabic_get_the_marks_of_their_script() {
        // (The English model stands in for a Hindi and an Arabic one.)
        let bytes = include_bytes!("../../gtscribe-punct/model/en.bin");
        let raw = "what time is it i think we should leave now";
        let hindi = std::sync::Arc::new(super::Language::from_model(bytes, "hi_IN").unwrap());
        assert_eq!(
            super::auto_format_in(raw, &[], &hindi),
            "What time is it? I think we should leave now\u{964}"
        );
        let arabic = super::Language::from_model(bytes, "ar-EG").unwrap();
        assert_eq!(
            super::auto_format_in(raw, &[], &arabic),
            "What time is it\u{61f} I think we should leave now."
        );
        // Only marks that close a word: numbers and addresses stay.
        assert_eq!(
            super::Marks::Danda.written("It costs 3.5 at example.com. Yes."),
            "It costs 3.5 at example.com\u{964} Yes\u{964}"
        );
        assert_eq!(
            super::Marks::Arabic.written("1,5 or 2, see a.com/p?x=1, ok? (No?)"),
            "1,5 or 2\u{60c} see a.com/p?x=1\u{60c} ok\u{61f} (No\u{61f})"
        );
        assert_eq!(super::Marks::Plain.written("a, b? c."), "a, b? c.");
        // Live: the marks come as the script writes them, the words stay
        // lined up over a long dictation.
        let mut live = LivePunctuator::new().in_language(hindi);
        let mut said = String::new();
        let mut shown = String::new();
        for _ in 0..30 {
            for word in raw.split(' ') {
                if !said.is_empty() {
                    said.push(' ');
                }
                said.push_str(word);
                shown = live.partial(&said);
                assert!(!shown.contains('.'), "{shown}");
            }
        }
        assert!(shown.matches('\u{964}').count() >= 25, "{shown}");
        let done = live.finish(&said);
        assert!(done.ends_with('\u{964}') && !done.contains('.'), "{done}");
        assert_eq!(word_signature(&done), word_signature(&said));
    }

    #[test]
    fn french_questions_get_a_no_break_space_before_the_mark() {
        // (The English model stands in for a French one.)
        let bytes = include_bytes!("../../gtscribe-punct/model/en.bin");
        let raw = "what time is it i think we should leave now";
        let french = std::sync::Arc::new(super::Language::from_model(bytes, "fr_FR").unwrap());
        assert_eq!(
            super::auto_format_in(raw, &[], &french),
            "What time is it\u{a0}? I think we should leave now."
        );
        // A "?" inside a web address is not a question mark.
        assert_eq!(
            super::auto_format_in("regarde example.com/page?id=3 ce soir", &[], &french),
            "Regarde example.com/page?id=3 ce soir"
        );
        for canadian in ["fr_CA", "fr-ca"] {
            let language = super::Language::from_model(bytes, canadian).unwrap();
            assert_eq!(
                super::auto_format_in(raw, &[], &language),
                "What time is it? I think we should leave now."
            );
        }
        // Live: the space comes with the mark, the words stay lined up over
        // a long dictation, and the final text has every mark spaced.
        let mut live = LivePunctuator::new().in_language(french);
        let mut said = String::new();
        let mut shown = String::new();
        for round in 0..30 {
            for word in raw.split(' ') {
                if !said.is_empty() {
                    said.push(' ');
                }
                said.push_str(word);
                shown = live.partial(&said);
                assert_eq!(
                    word_signature(&shown),
                    word_signature(&said),
                    "round {round}"
                );
                assert!(!shown.contains("it?"), "{shown}");
            }
        }
        assert!(shown.matches("it\u{a0}?").count() >= 29, "{shown}");
        let last = live.finish(&said);
        assert_eq!(word_signature(&last), word_signature(&said));
        assert_eq!(last.matches("it\u{a0}?").count(), 30, "{last}");
        assert!(!last.contains("it?"));
    }

    #[test]
    fn another_language_uses_its_model_without_the_english_steps() {
        // (The English model stands in for another language's here: what
        // is tested is which steps run around it.)
        let bytes = include_bytes!("../../gtscribe-punct/model/en.bin");
        let spanish = std::sync::Arc::new(super::Language::from_model(bytes, "es_ES").unwrap());
        let other = super::Language::from_model(bytes, "de-DE").unwrap();
        let raw = "what time is it i think we should leave now";
        assert_eq!(
            super::auto_format_in(raw, &[], &spanish),
            "\u{bf}What time is it? I think we should leave now."
        );
        assert_eq!(
            super::auto_format_in(raw, &[], &other),
            "What time is it? I think we should leave now."
        );
        // No English word lists: a capital the recognizer wrote stays.
        assert_eq!(
            super::auto_format_in("a cold Lucid indifference", &[], &other),
            "A cold Lucid indifference."
        );
        assert_eq!(
            auto_format("a cold Lucid indifference"),
            "A cold lucid indifference."
        );
        assert!(super::Language::from_model(b"nothing", "fr").is_err());
        // Live: the same, and the opening mark comes with the closing one.
        let mut live = LivePunctuator::new().in_language(spanish);
        let words: Vec<&str> = raw.split(' ').collect();
        let mut shown = String::new();
        for n in 1..=words.len() {
            shown = live.partial(&words[..n].join(" "));
        }
        assert!(
            shown.starts_with("\u{bf}What time is it? I think"),
            "{shown}"
        );
        assert_eq!(
            live.finish(raw),
            "\u{bf}What time is it? I think we should leave now."
        );
    }

    #[test]
    fn stray_capitals_are_lowered_and_missing_ones_added() {
        assert_eq!(
            super::fix_capitals("we fly to paris on monday and back before christmas."),
            "we fly to Paris on Monday and back before Christmas."
        );
        assert_eq!(
            super::fix_capitals("A cold indifference, the Free choice."),
            "A cold indifference, the free choice."
        );
        // Sentence starts, names and titles beside another capital, and
        // words that are often capitalized stay as they are.
        assert_eq!(
            super::fix_capitals("Free at last. The Amazon is long. Grace came."),
            "Free at last. The Amazon is long. Grace came."
        );
        assert_eq!(
            super::fix_capitals("I think Will Smith said I'm fine."),
            "I think Will Smith said I'm fine."
        );
        assert_eq!(
            super::fix_capitals("NASA and iPhone stay"),
            "NASA and iPhone stay"
        );
        assert_eq!(
            super::fix_capitals("Buffalo Place sponsors it. The Free one."),
            "Buffalo Place sponsors it. The free one."
        );
    }
    /// A long dictation, a few words more with every partial result.
    fn long_dictation() -> Vec<String> {
        let sentences = [
            "what time is it",
            "i think we should leave now",
            "the weather was fine when we set out this morning",
            "do you want me to bring anything",
            "she said that the meeting had been moved to friday",
            "can you tell me where the station is",
        ];
        (0..40)
            .flat_map(|i| {
                sentences[i % sentences.len()]
                    .split(' ')
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn marks_of(text: &str) -> Vec<(String, char)> {
        text.split_whitespace()
            .map(|w| {
                let mark = w
                    .chars()
                    .last()
                    .filter(|c| matches!(c, '.' | '?' | ','))
                    .unwrap_or(' ');
                (w.trim_end_matches(['.', '?', ',']).to_lowercase(), mark)
            })
            .collect()
    }

    #[test]
    fn the_beginning_of_a_long_dictation_is_left_alone_and_nothing_changes_for_the_reader() {
        let words = long_dictation();
        let mut live = LivePunctuator::new();
        let mut previous: Vec<(String, char)> = Vec::new();
        let mut raw = String::new();
        for (i, word) in words.iter().enumerate() {
            if i > 0 {
                raw.push(' ');
            }
            raw.push_str(word);
            let shown = live.partial(&raw);
            assert_eq!(word_signature(&shown), word_signature(&raw), "at {i}");
            let now = marks_of(&shown);
            // No mark shown before is taken back, and no word loses its place.
            for (k, (w, mark)) in previous
                .iter()
                .enumerate()
                .take(previous.len().saturating_sub(1))
            {
                assert_eq!(&now[k].0, w);
                if *mark != ' ' {
                    assert_eq!(
                        now[k].1, *mark,
                        "mark after word {k} at partial {i}: {shown}"
                    );
                }
            }
            previous = now;
        }
        // Most of it is no longer gone through, up to a sentence end.
        let frozen = live.frozen_raw.split_whitespace().count();
        assert!(
            frozen > words.len() - 120 && frozen < words.len() - 40,
            "{frozen} of {}",
            words.len()
        );
        assert!(live.frozen_text.ends_with(['.', '?']));
        assert_eq!(live.frozen_pauses.len(), frozen);
        assert_eq!(live.words.len(), words.len() - frozen);
        // The final text is all of it.
        let last = live.finish(&raw);
        assert_eq!(word_signature(&last), word_signature(&raw));
        assert!(last.ends_with('.') || last.ends_with('?'));
        assert!(live.frozen_raw.is_empty() && live.words.is_empty());
    }

    #[test]
    fn the_final_text_keeps_the_settled_beginning_as_it_was_shown() {
        let words = long_dictation();
        let raw = words.join(" ");
        let mut live = LivePunctuator::new();
        for n in 1..=words.len() {
            live.partial(&words[..n].join(" "));
        }
        let settled = live.frozen_text.clone();
        assert!(settled.split_whitespace().count() > 100);
        let last = live.finish(&raw);
        // What the speaker saw settle is not written again.
        assert!(last.starts_with(&settled), "{last}");
        assert_eq!(word_signature(&last), word_signature(&raw));
        assert!(last.ends_with('.') || last.ends_with('?'));
        // Ready for the next utterance.
        assert!(live.frozen_raw.is_empty() && live.frozen_text.is_empty());
        assert!(live.frozen_pauses.is_empty() && live.words.is_empty());
        assert_eq!(live.partial("what time is it"), "What time is it");

        // A final text whose beginning is not what was settled is read as
        // a whole.
        let mut live = LivePunctuator::new();
        for n in 1..=words.len() {
            live.partial(&words[..n].join(" "));
        }
        let changed = format!("well {raw}");
        let last = live.finish(&changed);
        assert_eq!(word_signature(&last), word_signature(&changed));
        assert_eq!(last, auto_format(&changed));
    }

    #[test]
    fn a_change_in_the_part_left_alone_is_followed() {
        let words = long_dictation();
        let mut live = LivePunctuator::new();
        let mut raw = String::new();
        for word in &words[..150] {
            if !raw.is_empty() {
                raw.push(' ');
            }
            raw.push_str(word);
            live.partial(&raw);
        }
        assert!(!live.frozen_raw.is_empty());
        // The recognizer changes its mind about the third word.
        let changed = raw.replacen("is it", "was it", 1);
        let shown = live.partial(&changed);
        assert_eq!(word_signature(&shown), word_signature(&changed));
        assert!(shown.to_lowercase().starts_with("what time was it"));
        // And a new utterance starts from nothing.
        let fresh = live.partial("hello there");
        assert_eq!(word_signature(&fresh), word_signature("hello there"));
    }

    #[test]
    fn speech_without_a_sentence_end_is_settled_all_the_same() {
        // Nothing here ends a sentence; the part gone through for every
        // partial result stays bounded, nothing shown is taken back, and
        // no capital appears where the settled part stops.
        let words: Vec<&str> = "and then the dog and the cat and the bird went over the hill"
            .split(' ')
            .cycle()
            .take(400)
            .collect();
        let mut live = LivePunctuator::new();
        let mut raw = String::new();
        let mut previous: Vec<(String, char)> = Vec::new();
        let mut longest = 0;
        for (i, word) in words.iter().enumerate() {
            if i > 0 {
                raw.push(' ');
            }
            raw.push_str(word);
            let shown = live.partial(&raw);
            assert_eq!(word_signature(&shown), word_signature(&raw), "at {i}");
            longest = longest.max(live.words.len());
            let capitals = shown
                .split_whitespace()
                .skip(1)
                .filter(|w| w.starts_with(char::is_uppercase))
                .count();
            let ends = shown.matches(['.', '?']).count();
            assert!(capitals <= ends, "{shown}");
            let now = marks_of(&shown);
            for (k, (_, mark)) in previous
                .iter()
                .enumerate()
                .take(previous.len().saturating_sub(1))
            {
                if *mark != ' ' {
                    assert_eq!(now[k].1, *mark, "mark after word {k} at partial {i}");
                }
            }
            previous = now;
        }
        assert!(
            longest <= 48 + 64 + 2,
            "{longest} words gone through at once"
        );
        assert!(live.frozen_raw.split_whitespace().count() > 250);
        let last = live.finish(&raw);
        assert_eq!(word_signature(&last), word_signature(&raw));
    }

    #[test]
    fn one_pause_does_not_cost_the_rest_of_a_dictation_its_sentence_ends() {
        // The speaker stops once to think and then dictates without a
        // break: away from that pause the text decides, sentences end, and
        // the beginning settles.
        let words = long_dictation();
        let mut live = LivePunctuator::new();
        let mut raw = String::new();
        let mut shown = String::new();
        for (i, word) in words[..150].iter().enumerate() {
            if !raw.is_empty() {
                raw.push(' ');
            }
            raw.push_str(word);
            shown = live.partial(&raw);
            if i == 9 {
                live.pause(2.0);
            }
        }
        let ends_after_the_pause = shown
            .split_whitespace()
            .skip(40)
            .filter(|w| w.ends_with(['.', '?']))
            .count();
        assert!(ends_after_the_pause >= 10, "{shown}");
        assert!(live.frozen_pauses.len() > 10);
        assert_eq!(live.frozen_pauses[9], 2.0);
    }

    #[test]
    fn pauses_survive_the_part_left_alone() {
        let words = long_dictation();
        // The speaker pauses half a second after every sentence (they are
        // 4, 6, 10, 7, 10 and 8 words long, over and over), and two
        // seconds after the second.
        let mut ends = Vec::new();
        let mut at = 0;
        for length in [4, 6, 10, 7, 10, 8].iter().cycle() {
            at += length;
            if at > 150 {
                break;
            }
            ends.push(at - 1);
        }
        let mut live = LivePunctuator::new();
        let mut raw = String::new();
        for (i, word) in words[..150].iter().enumerate() {
            if !raw.is_empty() {
                raw.push(' ');
            }
            raw.push_str(word);
            live.partial(&raw);
            if i == 9 {
                live.pause(2.0);
            } else if ends.contains(&i) {
                live.pause(0.5);
            }
        }
        assert!(live.frozen_pauses.len() > 10);
        assert_eq!(live.frozen_pauses[9], 2.0);
        for (i, pause) in live.frozen_pauses.iter().enumerate() {
            let expected = match i {
                9 => 2.0,
                i if ends.contains(&i) => 0.5,
                _ => 0.0,
            };
            assert_eq!(*pause, expected, "after word {i}");
        }
    }
}
