//! Train and evaluate the small punctuation model.
//!
//!   cargo run --release -p gtscribe-punct --example train -- \
//!       sentences.txt model.bin [--bits 17] [--epochs 5]
//!
//! `sentences.txt` holds one punctuated sentence per line. Utterances are
//! made by joining one to four consecutive lines, as dictation runs
//! sentences together. The last 5 % of lines are held out for evaluation.

use gtscribe_punct::{features, labelled_words, Mark, Model, CLASSES};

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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (input, output) = (&args[1], &args[2]);
    let flag = |name: &str, default: u32| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default);
    let (bits, epochs) = (flag("--bits", 17), flag("--epochs", 5));
    let text = std::fs::read_to_string(input).expect("read sentences");
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let split = lines.len() * 95 / 100;
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut train = utterances(&lines[..split], &mut rng);
    let test = utterances(&lines[split..], &mut rng);
    eprintln!("{} lines -> {} training and {} held-out utterances", lines.len(), train.len(), test.len());

    let mask = (1u64 << bits) - 1;
    let mut w = vec![0f32; CLASSES << bits];
    let mut sum = vec![0f32; CLASSES << bits]; // for weight averaging
    let mut feats = Vec::new();
    let mut step = 0f32;
    for epoch in 0..epochs {
        // Shuffle.
        for i in (1..train.len()).rev() {
            train.swap(i, (rng.next() % (i as u64 + 1)) as usize);
        }
        let lr = 0.1 / (1.0 + epoch as f32);
        let (mut loss, mut count) = (0f64, 0u64);
        for (words, marks) in &train {
            let refs: Vec<&str> = words.iter().map(String::as_str).collect();
            let mut start = 0;
            for i in 0..refs.len() {
                features(&refs, i, start, &mut feats);
                let mut s = [0f32; CLASSES];
                for f in &feats {
                    let row = ((f & mask) as usize) * CLASSES;
                    for k in 0..CLASSES {
                        s[k] += w[row + k];
                    }
                }
                let max = s.iter().cloned().fold(f32::MIN, f32::max);
                let z: f32 = s.iter().map(|v| (v - max).exp()).sum();
                let gold = marks[i] as usize;
                loss -= f64::from(((s[gold] - max).exp() / z).max(1e-9).ln());
                count += 1;
                step += 1.0;
                for k in 0..CLASSES {
                    let p = (s[k] - max).exp() / z;
                    let g = p - if k == gold { 1.0 } else { 0.0 };
                    if g.abs() < 1e-4 {
                        continue;
                    }
                    for f in &feats {
                        let idx = ((f & mask) as usize) * CLASSES + k;
                        w[idx] -= lr * g;
                        sum[idx] -= lr * g * step;
                    }
                }
                if matches!(marks[i], Mark::Period | Mark::Question) {
                    start = i + 1; // gold sentence starts while training
                }
            }
        }
        eprintln!("epoch {} loss {:.4}", epoch + 1, loss / count as f64);
    }
    // Averaged weights: w_avg = w - sum / steps.
    for (a, s) in w.iter_mut().zip(&sum) {
        *a -= s / step;
    }
    let bytes = Model::quantize(bits, &w);
    std::fs::write(output, &bytes).expect("write model");
    let model = Model::from_bytes(&bytes).unwrap();
    eprintln!("model: {} bytes", model.size_bytes());

    // Evaluate the quantized model exactly as it will run (its own sentence starts).
    let mut confusion = [[0u64; CLASSES]; CLASSES];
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
        let predicted: u64 = (0..CLASSES).map(|g| confusion[g][k]).sum();
        let actual: u64 = confusion[k].iter().sum();
        let (p, r) = (tp / predicted.max(1) as f64, tp / actual.max(1) as f64);
        println!("{:<10} {:>8.1}% {:>8.1}% {:>8.1}% {:>9}", name, 100.0 * p, 100.0 * r, 200.0 * p * r / (p + r).max(1e-9), actual);
    }
}
