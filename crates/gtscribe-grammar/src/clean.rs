//! Words said but not meant: stutters ("the the"), restarts ("that you
//! that you"), and "you know" or "I mean" used as fillers. Opt-in: these
//! are words the speaker did say.

/// Words that are often repeated on purpose ("very very", "no no", "well
/// well"): a repeat of one of these alone is kept.
const MEANT_TWICE: &[&str] = &[
    "had", "that", "is", "very", "no", "yes", "bye", "ha", "so", "really", "far", "many", "much",
    "more", "long", "again", "over", "on", "and", "well", "thank", "please", "hey", "oh", "ah",
    "now", "yeah", "okay", "right",
];

/// Before "you know" these make it a real question or statement ("do you
/// know", "if you know", "as you know").
const BEFORE_YOU_KNOW: &[&str] = &[
    "do", "did", "does", "don't", "didn't", "if", "what", "as", "you", "would", "will", "we",
    "they", "i", "to", "let", "may", "might", "should", "could", "can", "whether", "how", "who",
    "course",
];

/// After "you know" these make it a real "know" ("you know that", "you
/// know him").
const AFTER_YOU_KNOW: &[&str] = &[
    "that",
    "what",
    "how",
    "the",
    "why",
    "where",
    "when",
    "who",
    "it",
    "this",
    "them",
    "him",
    "her",
    "about",
    "little",
    "nothing",
    "everything",
    "something",
    "much",
    "exactly",
    "enough",
    "better",
    "best",
];

/// Before "I mean" these make it meant ("by which I mean", "what I mean").
const BEFORE_I_MEAN: &[&str] = &["which", "what", "by", "you", "i", "do", "did", "that"];

/// After "I mean" these make it meant ("I mean it", "I mean to").
const AFTER_I_MEAN: &[&str] = &["it", "that", "this", "to", "what", "you"];

/// Which of the words, lower-case and without punctuation, were said but
/// not meant. `ends[i]` is true where a sentence ends after word `i`: a
/// repeat is never looked for across one. `commas[i]` is true where a comma
/// follows word `i`: "you know," and "I mean," set off by one are fillers
/// whatever follows, and a repeat with one between ("for you, for you
/// see", "Anna, Anna") is meant.
pub fn unmeant(words: &[&str], ends: &[bool], commas: &[bool]) -> Vec<bool> {
    let n = words.len();
    let mut drop = vec![false; n];
    for k in [3, 2, 1] {
        for i in 0..(n + 1).saturating_sub(2 * k) {
            if words[i..i + k] != words[i + k..i + 2 * k]
                || drop[i..i + 2 * k].iter().any(|&d| d)
                || ends[i..i + k].iter().any(|&e| e)
                || words[i..i + k]
                    .iter()
                    .any(|w| !w.chars().any(char::is_alphanumeric))
            {
                continue;
            }
            if k == 1 && MEANT_TWICE.contains(&words[i])
                || words[i..i + k] == ["thank", "you"]
                || commas[i + k - 1]
            {
                continue;
            }
            drop[i..i + k].iter_mut().for_each(|d| *d = true);
        }
    }
    let at = |i: usize| words.get(i).copied().unwrap_or("");
    for i in 0..n.saturating_sub(1) {
        let before = if i > 0 && !ends[i - 1] {
            words[i - 1]
        } else {
            ""
        };
        let set_off = commas[i + 1];
        let filler = match (words[i], words[i + 1]) {
            ("you", "know") => {
                !BEFORE_YOU_KNOW.contains(&before)
                    && (set_off || !AFTER_YOU_KNOW.contains(&at(i + 2)))
            }
            ("i", "mean") => {
                !BEFORE_I_MEAN.contains(&before) && (set_off || !AFTER_I_MEAN.contains(&at(i + 2)))
            }
            _ => false,
        };
        if filler && !ends[i] {
            drop[i] = true;
            drop[i + 1] = true;
        }
    }
    drop
}

/// The word in a token, lower-cased: edge punctuation off.
fn word_of(token: &str) -> String {
    token
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
        .replace('\u{2019}', "'")
}

fn ends_sentence(token: &str) -> bool {
    token
        .trim_end_matches(['"', '\'', ')', '\u{201d}'])
        .ends_with(['.', '?', '!'])
}

fn capitalized(token: &str) -> String {
    let mut chars = token.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The text without the words said but not meant ([`unmeant`]). A mark
/// that ended a sentence on a word left out goes to the word before it,
/// and a sentence that began with a word left out begins with a capital.
/// Everything else is as it was: spacing between words becomes one space.
pub fn clean(text: &str) -> String {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let words: Vec<String> = tokens.iter().map(|t| word_of(t)).collect();
    let refs: Vec<&str> = words.iter().map(String::as_str).collect();
    let ends: Vec<bool> = tokens.iter().map(|t| ends_sentence(t)).collect();
    let commas: Vec<bool> = tokens.iter().map(|t| t.ends_with([',', ';'])).collect();
    let drop = unmeant(&refs, &ends, &commas);
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut capital_next = false;
    for (i, token) in tokens.iter().enumerate() {
        if !drop[i] {
            out.push(if capital_next {
                capitalized(token)
            } else {
                token.to_string()
            });
            capital_next = false;
            continue;
        }
        let starts = i == 0 || ends[i - 1];
        if starts && token.starts_with(char::is_uppercase) {
            capital_next = true;
        }
        if ends[i] {
            let mark: String = token
                .trim_end_matches(['"', '\'', ')', '\u{201d}'])
                .chars()
                .rev()
                .take_while(|c| matches!(c, '.' | '?' | '!'))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            match out.last_mut() {
                Some(last) if !ends_sentence(last) => {
                    let bare = last.trim_end_matches([',', ';', ':']).len();
                    last.truncate(bare);
                    last.push_str(&mark);
                }
                _ => {}
            }
            capital_next = true;
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn stutters_and_restarts() {
        assert_eq!(clean("The the dog ran."), "The dog ran.");
        assert_eq!(
            clean("for the reasons that you that you highlighted."),
            "for the reasons that you highlighted."
        );
        assert_eq!(
            clean("it should it should also be done"),
            "it should also be done"
        );
    }

    #[test]
    fn fillers() {
        assert_eq!(clean("So, you know, we sold it."), "So, we sold it.");
        assert_eq!(clean("You know, I think it works."), "I think it works.");
        assert_eq!(clean("It was late, I mean."), "It was late.");
        assert_eq!(clean("We grew, I mean, a lot."), "We grew, a lot.");
        assert_eq!(clean("You know, the the plan works."), "The plan works.");
        assert_eq!(
            clean("It works. I mean, it is fine."),
            "It works. It is fine."
        );
    }

    #[test]
    fn meant_words_stay() {
        for s in [
            "Do you know the way?",
            "As you know, we grew.",
            "You know that it works.",
            "By which I mean the plan.",
            "I mean it.",
            "Thank you, thank you.",
            "It was very very good.",
            "Well, well, look at that.",
            "He had had enough.",
            "I went home. Home is far.",
            "I pray for you, for you see the end.",
            "Oh Anna, Anna, come here.",
            "Of course you know little about it.",
        ] {
            assert_eq!(clean(s), s, "{s}");
        }
    }
}
