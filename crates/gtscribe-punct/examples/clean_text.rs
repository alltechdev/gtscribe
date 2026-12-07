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
//! - `--punct`: the clean text, one sentence per line, as punctuation
//!   training text for spoken English.
//!
//!   clean_text [--drop|--punct] < pairs.tsv > lines.txt
use gtscribe_punct::is_word_char;
use std::io::{BufRead, Write};

/// The words of a line, lower-cased; None if a token holds anything but
/// word characters and edge punctuation (numbers with a point, symbols).
fn plain_words(line: &str) -> Option<Vec<String>> {
    line.split_whitespace()
        .map(|t| {
            let w = t.trim_matches(|c: char| !is_word_char(c));
            (!w.is_empty() && w.chars().all(is_word_char)).then(|| w.to_lowercase())
        })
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
            // Sentences end at . ? or !; the teacher's ! is written as a period.
            let mut sentence = String::new();
            for token in clean.split_whitespace() {
                if !sentence.is_empty() {
                    sentence.push(' ');
                }
                let ends = token.ends_with(['.', '?', '!']);
                sentence.push_str(token.trim_end_matches('!'));
                if token.ends_with('!') {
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
