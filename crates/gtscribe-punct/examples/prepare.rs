//! Clean raw text into training lines for the punctuation model (written
//! for English; text in other languages passes through it too, with the
//! marks of Hindi and Arabic turned into the plain ones).
//!
//!   cargo run --release -p gtscribe-punct --example prepare -- [--quotes] [--strict] < raw.txt > lines.txt
//!
//! Input holds one paragraph, turn or sentence per line. Output holds one
//! sentence per line, in input order, keeping only text whose punctuation
//! can be trusted and that maps cleanly onto spoken words:
//!
//! - text with URLs, markup, brackets, dashes, ellipses, emoticons or
//!   abbreviations with a period inside (e.g., a.m., U.S.) is dropped;
//! - titles keep their words but lose the period (Mr. Smith -> Mr Smith);
//! - `--quotes`: from a sentence with direct speech only the quoted words
//!   are kept, each quote as its own sentence ("Hi, Tom," she said -> Hi, Tom.);
//!   without it, sentences with double quotes are dropped;
//! - `--strict`: for chat text, a line must start with a capital letter or
//!   digit, end with . ? or ! and not write the pronoun "I" in lower case.

use std::io::{BufRead, Write};

const TITLES: [&str; 12] = [
    "Mr.", "Mrs.", "Ms.", "Dr.", "St.", "Jr.", "Sr.", "Prof.", "Mt.", "Capt.", "Gen.", "Col.",
];

fn ok_chars(s: &str) -> bool {
    s.chars().all(|c| {
        gtscribe_punct::is_word_char(c)
            || matches!(
                c,
                ' ' | '.' | ',' | '?' | '!' | '\'' | '"' | '-' | ';' | ':' | '$' | '%' | '&'
            )
    })
}

/// A letter of Hebrew, of Arabic or of the Indic scripts.
fn without_capitals(c: char) -> bool {
    c.is_alphabetic() && matches!(c, '\u{5d0}'..='\u{6ff}' | '\u{900}'..='\u{dff}')
}

/// Sentence ends inside a paragraph: after . ? ! (and closing quotes), when
/// a capital letter, digit or opening quote follows.
fn split_sentences(p: &str) -> Vec<String> {
    let words: Vec<&str> = p.split_whitespace().collect();
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for (k, w) in words.iter().enumerate() {
        cur.push(w);
        let core = w.trim_end_matches(['"', '\'']);
        let ends = core.ends_with(['.', '?', '!']);
        let next_starts = words
            .get(k + 1)
            .and_then(|n| n.trim_start_matches(['"', '\'']).chars().next())
            // (Hindi, Arabic and Hebrew have no capitals: any of their
            // letters starts a sentence.)
            .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit() || without_capitals(c));
        if ends && next_starts {
            out.push(cur.join(" "));
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

/// The quoted parts of a sentence with direct speech, each as a sentence.
fn quoted(s: &str) -> Option<Vec<String>> {
    if s.matches('"').count() % 2 != 0 {
        return None;
    }
    let mut out = Vec::new();
    for (k, part) in s.split('"').enumerate() {
        if k % 2 == 0 {
            continue;
        }
        let mut q = part.trim().to_owned();
        if q.split_whitespace().count() < 2 {
            continue;
        }
        if q.ends_with(',') {
            q.pop();
        }
        if !q.ends_with(['.', '?', '!']) {
            q.push('.');
        }
        out.extend(split_sentences(&q));
    }
    Some(out)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let quotes = args.iter().any(|a| a == "--quotes");
    let strict = args.iter().any(|a| a == "--strict");
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let (mut kept, mut seen) = (0u64, 0u64);
    for line in stdin.lock().lines() {
        let Ok(line) = line else { continue };
        seen += 1;
        let mut p = line
            .replace(['\u{201c}', '\u{201d}', '\u{201e}'], "\"")
            .replace(['\u{2018}', '\u{2019}'], "'")
            .replace('_', "")
            .replace('\t', " ")
            // Other languages: Spanish opening marks say nothing that the
            // closing one does not; French sets a space before ? ! ; : and
            // quotes with guillemets.
            .replace(['\u{bf}', '\u{a1}'], "")
            .replace(['\u{a0}', '\u{202f}'], " ")
            // Hindi ends a sentence with the danda, Arabic has its own
            // comma, semicolon and question mark, and joiners that cannot
            // be seen say nothing; the training lines carry the plain marks.
            .replace(['\u{964}', '\u{965}', '\u{6d4}'], ".")
            .replace('\u{60c}', ",")
            .replace('\u{61b}', ";")
            .replace('\u{61f}', "?")
            .replace(
                ['\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}', '\u{640}'],
                "",
            )
            // (nor do the vowel marks of Arabic and the points of
            // Hebrew, which the recognizer hardly ever writes)
            .replace(
                |c| matches!(c, '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{591}'..='\u{5bd}' | '\u{5bf}'..='\u{5c7}'),
                "",
            )
            // Hebrew: the maqaf is a hyphen, geresh and gershayim are
            // written as the plain quotes.
            .replace('\u{5be}', "-")
            .replace('\u{5f3}', "'")
            .replace('\u{5f4}', "\"")
            .replace(['\u{ab}', '\u{bb}'], "\"")
            .replace(" ?", "?")
            .replace(" !", "!")
            .replace(" ;", ";")
            .replace(" :", ":");
        if p.chars().any(without_capitals) {
            p = p.replace(" ,", ",").replace(" .", ".");
        }
        for t in TITLES {
            p = p.replace(&format!(" {t} "), &format!(" {} ", &t[..t.len() - 1]));
            if p.starts_with(&format!("{t} ")) {
                p = format!("{}{}", &t[..t.len() - 1], &p[t.len()..]);
            }
        }
        let p = p.trim();
        if p.is_empty()
            || p.contains("..")
            || p.contains("--")
            || p.contains(" - ")
            || p.contains("''")
            || !ok_chars(p)
        {
            continue;
        }
        for s in split_sentences(p) {
            let sentences = if s.contains('"') {
                if !quotes {
                    continue;
                }
                match quoted(&s) {
                    Some(q) => q,
                    None => continue,
                }
            } else {
                vec![s]
            };
            for s in sentences {
                let words: Vec<&str> = s.split_whitespace().collect();
                if words.is_empty() || words.len() > 60 {
                    continue;
                }
                // Abbreviations with inner periods, colons outside times.
                if words.iter().any(|w| {
                    let core = w.trim_end_matches(['.', ',', '?', '!', ';', '\'', '"']);
                    let b = core.as_bytes();
                    (core.contains('.') && !b.iter().all(|c| c.is_ascii_digit() || *c == b'.'))
                        || (core.contains(':')
                            && !b.iter().all(|c| c.is_ascii_digit() || *c == b':'))
                        || w.ends_with(':')
                        || w.starts_with(['\'', '-'])
                }) {
                    continue;
                }
                let first = s.chars().next().unwrap();
                let last_ok = s.trim_end_matches(['"', '\'']).ends_with(['.', '?', '!']);
                if strict
                    && (!(first.is_uppercase() || first.is_ascii_digit())
                        || !last_ok
                        || words.iter().any(|w| {
                            matches!(
                                *w,
                                "i" | "i'm" | "i've" | "i'll" | "i'd" | "im" | "u" | "ur"
                            )
                        }))
                {
                    continue;
                }
                // Lines shouting in capitals are headings or noise.
                if s.chars().filter(|c| c.is_uppercase()).count() * 2
                    > s.chars().filter(|c| c.is_alphabetic()).count() + 2
                {
                    continue;
                }
                writeln!(out, "{s}").unwrap();
                kept += 1;
            }
        }
    }
    eprintln!("{seen} lines in, {kept} sentences out");
}
