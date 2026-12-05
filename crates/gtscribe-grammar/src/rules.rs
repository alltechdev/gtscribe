//! The rules. Each one looks at a few neighbouring words and only fires in
//! a context where the fix is certain; everything else is left alone.

use crate::lexicon::{self as lx, Form};
use crate::{words, Category, Gap, Suggestion, Word};

/// Words that may come before the subject at the start of a sentence.
const LEADERS: &[&str] = &[
    "honestly",
    "actually",
    "basically",
    "well",
    "so",
    "but",
    "and",
    "obviously",
    "apparently",
    "luckily",
    "sadly",
    "maybe",
    "also",
    "yeah",
    "ok",
    "okay",
];

const PLURAL_SUBJECTS: &[&str] = &["we", "they", "you"];
const SINGULAR_SUBJECTS: &[&str] = &["he", "she", "it"];

const DETERMINERS: &[&str] = &[
    "the", "my", "our", "your", "his", "her", "their", "these", "those",
];
const PLURAL_NOUNS: &[&str] = &[
    "kids",
    "parents",
    "children",
    "people",
    "guys",
    "friends",
    "students",
    "teachers",
    "boys",
    "girls",
    "dogs",
    "cats",
    "men",
    "women",
    "neighbors",
    "neighbours",
];

/// Repeated by accident; "that that", "had had" and emphatic repeats are
/// real English and are not listed, nor are "you" and "it", which can end
/// one clause and start the next ("I came to you you left the door open").
const DOUBLED: &[&str] = &[
    "the", "a", "an", "to", "on", "in", "of", "and", "my", "she", "he", "i", "is", "at", "for",
    "with", "we", "they", "or", "but", "are", "was", "be", "this", "your", "our", "from", "by",
    "as", "if",
];

const HAVE_FORMS: &[&str] = &[
    "have", "has", "had", "haven't", "hasn't", "hadn't", "i've", "we've", "they've", "you've",
    "he's", "she's", "it's", "who's",
];
/// Past forms that are fine after "have" in everyday speech, or that are
/// usually something else.
const NOT_AFTER_HAVE: &[&str] = &[
    "was", "were", "got", "forgot", "broke", "woke", "proved", "showed",
];
const RELATIVE_HEAD: &[&str] = &[
    "the", "a", "an", "my", "our", "your", "his", "her", "their", "this", "that", "these", "those",
    "every", "some", "any",
];
const DO_FORMS: &[&str] = &["did", "didn't", "does", "doesn't", "don't"];
const MODALS: &[&str] = &[
    "can",
    "could",
    "should",
    "would",
    "must",
    "might",
    "will",
    "may",
    "can't",
    "couldn't",
    "shouldn't",
    "wouldn't",
    "won't",
];
const OF_MODALS: &[&str] = &[
    "could",
    "should",
    "would",
    "must",
    "might",
    "couldn't",
    "shouldn't",
    "wouldn't",
];
/// What can follow the verb "saw"; "saw blades" is not in here.
const SAW_OBJECTS: &[&str] = &[
    "it",
    "him",
    "her",
    "them",
    "that",
    "this",
    "the",
    "you",
    "a",
    "an",
    "anything",
    "something",
    "everything",
    "nothing",
    "me",
    "us",
    "my",
    "your",
];

/// Start with a vowel letter but a consonant sound.
const YOU_SOUND: &[&str] = &[
    "university",
    "universities",
    "universal",
    "universe",
    "unicorn",
    "unicorns",
    "unique",
    "unit",
    "units",
    "united",
    "union",
    "uniform",
    "unicycle",
    "user",
    "users",
    "username",
    "use",
    "used",
    "useful",
    "useless",
    "usual",
    "utility",
    "utensil",
    "utopia",
    "european",
    "euro",
    "europe",
    "eulogy",
    "euphemism",
    "ukulele",
    "one",
    "once",
    "ubiquitous",
    "unanimous",
    "unilateral",
    "usb",
    "url",
    "uri",
    "uuid",
];
/// Start with a silent h.
const SILENT_H: &[&str] = &[
    "hour",
    "hours",
    "hourly",
    "honest",
    "honestly",
    "honor",
    "honour",
    "honorable",
    "heir",
    "heirloom",
];
/// Both articles are in use.
const EITHER_ARTICLE: &[&str] = &[
    "historic",
    "historical",
    "hotel",
    "herb",
    "herbal",
    "homage",
];
/// After "a" these are not nouns, so "a" is a letter or a label.
const NOT_AFTER_ARTICLE: &[&str] = &[
    "a",
    "about",
    "above",
    "across",
    "after",
    "again",
    "against",
    "all",
    "along",
    "already",
    "also",
    "although",
    "always",
    "am",
    "among",
    "an",
    "and",
    "any",
    "anybody",
    "anyone",
    "anything",
    "anyway",
    "are",
    "aren't",
    "around",
    "as",
    "at",
    "e",
    "each",
    "either",
    "else",
    "every",
    "everybody",
    "everyone",
    "everything",
    "everywhere",
    "except",
    "i",
    "i'd",
    "i'll",
    "i'm",
    "i've",
    "if",
    "in",
    "into",
    "is",
    "isn't",
    "it",
    "it'd",
    "it'll",
    "it's",
    "its",
    "itself",
    "o",
    "of",
    "off",
    "oh",
    "ok",
    "okay",
    "on",
    "onto",
    "or",
    "our",
    "ours",
    "out",
    "over",
    "u",
    "uh",
    "um",
    "under",
    "unless",
    "until",
    "up",
    "upon",
    "us",
    "usually",
    "was",
];
/// "option a", "plan a": a label, not an article.
const LABEL_BEFORE: &[&str] = &[
    "option", "plan", "vitamin", "grade", "type", "class", "section", "part", "point", "step",
    "exhibit", "group",
];
/// Not "I": after "a" it is nearly always the speaker starting over ("had a I mean").
const VOWEL_LETTER_NAMES: &[&str] = &["A", "E", "F", "H", "L", "M", "N", "O", "R", "S", "X"];

const ITS_IS: &[&str] = &[
    "a", "an", "the", "not", "been", "going", "gonna", "really", "so", "very", "too", "just",
    "also", "always", "never", "in", "on", "about", "ok", "okay", "fine", "raining",
];
const ITS_OWNED: &[&str] = &["own", "name", "paw", "tail", "flag", "cache"];
const WAY_BEFORE: &[&str] = &[
    "on", "in", "along", "lost", "made", "found", "finds", "makes",
];

const BE_PRESENT_PAST: &[&str] = &[
    "is", "are", "was", "were", "isn't", "aren't", "wasn't", "weren't",
];
const OWNED: &[&str] = &[
    "own", "keys", "house", "car", "phone", "phones", "kids", "parents", "names", "name",
    "friends", "family", "dog", "cat", "job", "jobs", "homework", "money", "minds", "mind",
    "lives", "hands", "heads", "eyes", "turn", "fault", "problem", "email", "address", "number",
    "account", "password", "order", "friend", "mom", "dad", "wife", "husband",
];
const YOUR_ARE: &[&str] = &[
    "gonna", "not", "a", "an", "the", "so", "very", "too", "really",
];
const YOUR_ARE_LAST: &[&str] = &[
    "welcome", "right", "wrong", "late", "early", "crazy", "awesome", "amazing", "funny",
    "correct", "fired", "hired", "kidding", "joking",
];
const SAY_THINK: &[&str] = &[
    "think", "thinks", "thought", "know", "knew", "say", "said", "says", "guess", "hope", "bet",
    "believe", "mean", "sorry", "heard", "if", "because", "when", "since", "that", "and", "but",
    "so",
];

const TOO_BEFORE: &[&str] = &[
    "is", "are", "was", "were", "be", "been", "am", "it's", "that's", "i'm", "you're", "we're",
    "they're", "he's", "she's", "way", "far",
];
const TOO_AFTER: &[&str] = &[
    "much",
    "many",
    "late",
    "early",
    "heavy",
    "big",
    "small",
    "hot",
    "cold",
    "hard",
    "easy",
    "long",
    "short",
    "fast",
    "slow",
    "expensive",
    "loud",
    "tired",
    "busy",
    "old",
    "young",
    "good",
    "bad",
    "far",
    "high",
    "low",
    "soon",
    "few",
    "little",
];
const TO_BEFORE: &[&str] = &[
    "want", "wants", "wanted", "need", "needs", "needed", "going", "like", "try", "trying",
    "tried", "able", "used", "supposed", "hope", "plan", "decided",
];
const QUESTION_WORDS: &[&str] = &[
    "what", "who", "whom", "where", "which", "how", "when", "why",
];

const COMPARATIVES: &[&str] = &[
    "taller", "better", "more", "less", "bigger", "smaller", "faster", "slower", "older",
    "younger", "higher", "lower", "worse", "other", "longer", "shorter", "cheaper", "easier",
    "harder", "greater", "fewer", "larger",
];
const THAN_AFTER: &[&str] = &[
    "me", "him", "her", "us", "them", "you", "i", "ever", "nothing", "anything", "that", "this",
    "it", "before", "usual", "expected", "a", "the", "my", "his", "most", "any", "half", "twice",
    "one", "two", "three",
];
const THEN_BEFORE: &[&str] = &["and", "back", "since", "until", "till"];

struct Checker<'a> {
    text: &'a str,
    w: Vec<Word<'a>>,
    /// For each word, the index of the first word of its sentence and one
    /// past the last.
    span: Vec<(usize, usize)>,
    out: Vec<Suggestion>,
}

fn cap_like(original: &str, replacement: &str) -> String {
    let upper = original.chars().next().is_some_and(char::is_uppercase);
    let mut chars = replacement.chars();
    match chars.next() {
        Some(first) if upper => first.to_uppercase().chain(chars).collect(),
        _ => replacement.to_string(),
    }
}

impl<'a> Checker<'a> {
    fn new(text: &'a str) -> Self {
        let w = words(text);
        let mut span = vec![(0, 0); w.len()];
        let mut start = 0;
        for i in 0..=w.len() {
            if i == w.len() || (i > 0 && w[i].gap == Gap::Sentence) {
                for s in &mut span[start..i] {
                    *s = (start, i);
                }
                start = i;
            }
        }
        Checker {
            text,
            w,
            span,
            out: Vec::new(),
        }
    }

    /// Replace words `i..=j` (the capital of the first word is kept).
    fn add(&mut self, i: usize, j: usize, replacement: &str, rule: &str, category: Category) {
        if self.w[i..=j].iter().any(|w| w.protected) {
            return;
        }
        let (start, end) = (self.w[i].start, self.w[j].end);
        self.out.push(Suggestion {
            start,
            end,
            original: self.text[start..end].to_string(),
            replacements: vec![cap_like(self.w[i].text, replacement)],
            rule: rule.to_string(),
            category,
        });
    }

    /// The word after `i`, when only spaces separate them.
    fn next(&self, i: usize) -> Option<&Word<'a>> {
        self.w.get(i + 1).filter(|n| n.gap == Gap::Space)
    }

    /// The word before `i`, when only spaces separate them.
    fn prev(&self, i: usize) -> Option<&Word<'a>> {
        (i > 0 && self.w[i].gap == Gap::Space).then(|| &self.w[i - 1])
    }

    fn next_is(&self, i: usize, list: &[&str]) -> bool {
        self.next(i).is_some_and(|n| n.any(list))
    }

    fn prev_is(&self, i: usize, list: &[&str]) -> bool {
        self.prev(i).is_some_and(|p| p.any(list))
    }

    fn is_last(&self, i: usize) -> bool {
        i + 1 == self.span[i].1
    }

    /// First index at or after `j` that is not an adverb, staying inside
    /// the sentence and on space-separated words.
    fn skip_adverbs(&self, mut j: usize, end: usize) -> Option<usize> {
        while j < end && self.w[j].gap == Gap::Space && self.w[j].any(lx::ADVERBS) {
            j += 1;
        }
        (j < end && self.w[j].gap == Gap::Space).then_some(j)
    }

    fn has_tense_cue(&self, i: usize) -> bool {
        let (s, e) = self.span[i];
        self.w[s..e].iter().any(|w| w.any(lx::TENSE_CUES))
    }

    /// Is word `i` where a subject stands: first in the sentence, or right
    /// after a leading "honestly", "so", "and" ...
    fn subject_position(&self, i: usize) -> bool {
        let s = self.span[i].0;
        i == s || (i == s + 1 && self.w[s].any(LEADERS))
    }

    fn agreement(&mut self) {
        for i in 0..self.w.len() {
            let (s, e) = self.span[i];
            // "Was they at home?"
            if i == s && self.next_is(i, PLURAL_SUBJECTS) {
                let fix = match self.w[i].lower.as_str() {
                    "was" => Some("were"),
                    "is" => Some("are"),
                    _ => None,
                };
                if let Some(fix) = fix {
                    self.add(i, i, fix, "question-agreement", Category::Agreement);
                }
            }
            // "The kids was playing."
            if i == s && self.w[i].any(DETERMINERS) && self.next_is(i, PLURAL_NOUNS) {
                if let Some(v) = self.next(i + 1) {
                    let fix = match v.lower.as_str() {
                        "was" => Some("were"),
                        "is" => Some("are"),
                        "has" => Some("have"),
                        _ => None,
                    };
                    if let Some(fix) = fix {
                        self.add(
                            i + 2,
                            i + 2,
                            fix,
                            "plural-noun-agreement",
                            Category::Agreement,
                        );
                    }
                }
            }
            if !self.subject_position(i) {
                continue;
            }
            let subject = self.w[i].lower.clone();
            let first = subject == "i";
            let singular = SINGULAR_SUBJECTS.contains(&subject.as_str());
            let indefinite = lx::INDEFINITE_SINGULAR.contains(&subject.as_str());
            let plural = PLURAL_SUBJECTS.contains(&subject.as_str());
            if !(first || singular || indefinite || plural) {
                continue;
            }
            let Some(j) = self.skip_adverbs(i + 1, e) else {
                continue;
            };
            if self.w[j]
                .text
                .chars()
                .next()
                .is_some_and(char::is_uppercase)
            {
                continue;
            }
            let verb = self.w[j].lower.clone();
            let cue = self.has_tense_cue(i);
            let fix: Option<String> = if first {
                match verb.as_str() {
                    "is" | "are" => Some("am".into()),
                    "has" => Some("have".into()),
                    "doesn't" | "doesnt" => Some("don't".into()),
                    "does" => None,
                    _ => lx::s3_verb(&verb).map(|v| v.base.clone()),
                }
            } else if plural {
                match verb.as_str() {
                    "is" => Some("are".into()),
                    "was" => Some("were".into()),
                    "has" => Some("have".into()),
                    "doesn't" | "doesnt" => Some("don't".into()),
                    "does" => None,
                    _ => lx::s3_verb(&verb).map(|v| v.base.clone()),
                }
            } else if indefinite {
                match verb.as_str() {
                    "are" => Some("is".into()),
                    "have" if !cue => Some("has".into()),
                    _ => None,
                }
            } else {
                match verb.as_str() {
                    "are" => Some("is".into()),
                    "don't" | "dont" => Some("doesn't".into()),
                    "have" if !cue => Some("has".into()),
                    "do" if !cue && self.next(j).is_some() => Some("does".into()),
                    "be" | "have" | "do" => None,
                    _ if cue || lx::past_equals_base(&verb) => None,
                    _ => lx::base_verb(&verb).map(|v| v.s3.clone()),
                }
            };
            if let Some(fix) = fix {
                self.add(j, j, &fix, "subject-verb-agreement", Category::Agreement);
            }
        }
    }

    fn saw_is_verb(&self, j: usize) -> bool {
        self.next_is(j, SAW_OBJECTS)
    }

    fn verb_forms(&mut self) {
        for i in 0..self.w.len() {
            let (s, e) = self.span[i];
            let l = self.w[i].lower.clone();
            let subject_before = self.prev_is(i, lx::SUBJECT_PRONOUNS);
            let subject_after = i == s && self.next_is(i, lx::SUBJECT_PRONOUNS);

            // "the place he had was a good one": a clause about the noun, not a tense.
            let relative = i >= 3 && subject_before && self.w[i - 3].any(RELATIVE_HEAD);
            if HAVE_FORMS.contains(&l.as_str()) && !relative {
                let from = if subject_after { i + 2 } else { i + 1 };
                if let Some(j) = self.skip_adverbs(from, e) {
                    let word = self.w[j].lower.clone();
                    let casual = NOT_AFTER_HAVE.contains(&word.as_str())
                        && (word != "broke" || l.ends_with("'s"));
                    let ok = !casual && (word != "saw" || self.saw_is_verb(j));
                    if let Some(v) = lx::wrong_participle(&word).filter(|_| ok) {
                        self.add(j, j, &v.pp, "participle-after-have", Category::VerbForm);
                    }
                }
            }

            if DO_FORMS.contains(&l.as_str()) && (subject_before || subject_after) {
                let from = if subject_after { i + 2 } else { i + 1 };
                if let Some(j) = self.skip_adverbs(from, e) {
                    let word = self.w[j].lower.clone();
                    let did = l.starts_with("did");
                    let fix = if word == "is"
                        || word == "used"
                        || (word == "saw" && !self.saw_is_verb(j))
                    {
                        None
                    } else if let Some(v) = lx::s3_verb(&word) {
                        Some(v.base.clone())
                    } else if did {
                        lx::past_verb(&word)
                            .filter(|v| v.past != v.base)
                            .map(|v| v.base.clone())
                    } else {
                        None
                    };
                    if let Some(fix) = fix {
                        self.add(j, j, &fix, "base-after-do", Category::VerbForm);
                    }
                }
            }

            if MODALS.contains(&l.as_str()) && subject_before {
                if let Some(j) = self.skip_adverbs(i + 1, e) {
                    let word = self.w[j].lower.clone();
                    if word != "is" {
                        if let Some(v) = lx::s3_verb(&word) {
                            let base = v.base.clone();
                            self.add(j, j, &base, "base-after-modal", Category::VerbForm);
                        }
                    }
                }
            }

            // "could of been"
            if OF_MODALS.contains(&l.as_str()) && self.next_is(i, &["of"]) {
                if let Some(p) = self.next(i + 1) {
                    if p.is("been") || lx::is_form(&p.lower, Form::Participle) {
                        self.add(i + 1, i + 1, "have", "modal-of", Category::VerbForm);
                    }
                }
            }

            // "had already left before we arrive."
            if l == "before"
                && self.next_is(i, lx::SUBJECT_PRONOUNS)
                && i + 2 < e
                && self.is_last(i + 2)
            {
                let perfect = (s..i).any(|k| {
                    self.w[k].is("had")
                        && self
                            .skip_adverbs(k + 1, i)
                            .is_some_and(|p| lx::is_form(&self.w[p].lower, Form::Participle))
                });
                let word = self.w[i + 2].lower.clone();
                if perfect && self.w[i + 2].gap == Gap::Space && !lx::past_equals_base(&word) {
                    if let Some(v) = lx::base_verb(&word).filter(|v| v.past != v.base) {
                        let past = v.past.clone();
                        self.add(
                            i + 2,
                            i + 2,
                            &past,
                            "past-after-past-perfect",
                            Category::VerbForm,
                        );
                    }
                }
            }
        }
    }

    fn articles(&mut self) {
        for i in 0..self.w.len() {
            let l = self.w[i].lower.as_str();
            if l != "a" && l != "an" {
                continue;
            }
            if self.prev_is(i, LABEL_BEFORE) {
                continue;
            }
            let Some(n) = self.next(i) else { continue };
            // An adverb after "a" means the recognizer misheard something else.
            if n.has_digit() || n.protected || n.lower.ends_with("ly") {
                continue;
            }
            let word = n.text;
            let lower = n.lower.as_str();
            let letters = word.chars().count();
            let all_caps = word.chars().all(|c| c.is_ascii_uppercase());
            let vowel_sound = if word == "I" {
                None
            } else if letters == 1 && all_caps {
                Some(VOWEL_LETTER_NAMES.contains(&word))
            } else if all_caps
                || NOT_AFTER_ARTICLE.contains(&lower)
                || EITHER_ARTICLE.contains(&lower)
            {
                None
            } else if YOU_SOUND.contains(&lower) {
                Some(false)
            } else if SILENT_H.contains(&lower) {
                Some(true)
            } else {
                match lower.chars().next() {
                    Some('a' | 'e' | 'i' | 'o' | 'u') => Some(true),
                    Some(c) if c.is_ascii_lowercase() => Some(false),
                    _ => None,
                }
            };
            match (l, vowel_sound) {
                ("a", Some(true)) => self.add(i, i, "an", "a-an", Category::Article),
                ("an", Some(false)) => self.add(i, i, "a", "a-an", Category::Article),
                _ => {}
            }
        }
    }

    fn doubled(&mut self) {
        let same = |a: &Word, b: &Word| {
            b.gap == Gap::Space && b.lower == a.lower && (b.text == a.text || b.text == b.lower)
        };
        let mut i = 0;
        while i + 1 < self.w.len() {
            // The whole run: "in in in" becomes "in".
            let mut j = i;
            while j + 1 < self.w.len() && same(&self.w[j], &self.w[j + 1]) {
                j += 1;
            }
            if j > i && self.w[i].any(DOUBLED) {
                let keep = self.w[i].text.to_string();
                self.add(i, j, &keep, "doubled-word", Category::Repetition);
            }
            i = j + 1;
        }
    }

    fn contractions(&mut self) {
        for i in 0..self.w.len() {
            let l = self.w[i].lower.clone();
            let Some(fix) = lx::contraction(&l) else {
                continue;
            };
            // Handled as agreement: "he dont" is "he doesn't".
            if (l == "dont" || l == "doesnt")
                && self.subject_position(i.saturating_sub(1))
                && self.prev_is(i, lx::SUBJECT_PRONOUNS)
                && (l == "dont") == self.prev_is(i, SINGULAR_SUBJECTS)
            {
                continue;
            }
            // "the cant of the floor", "as is his wont"
            if (l == "cant" || l == "wont") && !self.prev_is(i, lx::SUBJECT_PRONOUNS) {
                continue;
            }
            self.add(i, i, fix, "missing-apostrophe", Category::Contraction);
        }
    }

    #[allow(clippy::if_same_then_else)]
    fn homophones(&mut self) {
        for i in 0..self.w.len() {
            let (s, _) = self.span[i];
            let l = self.w[i].lower.clone();
            // The word after the next one is joined by a hyphen: "its in-house team".
            let hyphen_after_next = self.w.get(i + 2).is_some_and(|w| w.gap == Gap::Join);
            match l.as_str() {
                "its" if self.next_is(i, ITS_IS) && !hyphen_after_next => {
                    self.add(i, i, "it's", "its-it-is", Category::Homophone);
                }
                "it's" => {
                    let way = self.next_is(i, &["way"]) && self.prev_is(i, WAY_BEFORE);
                    if self.next_is(i, ITS_OWNED) || way {
                        self.add(i, i, "its", "its-possessive", Category::Homophone);
                    }
                }
                "their" if self.next_is(i, &["is", "are", "was", "were"]) => {
                    self.add(i, i, "there", "their-there", Category::Homophone);
                }
                "there" => {
                    if self.next_is(i, &["going", "gonna"]) && !self.prev_is(i, BE_PRESENT_PAST) {
                        self.add(i, i, "they're", "there-they-are", Category::Homophone);
                    } else if self.next_is(i, OWNED)
                        && !self.prev_is(i, &["over", "out", "in", "up", "down"])
                    {
                        self.add(i, i, "their", "there-their", Category::Homophone);
                    }
                }
                "they're" => {
                    if self.next_is(i, &["is", "are"]) {
                        self.add(i, i, "there", "they-are-there", Category::Homophone);
                    } else if self.next_is(i, OWNED) {
                        self.add(i, i, "their", "they-are-their", Category::Homophone);
                    }
                }
                "your" => {
                    let going_to = self.next_is(i, &["going"]) && self.next_is(i + 1, &["to"]);
                    let very_own = self.next_is(i, &["very"]) && self.next_is(i + 1, &["own"]);
                    let plain = self.next_is(i, YOUR_ARE) && !hyphen_after_next && !very_own;
                    let last = self.next_is(i, YOUR_ARE_LAST)
                        && self.is_last(i + 1)
                        && (i == s || self.prev_is(i, SAY_THINK));
                    if going_to || plain || last {
                        self.add(i, i, "you're", "your-you-are", Category::Homophone);
                    }
                }
                "you're" if self.next_is(i, OWNED) => {
                    self.add(i, i, "your", "you-are-your", Category::Homophone);
                }
                "to" => {
                    if self.prev_is(i, TOO_BEFORE) && self.next_is(i, TOO_AFTER) {
                        self.add(i, i, "too", "to-too", Category::Homophone);
                    } else if self.is_last(i)
                        && self.prev_is(i, &["come", "coming"])
                        && !self.w[s].any(QUESTION_WORDS)
                    {
                        self.add(i, i, "too", "to-too", Category::Homophone);
                    }
                }
                "too" => {
                    if self.prev_is(i, TO_BEFORE)
                        && self
                            .next(i)
                            .is_some_and(|n| lx::base_verb(&n.lower).is_some())
                    {
                        self.add(i, i, "to", "too-to", Category::Homophone);
                    }
                }
                "then" => {
                    let compared = self.prev_is(i, COMPARATIVES)
                        && self
                            .next(i)
                            .is_some_and(|n| n.any(THAN_AFTER) || n.has_digit());
                    let rather = i >= s + 2
                        && self.w[s..i - 1].iter().any(|w| w.is("rather"))
                        && self
                            .prev(i)
                            .is_some_and(|p| lx::base_verb(&p.lower).is_some())
                        && self
                            .next(i)
                            .is_some_and(|n| lx::base_verb(&n.lower).is_some());
                    if compared || rather {
                        self.add(i, i, "than", "then-than", Category::Homophone);
                    }
                }
                "than" if self.prev_is(i, THEN_BEFORE) => {
                    self.add(i, i, "then", "than-then", Category::Homophone);
                }
                _ => {}
            }
        }
    }
}

pub(crate) fn check(text: &str) -> Vec<Suggestion> {
    let mut c = Checker::new(text);
    c.doubled();
    c.contractions();
    c.agreement();
    c.verb_forms();
    c.articles();
    c.homophones();
    let mut out = c.out;
    out.sort_by_key(|s| (s.start, s.end));
    out.dedup();
    out
}
