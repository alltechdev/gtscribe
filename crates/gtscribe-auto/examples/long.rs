//! What punctuating every partial result costs as a dictation gets long.
//!
//!   cargo run --release -p gtscribe-auto --example long [words] [words per partial]
//!
//! A text of that many words (the LibriSpeech transcripts in a row) grows
//! by a few words per partial result, as live recognition does; reported
//! is the time `LivePunctuator` takes per partial at several lengths.

use gtscribe_auto::LivePunctuator;
use std::time::Instant;

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let (total, step) = (
        args.first().copied().unwrap_or(8000),
        args.get(1).copied().unwrap_or(2),
    );
    let manifest = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/librispeech-transcripts.txt"
    ))
    .or_else(|_| std::fs::read_to_string("/home/claude/corpus/ls-clean/manifest.tsv"))
    .expect("transcripts");
    let words: Vec<String> = manifest
        .lines()
        .flat_map(|line| {
            line.rsplit('\t')
                .next()
                .unwrap_or("")
                .split_whitespace()
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
        })
        .take(total)
        .collect();
    let mut live = LivePunctuator::new();
    let mut text = String::new();
    let (mut bucket_time, mut bucket_count, mut next_report) = (0.0f64, 0u32, 500usize);
    let (mut whole, mut partials) = (0.0f64, 0u32);
    let mut shown = String::new();
    for (i, word) in words.iter().enumerate() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(word);
        if (i + 1) % step != 0 {
            continue;
        }
        let started = Instant::now();
        shown = live.partial(&text);
        let took = started.elapsed().as_secs_f64();
        bucket_time += took;
        bucket_count += 1;
        whole += took;
        partials += 1;
        if i + 1 >= next_report {
            println!(
                "at {:>5} words: {:>7.1} microseconds per partial result",
                i + 1,
                1e6 * bucket_time / f64::from(bucket_count)
            );
            (bucket_time, bucket_count) = (0.0, 0);
            next_report *= 2;
        }
    }
    println!(
        "{partials} partial results, {:.2} s in all; the last one ends: ...{}",
        whole,
        &shown[shown.len().saturating_sub(60)..]
    );
    // The same text punctuated in one go, to compare what was shown.
    let started = Instant::now();
    let once = gtscribe_auto::auto_format(&text);
    println!(
        "in one go: {:.1} ms; same marks as the last partial on {:.1} % of the words",
        1e3 * started.elapsed().as_secs_f64(),
        {
            let (a, b): (Vec<&str>, Vec<&str>) = (
                shown.split_whitespace().collect(),
                once.split_whitespace().collect(),
            );
            let same = a
                .iter()
                .zip(&b)
                .filter(|(x, y)| x.to_lowercase() == y.to_lowercase())
                .count();
            100.0 * same as f64 / a.len().max(1) as f64
        }
    );
}
