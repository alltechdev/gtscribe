//! Train and evaluate the small punctuation model.
//!
//!   cargo run --release -p gtscribe-punct --example train -- \
//!       <corpus> model.bin [--bits 18] [--wbits 8] [--epochs 5] [options]
//!
//! `<corpus>` is either one file of punctuated sentences, one per line (the
//! last 10 % are held out: 5 % to choose thresholds, 5 % to report), or a
//! comma-separated list of `prefix[:weight]`, where `prefix.train.txt`,
//! `prefix.dev.txt` and `prefix.test.txt` exist (as written by
//! scripts/prepare-text-corpus.sh). A weight scales how many utterances of a
//! source are used per epoch (0.5: half of them, 2: each twice).
//!
//! Utterances are made by joining consecutive lines, mostly one to four,
//! as dictation runs sentences together.
//!
//! Options: --bits-boundary/--bits-question/--bits-comma N (table sizes,
//! default --bits), --wbits 4|8 (weight bits), --opt adagrad|sgd, --lr X,
//! --comma-precision P (precision the comma threshold aims for; 0 chooses
//! the best F1), --end-precision P (same for sentence ends), --init M (start
//! from the weights of model M instead of zero).

#[path = "common/mod.rs"]
mod common;

use common::{line_words, take, Rng};
use gtscribe_punct::{
    comma_features, gap_features, sentence_features, sentence_gap_features, Mark, Model, TableSpec,
    BOUNDARY, COMMA, QUESTION,
};
use std::collections::HashMap;

/// Utterances as word ids, packed.
#[derive(Default)]
struct Corpus {
    words: Vec<u32>,
    marks: Vec<Mark>,
    /// End offset of every utterance.
    ends: Vec<usize>,
}

struct Vocab {
    ids: HashMap<String, u32>,
    words: Vec<String>,
}

impl Vocab {
    fn id(&mut self, w: String) -> u32 {
        if let Some(&id) = self.ids.get(&w) {
            return id;
        }
        let id = self.words.len() as u32;
        self.words.push(w.clone());
        self.ids.insert(w, id);
        id
    }
}

fn load(lines: &[&str], rng: &mut Rng, vocab: &mut Vocab) -> Corpus {
    let mut c = Corpus::default();
    let mut i = 0;
    while i < lines.len() {
        let n = take(rng);
        let before = c.words.len();
        for line in &lines[i..(i + n).min(lines.len())] {
            let (w, m) = line_words(line);
            c.words.extend(w.into_iter().map(|w| vocab.id(w)));
            c.marks.extend(m);
        }
        i += n;
        let len = c.words.len() - before;
        if len == 0 || len > 120 {
            c.words.truncate(before);
            c.marks.truncate(before);
        } else {
            c.ends.push(c.words.len());
        }
    }
    c
}

/// One binary logistic-regression classifier over signed hashed features,
/// with averaged weights.
struct Learner {
    w: Vec<f32>,
    sum: Vec<f32>,
    /// Sum of squared gradients, for AdaGrad.
    g2: Vec<f32>,
    step: f32,
    mask: u64,
    adagrad: bool,
}

fn sign(f: u64) -> f32 {
    if f >> 63 == 1 {
        -1.0
    } else {
        1.0
    }
}

impl Learner {
    fn new(bits: u32, adagrad: bool) -> Self {
        let n = 1 << bits;
        Learner {
            w: vec![0.0; n],
            sum: vec![0.0; n],
            g2: if adagrad { vec![0.0; n] } else { Vec::new() },
            step: 0.0,
            mask: (1 << bits) - 1,
            adagrad,
        }
    }
    fn score(&self, feats: &[u64]) -> f32 {
        feats
            .iter()
            .map(|f| sign(*f) * self.w[(f & self.mask) as usize])
            .sum()
    }
    fn update(&mut self, feats: &[u64], positive: bool, lr: f32) {
        let p = 1.0 / (1.0 + (-self.score(feats)).exp());
        let g = p - if positive { 1.0 } else { 0.0 };
        self.step += 1.0;
        if g.abs() < 1e-4 {
            return;
        }
        for f in feats {
            let i = (f & self.mask) as usize;
            let gi = g * sign(*f);
            let delta = if self.adagrad {
                self.g2[i] += gi * gi;
                lr * gi / (self.g2[i] + 1.0).sqrt()
            } else {
                lr * gi
            };
            self.w[i] -= delta;
            self.sum[i] -= delta * self.step;
        }
    }
    fn averaged(&self) -> Vec<f32> {
        self.w
            .iter()
            .zip(&self.sum)
            .map(|(w, s)| w - s / self.step.max(1.0))
            .collect()
    }
}

/// The threshold that maximizes F1 for (score, is positive) pairs.
fn best_threshold(mut scored: Vec<(f32, bool)>) -> f32 {
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let positives = scored.iter().filter(|s| s.1).count() as f32;
    let (mut tp, mut best, mut threshold) = (0f32, 0f32, 0f32);
    for (k, (score, positive)) in scored.iter().enumerate() {
        if *positive {
            tp += 1.0;
        }
        let f1 = 2.0 * tp / (k as f32 + 1.0 + positives);
        if f1 > best {
            best = f1;
            threshold = *score - 1e-4;
        }
    }
    threshold
}

/// The lowest threshold whose precision is at least `target`.
fn threshold_for_precision(mut scored: Vec<(f32, bool)>, target: f32) -> f32 {
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut tp, mut threshold) = (0f32, f32::MAX);
    for (k, (score, positive)) in scored.iter().enumerate() {
        if *positive {
            tp += 1.0;
        }
        // Ignore the first few items, where precision is too noisy to trust.
        if k >= 200 && tp / (k as f32 + 1.0) >= target {
            threshold = *score - 1e-4;
        }
    }
    threshold
}

fn threshold(scored: Vec<(f32, bool)>, precision: f32) -> f32 {
    if precision > 0.0 {
        threshold_for_precision(scored, precision)
    } else {
        best_threshold(scored)
    }
}

/// Run `f` on the features of every decision of one utterance, with gold
/// sentence starts and commas: f(table, features, positive).
fn decisions(
    words: &[&str],
    marks: &[Mark],
    feats: &mut Vec<u64>,
    mut f: impl FnMut(usize, &[u64], bool),
) {
    let (mut start, mut since) = (0, 0);
    for i in 0..words.len() {
        let end = matches!(marks[i], Mark::Period | Mark::Question);
        gap_features(words, i, feats);
        sentence_gap_features(words, i, start, since, feats);
        // The last word always ends a sentence, so it teaches nothing.
        if i + 1 < words.len() {
            f(BOUNDARY, feats, end);
        }
        if end {
            sentence_features(&words[start..=i], feats);
            f(QUESTION, feats, marks[i] == Mark::Question);
            start = i + 1;
            since = 0;
        } else {
            comma_features(words, i, feats);
            f(COMMA, feats, marks[i] == Mark::Comma);
            since = if marks[i] == Mark::Comma {
                1
            } else if since > 0 {
                since + 1
            } else {
                0
            };
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (input, output) = (&args[1], &args[2]);
    let flag = |name: &str, default: f32| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let bits = flag("--bits", 18.0) as u32;
    let table_bits = [
        flag("--bits-boundary", bits as f32) as u32,
        flag("--bits-question", bits as f32) as u32,
        flag("--bits-comma", bits as f32) as u32,
    ];
    let wbits = flag("--wbits", 8.0) as u32;
    let epochs = flag("--epochs", 5.0) as usize;
    let adagrad = args
        .iter()
        .position(|a| a == "--opt")
        .and_then(|i| args.get(i + 1))
        .is_none_or(|o| o != "sgd");
    let lr = flag("--lr", if adagrad { 0.3 } else { 0.1 });
    let (comma_precision, end_precision) = (
        flag("--comma-precision", 0.75),
        flag("--end-precision", 0.0),
    );

    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut vocab = Vocab {
        ids: HashMap::new(),
        words: Vec::new(),
    };
    let mut sources: Vec<(String, f32, Corpus, Corpus, Vec<common::Utterance>)> = Vec::new();
    let read =
        |path: &str| std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    if std::path::Path::new(input).is_file() {
        let text = read(input);
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let (a, b) = (lines.len() * 90 / 100, lines.len() * 95 / 100);
        let train = load(&lines[..a], &mut rng, &mut vocab);
        let tune = load(&lines[a..b], &mut rng, &mut vocab);
        let test = common::utterances(&lines[b..], &mut Rng(0x2545_f491_4f6c_dd1d));
        sources.push((input.clone(), 1.0, train, tune, test));
    } else {
        for spec in input.split(',') {
            let (prefix, weight) = match spec.rsplit_once(':') {
                Some((p, w)) => (p, w.parse().expect("weight")),
                None => (spec, 1.0),
            };
            let lines_of = |text: &String| -> Vec<String> {
                text.lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            let train_text = lines_of(&read(&format!("{prefix}.train.txt")));
            let train = load(
                &train_text.iter().map(String::as_str).collect::<Vec<_>>(),
                &mut rng,
                &mut vocab,
            );
            drop(train_text);
            let dev_text = lines_of(&read(&format!("{prefix}.dev.txt")));
            let tune = load(
                &dev_text.iter().map(String::as_str).collect::<Vec<_>>(),
                &mut rng,
                &mut vocab,
            );
            let test = common::heldout(&format!("{prefix}.test.txt"));
            sources.push((prefix.to_owned(), weight, train, tune, test));
        }
    }
    for (name, weight, train, tune, test) in &sources {
        eprintln!(
            "{name}: weight {weight}, {} training utterances ({} words), {} tuning, {} held-out",
            train.ends.len(),
            train.words.len(),
            tune.ends.len(),
            test.len()
        );
    }
    eprintln!("vocabulary: {} words", vocab.words.len());

    let mut learners = [
        Learner::new(table_bits[0], adagrad),
        Learner::new(table_bits[1], adagrad),
        Learner::new(table_bits[2], adagrad),
    ];
    // --init: continue from an existing model's weights (folded or repeated
    // to this size), so what it learned from text not available now is kept
    // as a starting point.
    if let Some(path) = args
        .iter()
        .position(|a| a == "--init")
        .and_then(|i| args.get(i + 1))
    {
        let data = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let init = Model::from_bytes(&data)
            .unwrap_or_else(|e| panic!("{path}: {e}"))
            .logit_tables();
        for (l, (w, _)) in learners.iter_mut().zip(&init) {
            let n = l.w.len();
            if w.len() >= n {
                for (i, x) in w.iter().enumerate() {
                    l.w[i % n] += x;
                }
            } else {
                for i in 0..n {
                    l.w[i] = w[i % w.len()];
                }
            }
        }
        eprintln!("starting from {path}");
    }
    let mut feats = Vec::new();
    let mut refs: Vec<&str> = Vec::new();
    for epoch in 0..epochs {
        // (source, utterance) pairs for this epoch, each source scaled by its weight.
        let mut order: Vec<(u32, u32)> = Vec::new();
        for (s, (_, weight, train, _, _)) in sources.iter().enumerate() {
            for u in 0..train.ends.len() {
                let mut copies = weight.floor() as u32;
                if (rng.next() % 1_000_000) as f32 / 1e6 < weight.fract() {
                    copies += 1;
                }
                for _ in 0..copies {
                    order.push((s as u32, u as u32));
                }
            }
        }
        for i in (1..order.len()).rev() {
            order.swap(i, (rng.next() % (i as u64 + 1)) as usize);
        }
        let rate = if adagrad {
            lr
        } else {
            lr / (1.0 + epoch as f32)
        };
        for &(s, u) in &order {
            let c = &sources[s as usize].2;
            let (from, to) = (
                if u == 0 { 0 } else { c.ends[u as usize - 1] },
                c.ends[u as usize],
            );
            refs.clear();
            refs.extend(
                c.words[from..to]
                    .iter()
                    .map(|&id| vocab.words[id as usize].as_str()),
            );
            decisions(&refs, &c.marks[from..to], &mut feats, |t, f, positive| {
                learners[t].update(f, positive, rate)
            });
        }
        eprintln!("epoch {} done: {} utterances", epoch + 1, order.len());
    }
    let tables: Vec<Vec<f32>> = learners.iter().map(Learner::averaged).collect();
    drop(learners);

    // Choose each decision threshold on the tuning sets.
    let mut scored: [Vec<(f32, bool)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (_, _, _, tune, _) in &sources {
        for u in 0..tune.ends.len() {
            let (from, to) = (if u == 0 { 0 } else { tune.ends[u - 1] }, tune.ends[u]);
            refs.clear();
            refs.extend(
                tune.words[from..to]
                    .iter()
                    .map(|&id| vocab.words[id as usize].as_str()),
            );
            decisions(
                &refs,
                &tune.marks[from..to],
                &mut feats,
                |t, f, positive| {
                    let mask = (tables[t].len() - 1) as u64;
                    let s: f32 = f
                        .iter()
                        .map(|x| sign(*x) * tables[t][(x & mask) as usize])
                        .sum();
                    scored[t].push((s, positive));
                },
            );
        }
    }
    let [boundary, question, comma] = scored;
    let thresholds = [
        threshold(boundary, end_precision),
        best_threshold(question),
        threshold(comma, comma_precision),
    ];
    eprintln!(
        "thresholds: boundary {:.2}, question {:.2}, comma {:.2}",
        thresholds[0], thresholds[1], thresholds[2]
    );

    let spec = |t: usize| TableSpec {
        weights: &tables[t],
        threshold: thresholds[t],
        weight_bits: wbits,
    };
    let bytes = Model::quantize([spec(0), spec(1), spec(2)]);
    std::fs::write(output, &bytes).expect("write model");
    let model = Model::from_bytes(&bytes).unwrap();
    println!(
        "model: {} bytes, tables 2^{}/2^{}/2^{}, {} bit weights",
        model.size_bytes(),
        table_bits[0],
        table_bits[1],
        table_bits[2],
        wbits
    );

    // Evaluate the quantized model exactly as it will run.
    let mut all = common::Stats::default();
    for (name, _, _, _, test) in &sources {
        let stats = common::evaluate(&model, test);
        stats.print(name);
        println!("  log: {}", stats.summary());
        all.add(&stats);
    }
    if sources.len() > 1 {
        all.print("all held-out sets");
        println!("  log: {}", all.summary());
    }
    for sample in [
        "hello world how are you i am fine",
        "what time is it i think we should leave now",
        "i went to the store and bought milk eggs and bread do you need anything else",
        "can you send me the report by friday thanks",
    ] {
        println!("  {sample}\n  -> {}", model.punctuate(sample));
    }
}
