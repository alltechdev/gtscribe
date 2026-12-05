//! How often punctuation shown on partial results is taken back.
//!
//!   cargo run --release -p gtscribe-auto --example flicker [hold words...] [--every=N]
//!
//! Sequences of partial results: the real one in the saved JFK response,
//! and simulated ones that grow one word at a time from the 2,620
//! LibriSpeech transcripts (alone, and four in a row as long dictation) and
//! from the multi-sentence punctuation cases. Each sequence is shown with
//! `auto_format` on every partial (naive) and with `LivePunctuator`.
//!
//! A retraction is a mark (. ? ,) shown after a word that is still there,
//! unchanged and not last, in the next partial, but without that mark.
//! Also reported: marks shown per partial, and how much of the final
//! punctuation was already visible in the last partial.

use gtscribe_auto::{auto_format, LivePunctuator};
use std::path::Path;

/// (lower-case word, mark after it) for displayed text.
fn tokens(text: &str) -> Vec<(String, char)> {
    text.split_whitespace()
        .map(|w| {
            let mark = w
                .chars()
                .last()
                .filter(|c| matches!(c, '.' | '?' | ',' | '!'))
                .unwrap_or(' ');
            let word = w.trim_end_matches(['.', '?', ',', '!']).to_lowercase();
            (word, mark)
        })
        .collect()
}

#[derive(Default)]
struct Tally {
    sequences: usize,
    partials: usize,
    retractions: usize,
    sequences_with_retraction: usize,
    marks_shown: usize,
    final_marks: usize,
    final_marks_already_shown: usize,
    /// Marks in the last partial (not on its last word) and how many of
    /// them the final result does not have.
    last_marks: usize,
    last_marks_wrong: usize,
    /// A word that is still there and not last in the next partial, with
    /// the same mark before it, shown with a different capital.
    capital_changes: usize,
}

impl Tally {
    fn add(&mut self, shown: &[String], final_text: &str) {
        self.sequences += 1;
        self.partials += shown.len();
        let mut any = false;
        for pair in shown.windows(2) {
            let (a, b) = (tokens(&pair[0]), tokens(&pair[1]));
            for i in 0..a.len().min(b.len().saturating_sub(1)) {
                if a[i].0 == b[i].0 && a[i].1 != ' ' && b[i].1 != a[i].1 {
                    self.retractions += 1;
                    any = true;
                }
            }
        }
        for pair in shown.windows(2) {
            let (a, b): (Vec<&str>, Vec<&str>) = (
                pair[0].split_whitespace().collect(),
                pair[1].split_whitespace().collect(),
            );
            let (ta, tb) = (tokens(&pair[0]), tokens(&pair[1]));
            for i in 0..a.len().min(b.len().saturating_sub(1)) {
                let same_before = i == 0 || (ta[i - 1] == tb[i - 1]);
                let first = |w: &str| w.chars().next().is_some_and(char::is_uppercase);
                if ta[i].0 == tb[i].0 && same_before && first(a[i]) != first(b[i]) {
                    self.capital_changes += 1;
                }
            }
        }
        self.sequences_with_retraction += usize::from(any);
        self.marks_shown += shown
            .iter()
            .map(|s| tokens(s).iter().filter(|t| t.1 != ' ').count())
            .sum::<usize>();
        let (last, fin) = (
            tokens(shown.last().map_or("", String::as_str)),
            tokens(final_text),
        );
        for (i, t) in last.iter().enumerate() {
            if t.1 != ' ' && i + 1 < last.len() {
                self.last_marks += 1;
                self.last_marks_wrong += usize::from(fin.get(i) != Some(t));
            }
        }
        for (i, t) in fin.iter().enumerate() {
            if t.1 != ' ' && i + 1 < fin.len() {
                self.final_marks += 1;
                self.final_marks_already_shown += usize::from(last.get(i) == Some(t));
            }
        }
    }

    fn report(&self, name: &str) {
        let pct = |a: usize, b: usize| {
            if b == 0 {
                0.0
            } else {
                100.0 * a as f64 / b as f64
            }
        };
        println!(
            "  {name:<7} retractions {:>6} ({:>6.2} per 100 partials), sequences with one {:>5.1} %, marks per partial {:.2}, final marks already shown {:>5.1} %, shown marks the final contradicts {:>5.1} %, capital changes {}",
            self.retractions,
            pct(self.retractions, self.partials),
            pct(self.sequences_with_retraction, self.sequences),
            self.marks_shown as f64 / self.partials.max(1) as f64,
            pct(self.final_marks_already_shown, self.final_marks),
            pct(self.last_marks_wrong, self.last_marks),
            self.capital_changes,
        );
    }
}

fn run(name: &str, sequences: &[(Vec<String>, String)]) {
    let mut naive = Tally::default();
    for (partials, final_raw) in sequences {
        let shown: Vec<String> = partials.iter().map(|p| auto_format(p)).collect();
        naive.add(&shown, &auto_format(final_raw));
    }
    let partials: usize = sequences.iter().map(|s| s.0.len()).sum();
    println!("{name}: {} sequences, {partials} partials", sequences.len());
    naive.report("naive");
    for hold in HOLDS.get_or_init(holds) {
        let mut live = Tally::default();
        for (partials, final_raw) in sequences {
            let mut punctuator = LivePunctuator::with_hold(*hold);
            let shown: Vec<String> = partials.iter().map(|p| punctuator.partial(p)).collect();
            live.add(&shown, &punctuator.finish(final_raw));
        }
        live.report(&format!("hold {hold}"));
    }
}

static HOLDS: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();

/// Hold values to compare: the arguments, or the default.
fn holds() -> Vec<usize> {
    let given: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    if given.is_empty() {
        vec![gtscribe_auto::LIVE_HOLD_WORDS]
    } else {
        given
    }
}

/// Partials that grow one word at a time.
fn growing(text: &str) -> (Vec<String>, String) {
    let words: Vec<&str> = text.split_whitespace().collect();
    (
        (1..=words.len()).map(|n| words[..n].join(" ")).collect(),
        text.to_owned(),
    )
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");

    let response = std::fs::read(root.join("tests/fixtures/public-jfk-response.bin")).unwrap();
    let mut partials = Vec::new();
    let final_text = gtscribe_core::wire::read_results(&mut &response[..], &mut |p| {
        partials.push(p.to_owned());
        Ok(())
    })
    .unwrap();
    run("JFK, real partials", &[(partials, final_text)]);

    let lines =
        std::fs::read_to_string(root.join("docs/evidence/librispeech-test-clean.jsonl")).unwrap();
    let texts: Vec<String> = lines
        .lines()
        .filter_map(|l| {
            l.split("\"text\": \"")
                .nth(1)
                .map(|t| t.trim_end_matches("\"}").to_owned())
        })
        .collect();
    // `--every=N`: only every Nth transcript, for a quick look with a slow
    // model.
    let every: usize = std::env::args()
        .find_map(|a| a.strip_prefix("--every=").and_then(|n| n.parse().ok()))
        .unwrap_or(1)
        .max(1);
    let texts: Vec<String> = texts.into_iter().step_by(every).collect();
    run(
        "LibriSpeech, one utterance",
        &texts.iter().map(|t| growing(t)).collect::<Vec<_>>(),
    );
    let joined: Vec<_> = texts.chunks(4).map(|c| growing(&c.join(" "))).collect();
    run("LibriSpeech, four in a row", &joined);

    let cases = std::fs::read_to_string(root.join("tests/fixtures/punctuation-cases.tsv")).unwrap();
    let plain: Vec<_> = cases
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(1))
        .filter(|t| t.matches(['.', '?', '!']).count() > 1)
        .map(|t| {
            let raw: String = t
                .chars()
                .filter(|c| !matches!(c, '.' | '?' | '!' | ',' | ';' | ':'))
                .collect();
            growing(&raw.to_lowercase())
        })
        .collect();
    run("Punctuation cases, several sentences", &plain);
}
