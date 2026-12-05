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
//!
//! To score another model (such as `gtscribe-punct-large`) on the same
//! utterances: `--inputs DIR` writes each set's unpunctuated utterances to
//! `DIR/<set>.in.txt`, one per line, and stops; punctuate each line with
//! that model into `DIR/<set>.out.txt`; then `--predictions DIR` scores those
//! lines instead of a model. `--limit N` uses the first N utterances of
//! each held-out set.

#[path = "common/mod.rs"]
mod common;

use gtscribe_punct::{english, labelled_words, Mark, Model};
use std::collections::BTreeMap;

/// Where predicted marks come from.
enum Source {
    Model(Box<Model>),
    /// Punctuated lines, one per utterance, by test set name.
    Files(String),
}

impl Source {
    /// Marks for every utterance of one set, and how many predicted lines
    /// did not have the same words (those count as all wrong).
    fn predict(&self, set: &str, utterances: &[Vec<String>]) -> (Vec<Vec<Mark>>, usize) {
        match self {
            Source::Model(m) => (
                utterances
                    .iter()
                    .map(|w| m.predict(&w.iter().map(String::as_str).collect::<Vec<_>>()))
                    .collect(),
                0,
            ),
            Source::Files(dir) => {
                let path = format!("{dir}/{set}.out.txt");
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
                let lines: Vec<&str> = text.lines().collect();
                assert_eq!(
                    lines.len(),
                    utterances.len(),
                    "{path}: one line per utterance"
                );
                let mut misaligned = 0;
                let marks = lines
                    .iter()
                    .zip(utterances)
                    .map(|(line, words)| {
                        let (w, m) = labelled_words(line);
                        if &w == words {
                            m
                        } else {
                            misaligned += 1;
                            vec![Mark::None; words.len()]
                        }
                    })
                    .collect();
                (marks, misaligned)
            }
        }
    }
}

/// `dir/name.tsv` -> `name`, `dir/sgd.test.txt` -> `sgd.test`.
fn set_name(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.strip_suffix(".tsv")
        .or_else(|| base.strip_suffix(".txt"))
        .unwrap_or(base)
        .to_owned()
}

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

fn categories(source: &Source, path: &str, show: bool) {
    let text = std::fs::read_to_string(path).expect("read cases");
    let mut by: BTreeMap<String, Tally> = BTreeMap::new();
    let cases: Vec<(&str, &str)> = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| l.split_once('\t').expect("category<TAB>text"))
        .collect();
    let labelled: Vec<(Vec<String>, Vec<Mark>)> =
        cases.iter().map(|(_, t)| labelled_words(t)).collect();
    let words: Vec<Vec<String>> = labelled.iter().map(|(w, _)| w.clone()).collect();
    let (predictions, misaligned) = source.predict(&set_name(path), &words);
    if misaligned > 0 {
        println!("{misaligned} predicted lines changed the words (counted as unpunctuated)");
    }
    for (((category, gold_text), (words, gold)), predicted) in
        cases.iter().zip(&labelled).zip(predictions)
    {
        let (category, gold) = (*category, gold.clone());
        let is = |m: Mark, kind: usize| match kind {
            0 => matches!(m, Mark::Period | Mark::Question),
            1 => m == Mark::Question,
            _ => m == Mark::Comma,
        };
        for name in [category, "ALL"] {
            let t = by.entry(name.to_owned()).or_default();
            t.cases += 1;
            t.exact += u32::from(predicted == gold);
            t.ends_exact += u32::from(
                predicted
                    .iter()
                    .zip(&gold)
                    .all(|(p, g)| is(*p, 0) == is(*g, 0) && is(*p, 1) == is(*g, 1)),
            );
            for (kind, counts) in t.counts.iter_mut().enumerate() {
                for (p, g) in predicted.iter().zip(&gold) {
                    counts[0] += u32::from(is(*p, kind) && is(*g, kind));
                    counts[1] += u32::from(is(*p, kind));
                    counts[2] += u32::from(is(*g, kind));
                }
            }
        }
        if show && predicted != gold {
            let got: Vec<String> = words
                .iter()
                .zip(&predicted)
                .map(|(w, m)| {
                    format!(
                        "{w}{}",
                        match m {
                            Mark::Comma => ",",
                            Mark::Period => ".",
                            Mark::Question => "?",
                            Mark::None => "",
                        }
                    )
                })
                .collect();
            println!(
                "[{category}]\n  want: {gold_text}\n  got:  {}",
                got.join(" ")
            );
        }
    }
    println!(
        "{:<13} {:>5} {:>7} {:>9}   {:>9} {:>9}   {:>9} {:>9}   {:>9} {:>9}",
        "category",
        "cases",
        "exact%",
        "ends ok%",
        "end P%",
        "end R%",
        "? P%",
        "? R%",
        ", P%",
        ", R%"
    );
    for (name, t) in by
        .iter()
        .filter(|(n, _)| *n != "ALL")
        .chain(by.iter().filter(|(n, _)| *n == "ALL"))
    {
        let c = t.counts;
        println!(
            "{:<13} {:>5} {:>7} {:>9}   {:>9} {:>9}   {:>9} {:>9}   {:>9} {:>9}",
            name,
            t.cases,
            pct(t.exact, t.cases),
            pct(t.ends_exact, t.cases),
            pct(c[0][0], c[0][1]),
            pct(c[0][0], c[0][2]),
            pct(c[1][0], c[1][1]),
            pct(c[1][0], c[1][2]),
            pct(c[2][0], c[2][1]),
            pct(c[2][0], c[2][2])
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let show = args.iter().any(|a| a == "--show");
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let (inputs, predictions) = (value("--inputs"), value("--predictions"));
    let limit: usize = value("--limit").map_or(usize::MAX, |v| v.parse().expect("--limit N"));
    // Arguments that are neither options nor option values nor a model.
    let paths: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            let after_option = *i > 0
                && matches!(
                    args[i - 1].as_str(),
                    "--inputs" | "--predictions" | "--limit"
                );
            !a.starts_with("--") && !a.ends_with(".bin") && !after_option
        })
        .map(|(_, a)| a)
        .collect();
    let heldout = |path: &str| -> Vec<common::Utterance> {
        common::heldout(path).into_iter().take(limit).collect()
    };
    if let Some(dir) = inputs {
        std::fs::create_dir_all(&dir).expect("create inputs dir");
        for path in &paths {
            let lines: Vec<String> = if path.ends_with(".tsv") {
                let text = std::fs::read_to_string(path).expect("read cases");
                text.lines()
                    .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
                    .map(|l| {
                        labelled_words(l.split_once('\t').expect("category<TAB>text").1)
                            .0
                            .join(" ")
                    })
                    .collect()
            } else {
                heldout(path).iter().map(|(w, _)| w.join(" ")).collect()
            };
            let out = format!("{dir}/{}.in.txt", set_name(path));
            std::fs::write(&out, lines.join("\n") + "\n").expect("write inputs");
            println!("{out}: {} utterances", lines.len());
        }
        return;
    }
    let source = match predictions {
        Some(dir) => {
            println!("predictions from {dir}");
            Source::Files(dir)
        }
        None => {
            let model = match args.iter().find(|a| a.ends_with(".bin")) {
                Some(path) => Model::from_bytes(&std::fs::read(path).expect("read model"))
                    .expect("valid model"),
                None => english(),
            };
            println!("model: {} bytes", model.size_bytes());
            Source::Model(Box::new(model))
        }
    };
    let mut all = common::Stats::default();
    let mut sets = 0;
    for path in paths {
        if path.ends_with(".tsv") {
            categories(&source, path, show);
        } else {
            let test = heldout(path);
            let started = std::time::Instant::now();
            let words: Vec<Vec<String>> = test.iter().map(|(w, _)| w.clone()).collect();
            let (predicted, misaligned) = source.predict(&set_name(path), &words);
            let mut stats = common::score(&test, &predicted);
            stats.seconds = started.elapsed().as_secs_f64();
            if misaligned > 0 {
                println!("{path}: {misaligned} predicted lines changed the words (counted as unpunctuated)");
            }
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
