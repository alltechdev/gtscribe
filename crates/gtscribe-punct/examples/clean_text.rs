//! Training text from raw transcripts and their cleaned versions (a
//! teacher's: fillers, stutters, false starts and corrected words left out,
//! punctuation and capitals added, no other change).
//!
//! Each input line is `raw<TAB>clean`. The clean words are matched to the
//! raw words from the end, so that of a correction the later words are the
//! ones kept ("to the store no the bank" -> "to the bank").
//!
//! - `--drop` (default): one line per input, its raw words lower-cased and a
//!   comma after each word the teacher left out ("so, um, we sold it.").
//!   Trained with `nn` like a punctuation model, its "comma" says the word
//!   is not meant to be written.
//! - `--punct`: the raw words, every one of them, with the teacher's
//!   punctuation and capitals on the words it kept, one sentence per line:
//!   punctuation training text for spoken English that does not depend on
//!   the cleanup ("So, um we sold it.").
//!
//!   clean_text [--drop|--punct] < pairs.tsv > lines.txt
use gtscribe_punct::is_word_char;
use std::io::{BufRead, Write};

/// A token as the punctuation trainer reads it, case kept: edge
/// punctuation off, and inside it only word characters, apostrophes and
/// hyphens ("$758.8," -> "7588", "non-recurring" stays).
fn word(token: &str) -> String {
    token
        .trim_matches(|c: char| !is_word_char(c))
        .chars()
        .filter(|c| is_word_char(*c) || matches!(c, '\'' | '\u{2019}' | '-'))
        .collect()
}

/// The mark at the end of a token, if any.
fn mark(token: &str) -> Option<char> {
    token
        .trim_end_matches(['"', '\'', ')', ']', '\u{201d}', '\u{2019}'])
        .chars()
        .last()
        .filter(|c| matches!(c, '.' | '?' | '!' | ',' | ';' | ':'))
}

/// The words of a line, lower-cased; None if a token has no word in it.
fn plain_words(line: &str) -> Option<Vec<String>> {
    line.split_whitespace()
        .map(|t| Some(word(t).to_lowercase()).filter(|w| !w.is_empty()))
        .collect()
}

/// For each raw word, whether the clean text keeps it; None if the clean
/// words are not the raw words with some left out.
fn kept(raw: &[String], clean: &[String]) -> Option<Vec<bool>> {
    let mut keep = vec![false; raw.len()];
    let mut r = raw.len();
    for w in clean.iter().rev() {
        loop {
            r = r.checked_sub(1)?;
            if &raw[r] == w {
                keep[r] = true;
                break;
            }
        }
    }
    Some(keep)
}

/// The first letter upper-cased.
fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The first letter lower-cased, unless the word is "I" or begins with "I'"
/// or has other capitals (an acronym).
fn uncapitalized(s: &str) -> String {
    let rest = s.chars().skip(1);
    if s == "I" || s.starts_with("I'") || rest.clone().any(char::is_uppercase) {
        return s.to_string();
    }
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_lowercase().chain(c).collect())
        .unwrap_or_default()
}

fn main() {
    let punct = std::env::args().any(|a| a == "--punct");
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("read stdin");
        let Some((raw, clean)) = line.split_once('\t') else {
            continue;
        };
        let (Some(raw_words), Some(clean_words)) = (plain_words(raw), plain_words(clean)) else {
            continue;
        };
        let Some(keep) = kept(&raw_words, &clean_words) else {
            continue;
        };
        if punct {
            // The teacher's tokens, in order, go on the raw words it kept;
            // the others stay as said, lower-cased. Sentences end at . ? or
            // !, and the teacher's ! is written as a period.
            let mut clean_tokens = clean.split_whitespace();
            let mut sentence = String::new();
            let mut opens = true;
            for ((lower, said), &k) in raw_words.iter().zip(raw.split_whitespace()).zip(&keep) {
                if !sentence.is_empty() {
                    sentence.push(' ');
                }
                if !k {
                    sentence.push_str(lower);
                    continue;
                }
                let token = clean_tokens.next().expect("one token per kept word");
                let m = mark(token);
                let ends = matches!(m, Some('.' | '?' | '!'));
                let bang = m == Some('!');
                let token = &match m {
                    Some(c) if c != '!' => format!("{}{c}", word(token)),
                    _ => word(token),
                };
                let named = said.starts_with(char::is_uppercase);
                if opens && !named && !sentence.trim().is_empty() {
                    // The teacher began its sentence here, but the sentence
                    // as said began with words it left out: the capital
                    // moves to the first of them (not off a word the
                    // recognizer wrote with one, likely a name).
                    sentence = capitalized(&sentence);
                    sentence.push_str(&uncapitalized(token));
                } else {
                    sentence.push_str(token);
                }
                opens = ends;
                if bang {
                    sentence.push('.');
                }
                if ends {
                    writeln!(out, "{sentence}").expect("write");
                    sentence.clear();
                }
            }
            if !sentence.is_empty() {
                writeln!(out, "{sentence}.").expect("write");
            }
        } else {
            let marked: Vec<String> = raw_words
                .iter()
                .zip(&keep)
                .map(|(w, &k)| if k { w.clone() } else { format!("{w},") })
                .collect();
            writeln!(out, "{}.", marked.join(" ").trim_end_matches(',')).expect("write");
        }
    }
}
