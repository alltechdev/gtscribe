//! Score a punctuation model on the category test set and on held-out text.
//!
//!   cargo run --release -p gtscribe-punct --example eval -- \
//!       tests/fixtures/punctuation-cases.tsv [held-out.txt ...] [model.bin] [--show]
//!
//! A `.tsv` file is the category test set: per category, how often the whole
//! utterance came out exactly right, how often its sentence ends and question
//! marks did, and precision/recall of ends, question marks and commas. Any
//! other file holds punctuated lines that are joined into run-together
//! utterances and scored per mark. Without a `.bin` file the built-in model
//! is used.

#[path = "common/mod.rs"]
mod common;

use gtscribe_punct::{english, labelled_words, Mark, Model};
use std::collections::BTreeMap;

#[derive(Default, Clone, Copy)]
struct Tally {
    cases: u32,
    exact: u32,
    ends_exact: u32,
    // [true positive, predicted, actual] for end, question, comma
    counts: [[u32; 3]; 3],
}

fn pct(a: u32, b: u32) -> String {
    if b == 0 {
        "   -".into()
    } else {
        format!("{:>4.0}", 100.0 * f64::from(a) / f64::from(b))
    }
}

fn categories(model: &Model, path: &str, show: bool) {
    let text = std::fs::read_to_string(path).expect("read cases");
    let mut by: BTreeMap<String, Tally> = BTreeMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        let (category, gold_text) = line.split_once('\t').expect("category<TAB>text");
        let (words, gold) = labelled_words(gold_text);
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        let predicted = model.predict(&refs);
        let is = |m: Mark, kind: usize| match kind {
            0 => matches!(m, Mark::Period | Mark::Question),
            1 => m == Mark::Question,
            _ => m == Mark::Comma,
        };
        for name in [category, "ALL"] {
            let t = by.entry(name.to_owned()).or_default();
            t.cases += 1;
            t.exact += u32::from(predicted == gold);
            t.ends_exact += u32::from(predicted.iter().zip(&gold).all(|(p, g)| is(*p, 0) == is(*g, 0) && is(*p, 1) == is(*g, 1)));
            for kind in 0..3 {
                for (p, g) in predicted.iter().zip(&gold) {
                    t.counts[kind][0] += u32::from(is(*p, kind) && is(*g, kind));
                    t.counts[kind][1] += u32::from(is(*p, kind));
                    t.counts[kind][2] += u32::from(is(*g, kind));
                }
            }
        }
        if show && predicted != gold {
            println!("[{category}]\n  want: {gold_text}\n  got:  {}", model.punctuate(&words.join(" ")));
        }
    }
    println!("{:<13} {:>5} {:>7} {:>9}   {:>9} {:>9}   {:>9} {:>9}   {:>9} {:>9}", "category", "cases", "exact%", "ends ok%", "end P%", "end R%", "? P%", "? R%", ", P%", ", R%");
    for (name, t) in by.iter().filter(|(n, _)| *n != "ALL").chain(by.iter().filter(|(n, _)| *n == "ALL")) {
        let c = t.counts;
        println!(
            "{:<13} {:>5} {:>7} {:>9}   {:>9} {:>9}   {:>9} {:>9}   {:>9} {:>9}",
            name, t.cases, pct(t.exact, t.cases), pct(t.ends_exact, t.cases),
            pct(c[0][0], c[0][1]), pct(c[0][0], c[0][2]), pct(c[1][0], c[1][1]), pct(c[1][0], c[1][2]), pct(c[2][0], c[2][1]), pct(c[2][0], c[2][2])
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let show = args.iter().any(|a| a == "--show");
    let model = match args.iter().find(|a| a.ends_with(".bin")) {
        Some(path) => Model::from_bytes(&std::fs::read(path).expect("read model")).expect("valid model"),
        None => english(),
    };
    println!("model: {} bytes", model.size_bytes());
    let mut all = common::Stats::default();
    let mut sets = 0;
    for path in args.iter().filter(|a| !a.starts_with("--") && !a.ends_with(".bin")) {
        if path.ends_with(".tsv") {
            categories(&model, path, show);
        } else {
            let stats = common::evaluate(&model, &common::heldout(path));
            stats.print(path);
            println!("  log: {}", stats.summary());
            all.add(&stats);
            sets += 1;
        }
    }
    if sets > 1 {
        all.print("all held-out sets");
        println!("  log: {}", all.summary());
    }
}
