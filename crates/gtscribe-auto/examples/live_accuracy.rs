//! Which punctuation is closer to the references at the end of a long
//! dictation: the final text read as a whole, or the marks already shown
//! in partial results with only the last words decided at the end?
//!
//!   cargo run --release -p gtscribe-auto --example live_accuracy -- \
//!       corpus/gutenberg.test.txt [--join N] [--limit N]
//!
//! Each test utterance (or N in a row) is stripped of punctuation and fed
//! to `LivePunctuator` a word at a time. Scored against the reference:
//! the whole text punctuated in one piece (`auto_format`), what `finish`
//! returns (the settled beginning of a long dictation as it was shown, the
//! rest read again as a whole), and the last partial result's marks with
//! only the words it still held back decided at the end.

#[path = "../../gtscribe-punct/examples/common/mod.rs"]
mod common;

use common::{score, Utterance};
use gtscribe_auto::{auto_format, LivePunctuator, LIVE_HOLD_WORDS};
use gtscribe_punct::Mark;

/// The mark after each word of displayed text.
fn marks(text: &str) -> Vec<Mark> {
    text.split_whitespace()
        .map(|w| match w.chars().last() {
            Some(',') => Mark::Comma,
            Some('.') | Some('!') => Mark::Period,
            Some('?') => Mark::Question,
            _ => Mark::None,
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str, default: usize| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (join, limit) = (value("--join", 1).max(1), value("--limit", usize::MAX));
    let mut test: Vec<Utterance> = Vec::new();
    for path in args.iter().filter(|a| a.ends_with(".txt")) {
        for group in common::heldout(path).chunks(join) {
            let mut joined: Utterance = (Vec::new(), Vec::new());
            for (words, gold) in group {
                joined.0.extend(words.iter().cloned());
                joined.1.extend(gold.iter().cloned());
            }
            test.push(joined);
        }
    }
    test.truncate(limit);
    let (mut whole, mut finish, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    let (mut differ, mut shown) = (0u64, 0u64);
    for (words, _) in &test {
        let mut live = LivePunctuator::new();
        let mut last = String::new();
        for n in 1..=words.len() {
            last = live.partial(&words[..n].join(" "));
        }
        let text = words.join(" ");
        let finished = marks(&live.finish(&text));
        let one_piece = marks(&auto_format(&text));
        let mut keep = marks(&last);
        // If the marks disturbed the words anywhere, the counts differ and
        // nothing can be lined up.
        if [&keep, &finished, &one_piece]
            .iter()
            .any(|m| m.len() != words.len())
        {
            for list in [&mut whole, &mut finish, &mut kept] {
                list.push(vec![Mark::None; words.len()]);
            }
            continue;
        }
        let settled = words.len().saturating_sub(LIVE_HOLD_WORDS);
        keep[settled..].copy_from_slice(&finished[settled..]);
        shown += settled as u64;
        differ += keep[..settled]
            .iter()
            .zip(&finished[..settled])
            .filter(|(a, b)| a != b)
            .count() as u64;
        whole.push(one_piece);
        finish.push(finished);
        kept.push(keep);
    }
    println!(
        "{} sequences of {join} utterance(s); `finish` changes the mark after {:.2} % of the words shown before the end",
        test.len(),
        100.0 * differ as f64 / shown.max(1) as f64
    );
    println!("  read in one piece: {}", score(&test, &whole).summary());
    println!("  `finish`:          {}", score(&test, &finish).summary());
    println!("  marks shown kept:  {}", score(&test, &kept).summary());
}
