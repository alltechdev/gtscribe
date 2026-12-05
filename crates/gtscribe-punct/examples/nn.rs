//! Experiment: a small bidirectional recurrent model for punctuation,
//! trained here and scored on the same held-out utterances as the built-in
//! model.
//!
//!   cargo run --release -p gtscribe-punct --example nn -- \
//!       corpus/sgd:1,corpus/taskmaster:1 corpus/sgd.test.txt,corpus/topical.test.txt \
//!       [--epochs N] [--hidden N] [--dim N] [--vocab-bits N] [--lr X] [--limit N]
//!       [--cut P] [--checkpoint FILE] [--finish] [--save FILE] [--load FILE] [--model FILE]
//!       [--comma-precision X]
//!
//! Each training source is `<prefix>:<weight>`; `<prefix>.train.txt` holds
//! punctuated lines. For the gap after each word the model sees the state
//! of a recurrent layer that has read the words up to it and of one that
//! has read the words after it, backwards.

// Matrix code reads best with indices.
#![allow(clippy::needless_range_loop)]

#[path = "common/mod.rs"]
mod common;

use common::{Rng, Stats, Utterance};
use gtscribe_punct::Mark;

static VOCAB_BITS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

fn vocab() -> usize {
    1 << *VOCAB_BITS.get().unwrap_or(&15)
}
const SUFFIXES: usize = 1 << 12;

fn fnv(seed: u64, s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^= h >> 29;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^ (h >> 32)
}

fn ids(word: &str) -> (usize, usize) {
    let suffix = match word.char_indices().rev().nth(2) {
        Some((at, _)) => &word[at..],
        None => word,
    };
    (
        fnv(1, word) as usize % vocab(),
        fnv(2, suffix) as usize % SUFFIXES,
    )
}

/// One recurrent layer (GRU) and the parameters' running squared gradients.
struct Gru {
    d: usize,
    h: usize,
    /// Rows z, r, n: each `h` rows of `d + h + 1` (input, state, bias).
    w: Vec<f32>,
    g2: Vec<f32>,
}

#[derive(Default, Clone)]
struct Step {
    x: Vec<f32>,
    prev: Vec<f32>,
    z: Vec<f32>,
    r: Vec<f32>,
    n: Vec<f32>,
    a: Vec<f32>,
    out: Vec<f32>,
}

/// A dot product in eight strands, which the compiler turns into vector
/// instructions (a plain sum has to be added up in order, and is not).
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0.0f32; 8];
    let (a8, b8) = (a.chunks_exact(8), b.chunks_exact(8));
    let tail: f32 = a8
        .remainder()
        .iter()
        .zip(b8.remainder())
        .map(|(x, y)| x * y)
        .sum();
    for (x, y) in a8.zip(b8) {
        for k in 0..8 {
            lanes[k] += x[k] * y[k];
        }
    }
    lanes.iter().sum::<f32>() + tail
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

impl Gru {
    fn new(d: usize, h: usize, rng: &mut Rng) -> Self {
        let n = 3 * h * (d + h + 1);
        let scale = (1.0 / (d + h) as f32).sqrt();
        let w = (0..n)
            .map(|_| ((rng.next() % 2001) as f32 / 1000.0 - 1.0) * scale)
            .collect();
        Gru {
            d,
            h,
            w,
            g2: vec![1e-8; n],
        }
    }

    fn row(&self, gate: usize, i: usize) -> &[f32] {
        let width = self.d + self.h + 1;
        let at = (gate * self.h + i) * width;
        &self.w[at..at + width]
    }

    fn step(&self, x: &[f32], prev: &[f32], s: &mut Step) {
        let (d, h) = (self.d, self.h);
        s.x.clear();
        s.x.extend_from_slice(x);
        s.prev.clear();
        s.prev.extend_from_slice(prev);
        s.z.resize(h, 0.0);
        s.r.resize(h, 0.0);
        s.n.resize(h, 0.0);
        s.a.resize(h, 0.0);
        s.out.resize(h, 0.0);
        for i in 0..h {
            for (gate, out) in [(0, &mut s.z), (1, &mut s.r)] {
                let row = self.row(gate, i);
                out[i] = sigmoid(row[d + h] + dot(&row[..d], x) + dot(&row[d..d + h], prev));
            }
            let row = self.row(2, i);
            let from_x = row[d + h] + dot(&row[..d], x);
            s.a[i] = dot(&row[d..d + h], prev);
            s.n[i] = (from_x + s.r[i] * s.a[i]).tanh();
            s.out[i] = (1.0 - s.z[i]) * s.n[i] + s.z[i] * prev[i];
        }
    }

    /// Gradient of one step: `dout` is the gradient at its output. Adds to
    /// `grad`, and writes the gradients at the input and the earlier state.
    fn back(&self, s: &Step, dout: &[f32], grad: &mut [f32], dx: &mut [f32], dprev: &mut [f32]) {
        let (d, h) = (self.d, self.h);
        let width = d + h + 1;
        dx.iter_mut().for_each(|v| *v = 0.0);
        for i in 0..h {
            dprev[i] = dout[i] * s.z[i];
        }
        for i in 0..h {
            let dn = dout[i] * (1.0 - s.z[i]) * (1.0 - s.n[i] * s.n[i]);
            let dz = dout[i] * (s.prev[i] - s.n[i]) * s.z[i] * (1.0 - s.z[i]);
            let dr = dn * s.a[i] * s.r[i] * (1.0 - s.r[i]);
            for (gate, g, state_scale) in [(0usize, dz, 1.0f32), (1, dr, 1.0), (2, dn, s.r[i])] {
                if g == 0.0 {
                    continue;
                }
                let at = (gate * h + i) * width;
                let row = &self.w[at..at + width];
                let out = &mut grad[at..at + width];
                for k in 0..d {
                    out[k] += g * s.x[k];
                    dx[k] += g * row[k];
                }
                let gs = g * state_scale;
                for k in 0..h {
                    out[d + k] += gs * s.prev[k];
                    dprev[k] += gs * row[d + k];
                }
                out[d + h] += g;
            }
        }
    }
}

struct Net {
    dim: usize,
    hidden: usize,
    words: Vec<f32>,
    words_g2: Vec<f32>,
    suffixes: Vec<f32>,
    suffixes_g2: Vec<f32>,
    forward: Gru,
    backward: Gru,
    /// Four rows of `2 * hidden + 1`.
    out: Vec<f32>,
    out_g2: Vec<f32>,
}

/// What one pass over an utterance leaves behind for the gradient.
#[derive(Default)]
struct Trace {
    ids: Vec<(usize, usize)>,
    inputs: Vec<Vec<f32>>,
    fwd: Vec<Step>,
    bwd: Vec<Step>,
    probs: Vec<[f32; 4]>,
}

impl Net {
    /// Every weight and every running squared gradient, for checkpoints.
    fn parts_mut(&mut self) -> [&mut Vec<f32>; 10] {
        [
            &mut self.words,
            &mut self.suffixes,
            &mut self.forward.w,
            &mut self.backward.w,
            &mut self.out,
            &mut self.words_g2,
            &mut self.suffixes_g2,
            &mut self.forward.g2,
            &mut self.backward.g2,
            &mut self.out_g2,
        ]
    }

    fn new(dim: usize, hidden: usize, rng: &mut Rng) -> Self {
        let mut small = |n: usize| -> Vec<f32> {
            (0..n)
                .map(|_| ((rng.next() % 2001) as f32 / 1000.0 - 1.0) * 0.1)
                .collect()
        };
        let words = small(vocab() * dim);
        let suffixes = small(SUFFIXES * dim);
        let out = small(4 * (2 * hidden + 1));
        Net {
            dim,
            hidden,
            words_g2: vec![1e-8; words.len()],
            suffixes_g2: vec![1e-8; suffixes.len()],
            out_g2: vec![1e-8; out.len()],
            words,
            suffixes,
            forward: Gru::new(dim, hidden, rng),
            backward: Gru::new(dim, hidden, rng),
            out,
        }
    }

    fn run(&self, utterance: &[String], t: &mut Trace) {
        let (d, h, n) = (self.dim, self.hidden, utterance.len());
        t.ids.clear();
        t.ids.extend(utterance.iter().map(|w| ids(w)));
        t.inputs.resize(n, Vec::new());
        for (x, &(w, s)) in t.inputs.iter_mut().zip(&t.ids) {
            x.clear();
            x.extend(
                self.words[w * d..(w + 1) * d]
                    .iter()
                    .zip(&self.suffixes[s * d..(s + 1) * d])
                    .map(|(a, b)| a + b),
            );
        }
        t.fwd.resize(n, Step::default());
        t.bwd.resize(n, Step::default());
        let zero = vec![0.0f32; h];
        for i in 0..n {
            let (done, rest) = t.fwd.split_at_mut(i);
            let prev = done.last().map_or(&zero[..], |s| &s.out[..]);
            self.forward.step(&t.inputs[i], prev, &mut rest[0]);
        }
        for i in (0..n).rev() {
            let (rest, done) = t.bwd.split_at_mut(i + 1);
            let prev = done.first().map_or(&zero[..], |s| &s.out[..]);
            self.backward.step(&t.inputs[i], prev, &mut rest[i]);
        }
        // The gap after word i: what is before it and what comes after.
        t.probs.clear();
        let width = 2 * h + 1;
        for i in 0..n {
            let after = t.bwd.get(i + 1).map_or(&zero[..], |s| &s.out[..]);
            let mut logits = [0.0f32; 4];
            for (k, logit) in logits.iter_mut().enumerate() {
                let row = &self.out[k * width..(k + 1) * width];
                *logit = row[2 * h] + dot(&row[..h], &t.fwd[i].out) + dot(&row[h..2 * h], after);
            }
            let top = logits.iter().cloned().fold(f32::MIN, f32::max);
            let mut p = logits.map(|l| (l - top).exp());
            let sum: f32 = p.iter().sum();
            p.iter_mut().for_each(|v| *v /= sum);
            t.probs.push(p);
        }
    }
}

/// One step per weight, scaled by how much that weight has moved before.
/// (No branch on a zero gradient: it changes nothing, and without the
/// branch the loop runs as vector instructions.)
fn adagrad(w: &mut [f32], g2: &mut [f32], grad: &[f32], lr: f32) {
    for ((w, g2), g) in w.iter_mut().zip(g2.iter_mut()).zip(grad) {
        let g = g.clamp(-5.0, 5.0);
        *g2 += g * g;
        *w -= lr * g / g2.sqrt();
    }
}

/// One utterance: forward, loss, gradients, update. Returns the loss.
fn train_one(
    net: &mut Net,
    (words, marks): &Utterance,
    t: &mut Trace,
    lr: f32,
    scratch: &mut Scratch,
    open_end: bool,
) -> f32 {
    net.run(words, t);
    let (d, h, n) = (net.dim, net.hidden, words.len());
    let width = 2 * h + 1;
    scratch.reset(net);
    let zero = vec![0.0f32; h];
    let mut loss = 0.0;
    // Gradients at the outputs of both layers from the classifier.
    for i in 0..n {
        // The last word of text that was cut off: what follows is unknown.
        if open_end && i + 1 == n {
            continue;
        }
        let gold = marks[i] as usize;
        loss -= t.probs[i][gold].max(1e-9).ln();
        let after = t.bwd.get(i + 1).map_or(&zero[..], |s| &s.out[..]);
        for k in 0..4 {
            let g = t.probs[i][k] - if k == gold { 1.0 } else { 0.0 };
            let row = &net.out[k * width..(k + 1) * width];
            let out = &mut scratch.out[k * width..(k + 1) * width];
            for j in 0..h {
                out[j] += g * t.fwd[i].out[j];
                scratch.dfwd[i][j] += g * row[j];
                out[h + j] += g * after[j];
                if i + 1 < n {
                    scratch.dbwd[i + 1][j] += g * row[h + j];
                }
            }
            out[2 * h] += g;
        }
    }
    // Back through time, each layer in its own direction.
    let (mut dx, mut dprev) = (vec![0.0f32; d], vec![0.0f32; h]);
    for i in (0..n).rev() {
        net.forward.back(
            &t.fwd[i],
            &scratch.dfwd[i],
            &mut scratch.forward,
            &mut dx,
            &mut dprev,
        );
        for k in 0..d {
            scratch.dinput[i][k] += dx[k];
        }
        if i > 0 {
            for k in 0..h {
                scratch.dfwd[i - 1][k] += dprev[k];
            }
        }
    }
    for i in 0..n {
        net.backward.back(
            &t.bwd[i],
            &scratch.dbwd[i],
            &mut scratch.backward,
            &mut dx,
            &mut dprev,
        );
        for k in 0..d {
            scratch.dinput[i][k] += dx[k];
        }
        if i + 1 < n {
            for k in 0..h {
                scratch.dbwd[i + 1][k] += dprev[k];
            }
        }
    }
    adagrad(&mut net.out, &mut net.out_g2, &scratch.out, lr);
    adagrad(
        &mut net.forward.w,
        &mut net.forward.g2,
        &scratch.forward,
        lr,
    );
    adagrad(
        &mut net.backward.w,
        &mut net.backward.g2,
        &scratch.backward,
        lr,
    );
    for (i, &(w, s)) in t.ids.iter().enumerate() {
        adagrad(
            &mut net.words[w * d..(w + 1) * d],
            &mut net.words_g2[w * d..(w + 1) * d],
            &scratch.dinput[i],
            lr,
        );
        adagrad(
            &mut net.suffixes[s * d..(s + 1) * d],
            &mut net.suffixes_g2[s * d..(s + 1) * d],
            &scratch.dinput[i],
            lr,
        );
    }
    loss / n.max(1) as f32
}

#[derive(Default)]
struct Scratch {
    out: Vec<f32>,
    forward: Vec<f32>,
    backward: Vec<f32>,
    dfwd: Vec<Vec<f32>>,
    dbwd: Vec<Vec<f32>>,
    dinput: Vec<Vec<f32>>,
}

impl Scratch {
    fn reset(&mut self, net: &Net) {
        let clear = |v: &mut Vec<f32>, n: usize| {
            v.clear();
            v.resize(n, 0.0);
        };
        clear(&mut self.out, net.out.len());
        clear(&mut self.forward, net.forward.w.len());
        clear(&mut self.backward, net.backward.w.len());
        for (list, n) in [
            (&mut self.dfwd, net.hidden),
            (&mut self.dbwd, net.hidden),
            (&mut self.dinput, net.dim),
        ] {
            list.resize(121, Vec::new());
            for v in list.iter_mut() {
                clear(v, n);
            }
        }
    }
}

/// Marks from probabilities: a comma only when it is likely enough.
fn decode(probs: &[[f32; 4]], comma_at: f32) -> Vec<Mark> {
    let mut out: Vec<Mark> = probs
        .iter()
        .map(|p| {
            let end = p[2] + p[3];
            if end > p[0].max(p[1]) {
                if p[3] > p[2] {
                    Mark::Question
                } else {
                    Mark::Period
                }
            } else if p[1] >= comma_at && p[1] > end {
                Mark::Comma
            } else {
                Mark::None
            }
        })
        .collect();
    // An utterance ends a sentence.
    if let (Some(last), Some(p)) = (out.last_mut(), probs.last()) {
        *last = if p[3] > p[2] {
            Mark::Question
        } else {
            Mark::Period
        };
    }
    out
}

fn evaluate(net: &Net, test: &[Utterance], comma_at: f32) -> Stats {
    let mut t = Trace::default();
    let started = std::time::Instant::now();
    let predicted: Vec<Vec<Mark>> = test
        .iter()
        .map(|(words, _)| {
            net.run(words, &mut t);
            decode(&t.probs, comma_at)
        })
        .collect();
    let seconds = started.elapsed().as_secs_f64();
    let mut s = common::score(test, &predicted);
    s.seconds = seconds;
    s
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str, default: f64| -> f64 {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (epochs, hidden, dim) = (
        flag("--epochs", 1.0) as usize,
        flag("--hidden", 64.0) as usize,
        flag("--dim", 24.0) as usize,
    );
    let (lr, limit) = (flag("--lr", 0.05) as f32, flag("--limit", 0.0) as usize);
    VOCAB_BITS.set(flag("--vocab-bits", 15.0) as usize).unwrap();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut train: Vec<Utterance> = Vec::new();
    for source in args[0].split(',') {
        let (prefix, weight) = source.split_once(':').expect("prefix:weight");
        let weight: f64 = weight.parse().expect("weight");
        let text = std::fs::read_to_string(format!("{prefix}.train.txt")).expect("training text");
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let keep = (lines.len() as f64 * weight.min(1.0)) as usize;
        let mut all = common::utterances(&lines[..keep], &mut rng);
        if limit > 0 {
            all.truncate(limit);
        }
        eprintln!("{prefix}: {} utterances", all.len());
        train.extend(all);
    }
    let tests: Vec<(String, Vec<Utterance>)> = args[1]
        .split(',')
        .map(|path| (path.to_owned(), common::heldout(path)))
        .collect();
    let baseline = gtscribe_punct::english();
    let mut whole = Stats::default();
    for (_, test) in &tests {
        whole.add(&common::evaluate(&baseline, test));
    }
    whole.print("built-in model, all held-out sets");

    let mut net = Net::new(dim, hidden, &mut rng);
    let loaded = args
        .iter()
        .position(|a| a == "--load")
        .and_then(|i| args.get(i + 1));
    if let Some(path) = loaded {
        let bytes = std::fs::read(path).expect("saved weights");
        let mut floats = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        for part in [
            &mut net.words,
            &mut net.suffixes,
            &mut net.forward.w,
            &mut net.backward.w,
            &mut net.out,
        ] {
            for v in part.iter_mut() {
                *v = floats.next().expect("weights for this shape");
            }
        }
        assert!(floats.next().is_none(), "weights for another shape");
    }
    // `--finish`: no more training; write the model from the checkpoint
    // as it stands.
    let finish = args.iter().any(|a| a == "--finish");
    let epochs = if loaded.is_some() || finish {
        0
    } else {
        epochs
    };
    let (mut trace, mut scratch) = (Trace::default(), Scratch::default());
    let started = std::time::Instant::now();
    // `--checkpoint FILE`: the state of the training is written there every
    // 50,000 utterances, and a run that finds the file goes on from it.
    let checkpoint = args
        .iter()
        .position(|a| a == "--checkpoint")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let stop_after = flag("--stop-after", 0.0) as usize;
    let cut = flag("--cut", 0.0);
    let (mut resume_epoch, mut resume_done) = (0usize, 0usize);
    if let Some(bytes) = checkpoint
        .as_ref()
        .and_then(|path| std::fs::read(path).ok())
    {
        let number = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) as usize;
        (resume_epoch, resume_done) = (number(0), number(8));
        let mut floats = bytes[16..]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        for part in net.parts_mut() {
            for v in part.iter_mut() {
                *v = floats.next().expect("a checkpoint of this shape");
            }
        }
        assert!(floats.next().is_none(), "a checkpoint of another shape");
        eprintln!(
            "going on from pass {}, utterance {resume_done}",
            resume_epoch + 1
        );
    }
    let save_checkpoint = |net: &mut Net, epoch: usize, done: usize| {
        let Some(path) = &checkpoint else { return };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(epoch as u64).to_le_bytes());
        bytes.extend_from_slice(&(done as u64).to_le_bytes());
        for part in net.parts_mut() {
            for v in part.iter() {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let partial = format!("{path}.part");
        std::fs::write(&partial, bytes).expect("write the checkpoint");
        std::fs::rename(&partial, path).expect("put the checkpoint in place");
    };
    for epoch in 0..epochs {
        // A different order every pass (the same in a run that goes on
        // from a checkpoint).
        for i in (1..train.len()).rev() {
            train.swap(i, (rng.next() % (i as u64 + 1)) as usize);
        }
        if epoch < resume_epoch {
            continue;
        }
        let skip = if epoch == resume_epoch {
            resume_done
        } else {
            0
        };
        let rate = lr / (1.0 + epoch as f32);
        let (mut loss, mut count) = (0.0f64, 0u64);
        for (i, utterance) in train.iter().enumerate().skip(skip) {
            if (i + 1) % 50_000 == 0 {
                save_checkpoint(&mut net, epoch, i);
            }
            // `--stop-after N` ends the run there without a word, as an
            // interruption would (to try going on from the checkpoint).
            if stop_after > 0 && i >= stop_after {
                return;
            }
            // `--cut P`: that share of the utterances is cut off at a
            // random word, as the text of a partial result is, so that the
            // model also learns to judge a gap with only a few words after
            // it and no end in sight.
            let draw = fnv(epoch as u64 + 77, &i.to_string());
            let cut_here =
                cut > 0.0 && utterance.0.len() > 3 && (draw % 1000) as f64 / 1000.0 < cut;
            let shortened;
            let (example, open_end) = if cut_here {
                let keep = 2 + (draw >> 20) as usize % (utterance.0.len() - 2);
                shortened = (utterance.0[..keep].to_vec(), utterance.1[..keep].to_vec());
                (&shortened, true)
            } else {
                (utterance, false)
            };
            loss += f64::from(train_one(
                &mut net,
                example,
                &mut trace,
                rate,
                &mut scratch,
                open_end,
            ));
            count += 1;
            if (i + 1) % 100_000 == 0 {
                let dev: Stats = evaluate(&net, &tests[0].1[..tests[0].1.len().min(2000)], 0.5);
                eprintln!(
                    "epoch {} {:>8} utterances, loss {:.4}, {:.0} s; first set (2000): {}",
                    epoch + 1,
                    i + 1,
                    loss / count as f64,
                    started.elapsed().as_secs_f64(),
                    dev.summary()
                );
                (loss, count) = (0.0, 0);
            }
        }
        for comma_at in [0.35f32, 0.5, 0.65] {
            let mut whole = Stats::default();
            for (name, test) in &tests {
                let s = evaluate(&net, test, comma_at);
                if comma_at == 0.5 {
                    println!("  {name}: {}", s.summary());
                }
                whole.add(&s);
            }
            whole.print(&format!(
                "recurrent model after epoch {}, comma at {comma_at}, all held-out sets",
                epoch + 1
            ));
        }
        if let Some(path) = args
            .iter()
            .position(|a| a == "--save")
            .and_then(|i| args.get(i + 1))
        {
            let mut bytes = Vec::new();
            for part in [
                &net.words,
                &net.suffixes,
                &net.forward.w,
                &net.backward.w,
                &net.out,
            ] {
                for v in part.iter() {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
            std::fs::write(path, bytes).expect("save");
            eprintln!("saved {path}");
        }
        save_checkpoint(&mut net, epoch + 1, 0);
    }

    // The model as it would ship: every weight one byte. The comma
    // threshold is set on the sources' tuning text for the precision asked
    // for, then everything is scored on the held-out sets.
    let Some(path) = args
        .iter()
        .position(|a| a == "--model")
        .and_then(|i| args.get(i + 1))
    else {
        return;
    };
    let target = flag("--comma-precision", 0.75);
    let mut tune: Vec<Utterance> = Vec::new();
    for source in args[0].split(',') {
        let prefix = source.split_once(':').unwrap().0;
        let mut dev = common::heldout(&format!("{prefix}.dev.txt"));
        dev.truncate(3000);
        tune.extend(dev);
    }
    let build = |comma_at: f32| {
        gtscribe_punct::recurrent::quantize(&gtscribe_punct::recurrent::Floats {
            dim,
            hidden,
            vocab_bits: *VOCAB_BITS.get().unwrap() as u32,
            suffix_bits: SUFFIXES.trailing_zeros(),
            words: &net.words,
            suffixes: &net.suffixes,
            forward: &net.forward.w,
            backward: &net.backward.w,
            out: &net.out,
            comma_at,
        })
    };
    let mut chosen = 0.5f32;
    for step in 0..=12 {
        let comma_at = 0.2 + 0.05 * step as f32;
        let model = gtscribe_punct::Model::from_bytes(&build(comma_at)).expect("model");
        let (p, r, _) = common::evaluate(&model, &tune).prf(1);
        eprintln!(
            "comma at {comma_at:.2}: precision {:.1} %, recall {:.1} % on the tuning text",
            100.0 * p,
            100.0 * r
        );
        chosen = comma_at;
        if p >= target {
            break;
        }
    }
    let bytes = build(chosen);
    let model = gtscribe_punct::Model::from_bytes(&bytes).expect("model");
    let mut whole = Stats::default();
    for (name, test) in &tests {
        let s = common::evaluate(&model, test);
        println!("  {name}: {}", s.summary());
        whole.add(&s);
    }
    whole.print(&format!(
        "recurrent model as shipped ({} bytes, comma at {chosen:.2}), all held-out sets",
        bytes.len()
    ));
    std::fs::write(path, bytes).expect("write the model");
}
