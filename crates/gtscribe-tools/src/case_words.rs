//! Word lists for fixing the recognizer's capitals.
//!
//! `lower`: words that written English almost never capitalizes inside a
//! sentence, for undoing stray capitals ("a cold Lucid indifference").
//! `upper`: words it almost always capitalizes there ("Americans",
//! "Monday"), for capitals the recognizer left out. Use edited text for that
//! one: people chatting often type names and days in lower case.
//!
//! Counts every word that does not start a sentence (the first word of a
//! line, or the word after . ? ! : ; or a quotation mark) by how it is
//! written, and prints, sorted, the words seen at least `min count` times
//! and written that way at least `min share` of the time. For `lower`, a
//! capitalized word next to another capitalized word (part of a name or a
//! title: "Yellow River") is not counted, as gtscribe-auto leaves those
//! alone. Only plain ASCII words of two letters or more, written as a
//! capital and then lower case; never "I" or its contractions, and never a
//! month or a day in the `lower` list ("may").

use std::collections::HashMap;
use std::io::Write;

/// Months and days, never put in the `lower` list.
const CALENDAR: [&str; 19] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// Words (letters and apostrophes, starting with a letter) of a line, each
/// with whether it starts a sentence.
fn line_words(line: &str) -> Vec<(&str, bool)> {
    let bytes = line.as_bytes();
    let mut words = Vec::new();
    let mut start = true;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c.is_ascii_alphabetic() {
            let mut end = i + 1;
            while end < bytes.len() && (bytes[end].is_ascii_alphabetic() || bytes[end] == b'\'') {
                end += 1;
            }
            while chars.peek().is_some_and(|&(j, _)| j < end) {
                chars.next();
            }
            words.push((&line[i..end], start));
            start = false;
        } else if matches!(c, '.' | '?' | '!' | ':' | ';' | '"' | '“' | '”') {
            start = true;
        }
    }
    words
}

fn has_lower_only(w: &str) -> bool {
    w.bytes().any(|b| b.is_ascii_lowercase()) && !w.bytes().any(|b| b.is_ascii_uppercase())
}

/// Counts per lower-cased word: lower case, capitalized alone, capitalized
/// next to another capitalized word.
pub fn count(lines: impl Iterator<Item = String>, counts: &mut HashMap<String, [u64; 3]>) {
    for line in lines {
        let words = line_words(&line);
        let capital = |k: usize| {
            let (w, at_start) = words[k];
            w.as_bytes()[0].is_ascii_uppercase() && !at_start && w != "I" && !w.starts_with("I'")
        };
        for (k, &(w, at_start)) in words.iter().enumerate() {
            if at_start {
                continue;
            }
            if has_lower_only(w) {
                counts.entry(w.to_ascii_lowercase()).or_default()[0] += 1;
            } else if w.len() == 1 || has_lower_only(&w[1..]) {
                let beside = (k > 0 && capital(k - 1))
                    || words
                        .get(k + 1)
                        .is_some_and(|(n, _)| n.as_bytes()[0].is_ascii_uppercase());
                counts.entry(w.to_ascii_lowercase()).or_default()[if beside { 2 } else { 1 }] += 1;
            }
        }
    }
}

pub fn select(
    counts: &HashMap<String, [u64; 3]>,
    upper: bool,
    min_count: u64,
    share: f64,
) -> Vec<String> {
    let mut words: Vec<String> = counts
        .iter()
        .filter(|(w, &[low, alone, beside])| {
            let wanted = if upper {
                let all = low + alone + beside;
                all >= min_count && (alone + beside) as f64 >= share * all as f64
            } else {
                low + alone >= min_count && low as f64 >= share * (low + alone) as f64
            };
            w.len() > 1 && wanted && w.as_str() != "i" && !w.starts_with("i'")
        })
        .map(|(w, _)| w.clone())
        .collect();
    words.sort_unstable();
    words
}

pub fn run(args: &[String]) -> Result<(), String> {
    let usage =
        "usage: gtscribe-tools case-words lower|upper <min count> <min share> <text files...>";
    let [mode, min_count, share, files @ ..] = args else {
        return Err(usage.into());
    };
    let upper = match mode.as_str() {
        "lower" => false,
        "upper" => true,
        _ => return Err(usage.into()),
    };
    let min_count: u64 = min_count.parse().map_err(|_| usage.to_string())?;
    let share: f64 = share.parse().map_err(|_| usage.to_string())?;
    let mut counts = HashMap::new();
    for path in files {
        let text = crate::read(path)?;
        count(text.lines().map(str::to_string), &mut counts);
    }
    let mut words = select(&counts, upper, min_count, share);
    if !upper {
        // A month or a day that is also an ordinary word ("may", "march",
        // "sun") keeps the capital the recognizer gave it: there the
        // capital is a choice between two words, not a slip.
        words.retain(|w| !CALENDAR.contains(&w.as_str()));
    }
    let mut out = std::io::stdout().lock();
    for w in &words {
        writeln!(out, "{w}").map_err(|e| e.to_string())?;
    }
    eprintln!("{} words", words.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{count, select};
    use std::collections::HashMap;

    #[test]
    fn counts_words_inside_sentences_only() {
        let text = [
            "Lucid thoughts came. He saw a lucid dream and a lucid plan.",
            "It was a Lucid moment on Monday; Monday was fine and Monday came.",
            "She met Yellow River people, said \"Yellow\" and I'm sure I left.",
        ];
        let mut counts = HashMap::new();
        count(text.iter().map(|s| s.to_string()), &mut counts);
        assert_eq!(counts["lucid"], [2, 1, 0]);
        // After ";" a word starts a sentence and is not counted, but it still
        // makes the capitalized word before it one "next to another".
        assert_eq!(counts["monday"], [0, 1, 1]);
        assert_eq!(counts["yellow"], [0, 0, 1]);
        assert_eq!(counts["river"], [0, 0, 1]);
        assert_eq!(select(&counts, false, 3, 0.6), vec!["lucid"]);
        assert_eq!(select(&counts, true, 2, 0.9), vec!["monday"]);
        assert!(!select(&counts, true, 1, 0.5)
            .iter()
            .any(|w| w == "i" || w == "i'm"));
    }
}
