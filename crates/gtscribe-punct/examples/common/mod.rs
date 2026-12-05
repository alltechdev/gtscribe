//! Code shared by the trainer and the evaluator: building run-together
//! utterances from punctuated lines and scoring a model on them.
#![allow(dead_code)]

use gtscribe_punct::{labelled_words, Mark, Model};

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

pub type Utterance = (Vec<String>, Vec<Mark>);

/// How many lines to join into one utterance: mostly one to four, as
/// dictation runs sentences together, sometimes up to eight.
pub fn take(rng: &mut Rng) -> usize {
    match rng.next() % 16 {
        0 => 5 + (rng.next() % 4) as usize,
        k => 1 + (k % 4) as usize,
    }
}

/// Words and marks of one line. A line is a sentence even if its final
/// punctuation was missing.
pub fn line_words(line: &str) -> (Vec<String>, Vec<Mark>) {
    let (w, mut m) = labelled_words(line);
    if let Some(last) = m.last_mut() {
        if matches!(*last, Mark::None | Mark::Comma) {
            *last = Mark::Period;
        }
    }
    (w, m)
}

/// Join consecutive lines into utterances of at most 120 words.
pub fn utterances(lines: &[&str], rng: &mut Rng) -> Vec<Utterance> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let n = take(rng);
        let (mut words, mut marks) = (Vec::new(), Vec::new());
        for line in &lines[i..(i + n).min(lines.len())] {
            let (w, m) = line_words(line);
            words.extend(w);
            marks.extend(m);
        }
        i += n;
        if !words.is_empty() && words.len() <= 120 {
            out.push((words, marks));
        }
    }
    out
}

/// Held-out utterances from a file of punctuated lines, always built the
/// same way so that runs can be compared.
pub fn heldout(path: &str) -> Vec<Utterance> {
    let text = std::fs::read_to_string(path).expect("read held-out sentences");
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    utterances(&lines, &mut Rng(0x2545_f491_4f6c_dd1d))
}

#[derive(Default, Clone)]
pub struct Stats {
    pub confusion: [[u64; 4]; 4],
    pub utterances: u64,
    pub exact: u64,
    pub words: u64,
    pub seconds: f64,
}

impl Stats {
    pub fn add(&mut self, other: &Stats) {
        for g in 0..4 {
            for p in 0..4 {
                self.confusion[g][p] += other.confusion[g][p];
            }
        }
        self.utterances += other.utterances;
        self.exact += other.exact;
        self.words += other.words;
        self.seconds += other.seconds;
    }

    /// Precision, recall and F1 of one mark (1 comma, 2 period, 3 question),
    /// or of sentence ends of either kind (4).
    pub fn prf(&self, mark: usize) -> (f64, f64, f64) {
        let is = |m: usize| if mark == 4 { m >= 2 } else { m == mark };
        let (mut tp, mut fp, mut fnn) = (0u64, 0u64, 0u64);
        for (g, row) in self.confusion.iter().enumerate() {
            for (p, &n) in row.iter().enumerate() {
                match (is(g), is(p)) {
                    // For either-kind ends a period for a question still counts.
                    (true, true) if mark == 4 || g == p => tp += n,
                    (true, true) => {}
                    (false, true) => fp += n,
                    (true, false) => fnn += n,
                    _ => {}
                }
            }
        }
        let p = tp as f64 / (tp + fp).max(1) as f64;
        let r = tp as f64 / (tp + fnn).max(1) as f64;
        (p, r, 2.0 * p * r / (p + r).max(1e-9))
    }

    pub fn print(&self, name: &str) {
        println!(
            "{name}: {} utterances, {} words, {:.2} microseconds per word, exactly right {:.1} %",
            self.utterances,
            self.words,
            self.seconds / self.words.max(1) as f64 * 1e6,
            100.0 * self.exact as f64 / self.utterances.max(1) as f64
        );
        println!(
            "  {:<10} {:>9} {:>9} {:>9}",
            "mark", "precision", "recall", "F1"
        );
        for (k, label) in [(2, "period"), (3, "question"), (1, "comma"), (4, "any end")] {
            let (p, r, f) = self.prf(k);
            println!(
                "  {:<10} {:>8.1}% {:>8.1}% {:>8.1}%",
                label,
                100.0 * p,
                100.0 * r,
                100.0 * f
            );
        }
    }

    /// One line for the experiment log.
    pub fn summary(&self) -> String {
        let f = |k| {
            let (p, r, f) = self.prf(k);
            format!("{:.1}/{:.1}/{:.1}", 100.0 * p, 100.0 * r, 100.0 * f)
        };
        format!(
            ". {} ? {} , {} end {} exact {:.1}",
            f(2),
            f(3),
            f(1),
            f(4),
            100.0 * self.exact as f64 / self.utterances.max(1) as f64
        )
    }
}

pub fn evaluate(model: &Model, test: &[Utterance]) -> Stats {
    let refs: Vec<Vec<&str>> = test
        .iter()
        .map(|(w, _)| w.iter().map(String::as_str).collect())
        .collect();
    let started = std::time::Instant::now();
    let predicted: Vec<Vec<Mark>> = refs.iter().map(|r| model.predict(r)).collect();
    let mut s = score(test, &predicted);
    s.seconds = started.elapsed().as_secs_f64();
    s
}

/// Compare predicted marks with the gold ones.
#[allow(dead_code)] // not every example that includes this module uses it
pub fn score(test: &[Utterance], predicted: &[Vec<Mark>]) -> Stats {
    let mut s = Stats::default();
    for ((_, gold), pred) in test.iter().zip(predicted) {
        s.utterances += 1;
        s.words += gold.len() as u64;
        s.exact += u64::from(pred == gold);
        for (g, p) in gold.iter().zip(pred) {
            s.confusion[*g as usize][*p as usize] += 1;
        }
    }
    s
}
