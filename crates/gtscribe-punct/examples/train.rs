//! Train and evaluate the small punctuation model.
//!
//!   cargo run --release -p gtscribe-punct --example train -- \
//!       sentences.txt model.bin [--bits 18] [--epochs 5]
//!
//! `sentences.txt` holds one punctuated sentence per line. Utterances are
//! made by joining one to four consecutive lines, as dictation runs
//! sentences together. The last 5 % of lines are held out for evaluation.

use gtscribe_punct::{gap_features, labelled_words, sentence_features, Mark, Model, BOUNDARY, COMMA, QUESTION, TABLES};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

type Utterance = (Vec<String>, Vec<Mark>);

fn utterances(lines: &[&str], rng: &mut Rng) -> Vec<Utterance> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let take = 1 + (rng.next() % 4) as usize;
        let (mut words, mut marks) = (Vec::new(), Vec::new());
        for line in &lines[i..(i + take).min(lines.len())] {
            let (w, mut m) = labelled_words(line);
            if w.is_empty() {
                continue;
            }
            // A line is a sentence even if its punctuation was missing.
            if let Some(last) = m.last_mut() {
                if matches!(*last, Mark::None | Mark::Comma) {
                    *last = Mark::Period;
                }
            }
            words.extend(w);
            marks.extend(m);
        }
        i += take;
        if !words.is_empty() && words.len() <= 120 {
            out.push((words, marks));
        }
    }
    out
}

/// One binary logistic-regression classifier with averaged weights.
struct Learner {
    w: Vec<f32>,
    sum: Vec<f32>,
    step: f32,
    mask: u64,
}

impl Learner {
    fn new(bits: u32) -> Self {
        Learner { w: vec![0.0; 1 << bits], sum: vec![0.0; 1 << bits], step: 0.0, mask: (1 << bits) - 1 }
    }
    fn score(&self, feats: &[u64]) -> f32 {
        feats.iter().map(|f| self.w[(f & self.mask) as usize]).sum()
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
            self.w[i] -= lr * g;
            self.sum[i] -= lr * g * self.step;
        }
    }
    fn averaged(&self) -> Vec<f32> {
        self.w.iter().zip(&self.sum).map(|(w, s)| w - s / self.step.max(1.0)).collect()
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (input, output) = (&args[1], &args[2]);
    let flag = |name: &str, default: u32| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default);
    let (bits, epochs) = (flag("--bits", 18), flag("--epochs", 5));
    let text = std::fs::read_to_string(input).expect("read sentences");
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    // Hold out the last 5 % for the report and the 5 % before it for thresholds.
    let (a, b) = (lines.len() * 90 / 100, lines.len() * 95 / 100);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut train = utterances(&lines[..a], &mut rng);
    let tune = utterances(&lines[a..b], &mut rng);
    let test = utterances(&lines[b..], &mut rng);
    eprintln!("{} lines -> {} training, {} tuning, {} held-out utterances", lines.len(), train.len(), tune.len(), test.len());

    let mut learners = [Learner::new(bits), Learner::new(bits), Learner::new(bits)];
    let mut feats = Vec::new();
    for epoch in 0..epochs {
        for i in (1..train.len()).rev() {
            train.swap(i, (rng.next() % (i as u64 + 1)) as usize);
        }
        let lr = 0.1 / (1.0 + epoch as f32);
        for (words, marks) in &train {
            let refs: Vec<&str> = words.iter().map(String::as_str).collect();
            let mut start = 0;
            for i in 0..refs.len() {
                let end = matches!(marks[i], Mark::Period | Mark::Question);
                gap_features(&refs, i, start, &mut feats);
                // The last word always ends a sentence, so it teaches nothing.
                if i + 1 < refs.len() {
                    learners[BOUNDARY].update(&feats, end, lr);
                }
                if end {
                    sentence_features(&refs[start..=i], &mut feats);
                    learners[QUESTION].update(&feats, marks[i] == Mark::Question, lr);
                    start = i + 1; // gold sentence starts while training
                } else {
                    learners[COMMA].update(&feats, marks[i] == Mark::Comma, lr);
                }
            }
        }
        eprintln!("epoch {} done", epoch + 1);
    }
    let tables: Vec<Vec<f32>> = learners.iter().map(Learner::averaged).collect();

    // Choose each decision threshold on the tuning set.
    let score = |t: usize, feats: &[u64]| -> f32 { feats.iter().map(|f| tables[t][(f & ((1u64 << bits) - 1)) as usize]).sum() };
    let mut scored: [Vec<(f32, bool)>; TABLES] = [Vec::new(), Vec::new(), Vec::new()];
    for (words, marks) in &tune {
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        let mut start = 0;
        for i in 0..refs.len() {
            let end = matches!(marks[i], Mark::Period | Mark::Question);
            gap_features(&refs, i, start, &mut feats);
            if i + 1 < refs.len() {
                scored[BOUNDARY].push((score(BOUNDARY, &feats), end));
            }
            if end {
                sentence_features(&refs[start..=i], &mut feats);
                scored[QUESTION].push((score(QUESTION, &feats), marks[i] == Mark::Question));
                start = i + 1;
            } else {
                scored[COMMA].push((score(COMMA, &feats), marks[i] == Mark::Comma));
            }
        }
    }
    // A wrong comma is more annoying than a missing one, so commas must be
    // right at least three times out of four; the other two balance
    // precision and recall.
    let [boundary, question, comma] = scored;
    let thresholds = [best_threshold(boundary), best_threshold(question), threshold_for_precision(comma, 0.75)];
    eprintln!("thresholds: boundary {:.2}, question {:.2}, comma {:.2}", thresholds[0], thresholds[1], thresholds[2]);

    let bytes = Model::quantize(bits, [&tables[0], &tables[1], &tables[2]], thresholds);
    std::fs::write(output, &bytes).expect("write model");
    let model = Model::from_bytes(&bytes).unwrap();
    eprintln!("model: {} bytes", model.size_bytes());

    // Evaluate the quantized model exactly as it will run (its own sentence starts).
    let mut confusion = [[0u64; 4]; 4];
    let (mut exact, mut words_total) = (0u64, 0u64);
    let started = std::time::Instant::now();
    for (words, marks) in &test {
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        let predicted = model.predict(&refs);
        exact += u64::from(predicted == *marks);
        words_total += refs.len() as u64;
        for (g, p) in marks.iter().zip(&predicted) {
            confusion[*g as usize][*p as usize] += 1;
        }
    }
    let per_word = started.elapsed().as_secs_f64() / words_total as f64 * 1e6;
    println!("held-out: {} utterances, {} words, {:.2} microseconds per word", test.len(), words_total, per_word);
    println!("utterances punctuated exactly right: {:.1} %", 100.0 * exact as f64 / test.len() as f64);
    println!("{:<10} {:>9} {:>9} {:>9} {:>9}", "mark", "precision", "recall", "F1", "count");
    for (k, name) in ["none", "comma", "period", "question"].iter().enumerate() {
        let tp = confusion[k][k] as f64;
        let predicted: u64 = (0..4).map(|g| confusion[g][k]).sum();
        let actual: u64 = confusion[k].iter().sum();
        let (p, r) = (tp / predicted.max(1) as f64, tp / actual.max(1) as f64);
        println!("{:<10} {:>8.1}% {:>8.1}% {:>8.1}% {:>9}", name, 100.0 * p, 100.0 * r, 200.0 * p * r / (p + r).max(1e-9), actual);
    }
    // Sentence ends regardless of which end mark.
    let end = |m: usize| m >= 2;
    let (mut tp, mut fp, mut fnn) = (0f64, 0f64, 0f64);
    for g in 0..4 {
        for p in 0..4 {
            let n = confusion[g][p] as f64;
            match (end(g), end(p)) {
                (true, true) => tp += n,
                (false, true) => fp += n,
                (true, false) => fnn += n,
                _ => {}
            }
        }
    }
    println!("sentence ends (either mark): precision {:.1}%, recall {:.1}%", 100.0 * tp / (tp + fp), 100.0 * tp / (tp + fnn));
    for sample in ["hello world how are you i am fine", "what time is it i think we should leave now", "i went to the store and bought milk eggs and bread do you need anything else", "can you send me the report by friday thanks"] {
        println!("  {sample}\n  -> {}", model.punctuate(sample));
    }
}
