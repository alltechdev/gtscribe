//! Score formatted transcripts against punctuated, cased references
//! (LibriSpeech-PC): capitals and punctuation as a reader sees them.
//!
//! references.jsonl: LibriSpeech-PC manifest lines (`audio_filepath`,
//! `text`). formatted.tsv: `id<TAB>text`, one line per utterance, e.g.
//! recognizer output run through `gtscribe_auto::auto_format`. Several files
//! are scored on the utterances they all have, side by side.
//!
//! Words are lined up ignoring case and punctuation; only words the
//! recognizer got right count. For each: is its capital right (counted
//! separately inside a sentence and at its start), and is the mark after it
//! right (sentence end, question mark, comma).

use crate::align::{opcodes, Tag};
use crate::json::Json;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub word: String,
    pub capital: bool,
    /// `.` (any sentence end but `?`), `?`, `,` or none.
    pub mark: Option<char>,
    pub starts_sentence: bool,
}

const CLOSERS: [char; 5] = ['"', '\'', ')', '”', '’'];

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\''
}

pub fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut start = true;
    for tok in text.split_whitespace() {
        let word = tok.trim_matches(|c| !is_word_char(c));
        let bare = tok.trim_end_matches(CLOSERS);
        let mark = match bare.chars().next_back() {
            Some('.' | '?' | '!' | ';' | ':') => {
                let n = tok.chars().count();
                Some(if tok.chars().skip(n.saturating_sub(3)).any(|c| c == '?') {
                    '?'
                } else {
                    '.'
                })
            }
            Some(',') => Some(','),
            _ => None,
        };
        if word.is_empty() {
            if let (Some(last), Some(_)) = (out.last_mut(), mark) {
                last.mark = mark;
            }
            // A token with no word in it (a dash, a lone quote) that carries no
            // comma also opens a sentence, as in the first version of this
            // scorer, so that scores stay comparable.
            if mark != Some(',') {
                start = true;
            }
            continue;
        }
        let capital = word.chars().next().is_some_and(char::is_uppercase);
        out.push(Token {
            word: word.to_string(),
            capital,
            mark,
            starts_sentence: start,
        });
        start = matches!(mark, Some('.' | '?'));
    }
    out
}

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Counts {
    pub inside_words: u64,
    pub inside_stray: u64,
    pub inside_missing: u64,
    pub start_words: u64,
    pub start_missing: u64,
    pub start_stray: u64,
    pub gaps: u64,
    /// true positives, false positives, false negatives for end, question, comma.
    pub marks: [[u64; 3]; 3],
}

pub fn score(reference: &str, hypothesis: &str, c: &mut Counts) {
    let (r, h) = (tokens(reference), tokens(hypothesis));
    let norm = |t: &[Token]| {
        t.iter()
            .map(|t| t.word.to_lowercase().replace('’', "'"))
            .collect::<Vec<_>>()
    };
    for (tag, a0, a1, b0, _) in opcodes(&norm(&h), &norm(&r)) {
        if tag != Tag::Equal {
            continue;
        }
        for k in 0..a1 - a0 {
            let (hyp, rf) = (&h[a0 + k], &r[b0 + k]);
            if rf.word == "I" || rf.word.starts_with("I'") {
                continue;
            }
            if rf.starts_sentence {
                c.start_words += 1;
                c.start_missing += u64::from(rf.capital && !hyp.capital);
                c.start_stray += u64::from(!rf.capital && hyp.capital);
            } else {
                c.inside_words += 1;
                c.inside_stray += u64::from(!rf.capital && hyp.capital);
                c.inside_missing += u64::from(rf.capital && !hyp.capital);
            }
            if b0 + k == r.len() - 1 {
                continue;
            }
            c.gaps += 1;
            for (kind, mark) in ['.', '?', ','].into_iter().enumerate() {
                let is = |m: Option<char>| {
                    if mark == '.' {
                        matches!(m, Some('.' | '?'))
                    } else {
                        m == Some(mark)
                    }
                };
                match (is(rf.mark), is(hyp.mark)) {
                    (true, true) => c.marks[kind][0] += 1,
                    (false, true) => c.marks[kind][1] += 1,
                    (true, false) => c.marks[kind][2] += 1,
                    (false, false) => {}
                }
            }
        }
    }
}

fn prf(c: &Counts, kind: usize) -> String {
    let [tp, fp, fne] = c.marks[kind].map(|v| v as f64);
    let (p, r) = (tp / (tp + fp).max(1.0), tp / (tp + fne).max(1.0));
    format!(
        "{:5.1} / {:5.1} / {:5.1}",
        100.0 * p,
        100.0 * r,
        100.0 * 2.0 * p * r / (p + r).max(1e-9)
    )
}

pub fn report(path: &str, c: &Counts) -> String {
    let pct = |n: u64, of: u64| 100.0 * n as f64 / of.max(1) as f64;
    format!(
        "== {path}\n  inside a sentence: {} words, stray capitals {} ({:.2} %), missing capitals {} ({:.2} %)\n  sentence starts:   {} words, not capitalized {}\n  P / R / F1  sentence end {}   question {}   comma {}",
        c.inside_words,
        c.inside_stray,
        pct(c.inside_stray, c.inside_words),
        c.inside_missing,
        pct(c.inside_missing, c.inside_words),
        c.start_words,
        c.start_missing,
        prf(c, 0),
        prf(c, 1),
        prf(c, 2),
    )
}

pub fn run(args: &[String]) -> Result<(), String> {
    let [refs_path, runs @ ..] = args else {
        return Err("usage: gtscribe-tools score-formatting <references.jsonl> <formatted.tsv> [more formatted.tsv ...]".into());
    };
    if runs.is_empty() {
        return Err("give at least one formatted.tsv".into());
    }
    let mut refs: BTreeMap<String, String> = BTreeMap::new();
    for line in crate::read(refs_path)?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        let rec = Json::parse(line).map_err(|e| format!("{refs_path}: {e}"))?;
        if let (Some(audio), Some(text)) = (
            rec.get("audio_filepath").and_then(Json::str),
            rec.get("text").and_then(Json::str),
        ) {
            refs.insert(crate::stem(audio).to_string(), text.to_string());
        }
    }
    let mut loaded: Vec<(&String, HashMap<String, String>)> = Vec::new();
    for path in runs {
        let rows = crate::read(path)?
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        loaded.push((path, rows));
    }
    let ids: Vec<&String> = refs
        .keys()
        .filter(|id| loaded.iter().all(|(_, rows)| rows.contains_key(*id)))
        .collect();
    println!("{} utterances", ids.len());
    for (path, rows) in &loaded {
        let mut c = Counts::default();
        for id in &ids {
            score(&refs[*id], &rows[*id], &mut c);
        }
        println!("{}", report(path, &c));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_carry_capital_mark_and_sentence_start() {
        let t = tokens("Well, \"is it Tom?\" No; it's fine.");
        let brief: Vec<(&str, bool, Option<char>, bool)> = t
            .iter()
            .map(|t| (t.word.as_str(), t.capital, t.mark, t.starts_sentence))
            .collect();
        assert_eq!(
            brief,
            vec![
                ("Well", true, Some(','), true),
                ("is", false, None, false),
                ("it", false, None, false),
                ("Tom", true, Some('?'), false),
                ("No", true, Some('.'), true),
                ("it's", false, None, true),
                ("fine", false, Some('.'), false),
            ]
        );
    }

    #[test]
    fn counts_capitals_and_marks_on_matching_words() {
        let mut c = Counts::default();
        score(
            "He met Anna, then left. Was it late? Yes.",
            "He met anna then Left. Was it late. Yes.",
            &mut c,
        );
        assert_eq!((c.start_words, c.start_missing), (3, 0));
        assert_eq!(
            (c.inside_words, c.inside_stray, c.inside_missing),
            (6, 1, 1)
        );
        // The last word of the reference has no gap after it.
        assert_eq!(c.gaps, 8);
        assert_eq!(c.marks, [[2, 0, 0], [0, 0, 1], [0, 0, 1]]);
        let text = report("x.tsv", &c);
        assert!(
            text.contains("stray capitals 1 (16.67 %)")
                && text.contains("question   0.0 /   0.0 /   0.0"),
            "{text}"
        );
    }
}
