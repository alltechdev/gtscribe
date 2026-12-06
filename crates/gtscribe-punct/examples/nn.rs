//! Experiment: a small bidirectional recurrent model for punctuation,
//! trained here and scored on the same held-out utterances as the built-in
//! model.
//!
//!   cargo run --release -p gtscribe-punct --example nn -- \
//!       corpus/sgd:1,corpus/taskmaster:1 corpus/sgd.test.txt,corpus/topical.test.txt \
//!       [--epochs N] [--hidden N] [--dim N] [--vocab-bits N] [--lr X] [--limit N]
//!       [--cut P] [--threads N] [--checkpoint FILE] [--checkpoint-every N] [--finish] [--save FILE] [--load FILE] [--model FILE]
//!       [--comma-precision X] [--two-rows]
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

/// `--two-rows`: every word's vector is the sum of two rows of the word
/// table.
static TWO_ROWS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn two_rows() -> bool {
    *TWO_ROWS.get().unwrap_or(&false)
}

/// `--pauses`: half of the utterances are trained with a pause after every
/// word, drawn by what follows the word (the lengths measured in long
/// dictation recognized live), so that the model learns what a pause says
/// where.
static PAUSES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
const PAUSE_BINS: usize = gtscribe_punct::recurrent::PAUSE_BINS;

/// How many of 35,000 words in 299 long LibriSpeech recordings had a pause
/// of each class (under 0.15 s, to 0.3, 0.5, 0.75, 1, 1.5, longer) by what
/// the reference has after them: nothing, a comma, a sentence end.
const PAUSE_COUNTS: [[u32; 7]; 3] = [
    [27713, 1372, 714, 399, 192, 130, 96],
    [1158, 234, 575, 398, 147, 93, 71],
    [87, 29, 205, 368, 341, 368, 188],
];

/// `--hesitation K`: pauses of 0.75 s and more that end no sentence are
/// drawn K times as often as readers of books make them. Someone who
/// dictates stops to think in the middle of a sentence, and a speaker
/// stops for effect; a reader does neither.
static HESITATION: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// Pause classes for an utterance, drawn from `seed`; the last word's
/// pause is not known when the text is punctuated.
fn draw_bins(marks: &[Mark], seed: u64, bins: &mut Vec<u8>) {
    let more = *HESITATION.get().unwrap_or(&1);
    bins.clear();
    let mut rng = Rng(seed | 1);
    rng.next();
    rng.next();
    for (i, mark) in marks.iter().enumerate() {
        if i + 1 == marks.len() {
            bins.push(0);
            break;
        }
        let class = (*mark as usize).min(2);
        let mut row = PAUSE_COUNTS[class];
        if class < 2 {
            row[4..].iter_mut().for_each(|count| *count *= more);
        }
        let mut at = rng.next() % u64::from(row.iter().sum::<u32>());
        let mut bin = 1u8;
        for count in row {
            if at < u64::from(count) {
                break;
            }
            at -= u64::from(count);
            bin += 1;
        }
        bins.push(bin);
    }
}

/// Rows for a word: in the word table, in the suffix table, and the second
/// row in the word table when there are two.
fn ids(word: &str) -> (usize, usize, Option<usize>) {
    let word = &*gtscribe_punct::recurrent::spelled(word);
    let suffix = match word.char_indices().rev().nth(2) {
        Some((at, _)) => &word[at..],
        None => word,
    };
    (
        fnv(1, word) as usize % vocab(),
        fnv(2, suffix) as usize % SUFFIXES,
        two_rows().then(|| fnv(3, word) as usize % vocab()),
    )
}

/// One recurrent layer (GRU) and the parameters' running squared gradients.
/// The weights lie as the computation wants them: for each input the
/// `3 * hidden` weights it has into the update, reset and candidate rows,
/// then the same for each state unit, then the biases. A step and its
/// gradient are then sums and products over vectors of `3 * hidden`.
#[derive(Clone)]
struct Gru {
    d: usize,
    h: usize,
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

/// `out += scale * v`.
fn add_scaled(out: &mut [f32], v: &[f32], scale: f32) {
    for (o, v) in out.iter_mut().zip(v) {
        *o += scale * v;
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

impl Gru {
    fn new(d: usize, h: usize, rng: &mut Rng) -> Self {
        let n = 3 * h * (d + h + 1);
        let scale = (1.0 / (d + h) as f32).sqrt();
        let mut w: Vec<f32> = (0..n)
            .map(|_| ((rng.next() % 2001) as f32 / 1000.0 - 1.0) * scale)
            .collect();
        // Biases start at nothing.
        w[3 * h * (d + h)..].iter_mut().for_each(|v| *v = 0.0);
        Gru {
            d,
            h,
            w,
            g2: vec![1e-8; n],
        }
    }

    /// The weights as the library's file has them: `3 * hidden` rows of
    /// input weights, state weights and a bias.
    fn rows(&self) -> Vec<f32> {
        let (d, h) = (self.d, self.h);
        let mut rows = Vec::with_capacity(self.w.len());
        for r in 0..3 * h {
            rows.extend((0..d + h).map(|k| self.w[k * 3 * h + r]));
            rows.push(self.w[(d + h) * 3 * h + r]);
        }
        rows
    }

    fn step(&self, x: &[f32], prev: &[f32], s: &mut Step, sums: &mut [Vec<f32>; 2]) {
        let (d, h) = (self.d, self.h);
        let rows = 3 * h;
        s.x.clear();
        s.x.extend_from_slice(x);
        s.prev.clear();
        s.prev.extend_from_slice(prev);
        for v in [&mut s.z, &mut s.r, &mut s.n, &mut s.a, &mut s.out] {
            v.resize(h, 0.0);
        }
        let [from_input, from_state] = sums;
        from_input.clear();
        from_input.extend_from_slice(&self.w[(d + h) * rows..]);
        from_state.clear();
        from_state.resize(rows, 0.0);
        for (k, &v) in x.iter().enumerate() {
            add_scaled(from_input, &self.w[k * rows..(k + 1) * rows], v);
        }
        for (k, &v) in prev.iter().enumerate() {
            add_scaled(from_state, &self.w[(d + k) * rows..(d + k + 1) * rows], v);
        }
        for i in 0..h {
            s.z[i] = sigmoid(from_input[i] + from_state[i]);
            s.r[i] = sigmoid(from_input[h + i] + from_state[h + i]);
            s.a[i] = from_state[2 * h + i];
            s.n[i] = (from_input[2 * h + i] + s.r[i] * s.a[i]).tanh();
            s.out[i] = (1.0 - s.z[i]) * s.n[i] + s.z[i] * prev[i];
        }
    }

    /// Gradient of one step: `dout` is the gradient at its output. Adds to
    /// `grad`, and writes the gradients at the input and the earlier state.
    fn back(
        &self,
        s: &Step,
        dout: &[f32],
        grad: &mut [f32],
        dx: &mut [f32],
        dprev: &mut [f32],
        sums: &mut [Vec<f32>; 2],
    ) {
        let (d, h) = (self.d, self.h);
        let rows = 3 * h;
        // At the sums that went into the three kinds of row: through the
        // input weights, and through the state weights (where the
        // candidate's share is scaled by the reset gate).
        let [at_input, at_state] = sums;
        at_input.clear();
        at_input.resize(rows, 0.0);
        at_state.clear();
        at_state.resize(rows, 0.0);
        for i in 0..h {
            let dn = dout[i] * (1.0 - s.z[i]) * (1.0 - s.n[i] * s.n[i]);
            let dz = dout[i] * (s.prev[i] - s.n[i]) * s.z[i] * (1.0 - s.z[i]);
            let dr = dn * s.a[i] * s.r[i] * (1.0 - s.r[i]);
            (at_input[i], at_input[h + i], at_input[2 * h + i]) = (dz, dr, dn);
            (at_state[i], at_state[h + i], at_state[2 * h + i]) = (dz, dr, dn * s.r[i]);
            dprev[i] = dout[i] * s.z[i];
        }
        for k in 0..d {
            let column = k * rows..(k + 1) * rows;
            dx[k] = dot(&self.w[column.clone()], at_input);
            add_scaled(&mut grad[column], at_input, s.x[k]);
        }
        for k in 0..h {
            let column = (d + k) * rows..(d + k + 1) * rows;
            dprev[k] += dot(&self.w[column.clone()], at_state);
            add_scaled(&mut grad[column], at_state, s.prev[k]);
        }
        add_scaled(&mut grad[(d + h) * rows..], at_input, 1.0);
    }
}

#[derive(Clone)]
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
    /// `PAUSE_BINS` rows of `dim`, added to a word's vector by the pause
    /// after it (row 0, for a pause not known, is never used).
    pauses: Vec<f32>,
    pauses_g2: Vec<f32>,
}

/// What one pass over an utterance leaves behind for the gradient.
#[derive(Default)]
struct Trace {
    ids: Vec<(usize, usize, Option<usize>)>,
    /// The class of the pause after each word; empty: none known.
    bins: Vec<u8>,
    inputs: Vec<Vec<f32>>,
    fwd: Vec<Step>,
    bwd: Vec<Step>,
    probs: Vec<[f32; 4]>,
    sums: [Vec<f32>; 2],
}

/// The parts of a net next to the same parts of another.
fn net_parts<'a>(
    net: &'a mut Net,
    other: &'a mut Net,
) -> Vec<(&'a mut Vec<f32>, &'a mut Vec<f32>)> {
    net.parts_mut().into_iter().zip(other.parts_mut()).collect()
}

impl Net {
    /// A net of nothing, where none is needed.
    fn empty() -> Net {
        let layer = || Gru {
            d: 0,
            h: 0,
            w: Vec::new(),
            g2: Vec::new(),
        };
        Net {
            dim: 0,
            hidden: 0,
            words: Vec::new(),
            words_g2: Vec::new(),
            suffixes: Vec::new(),
            suffixes_g2: Vec::new(),
            forward: layer(),
            backward: layer(),
            out: Vec::new(),
            out_g2: Vec::new(),
            pauses: Vec::new(),
            pauses_g2: Vec::new(),
        }
    }

    /// Every weight and every running squared gradient, for checkpoints.
    fn parts_mut(&mut self) -> [&mut Vec<f32>; 12] {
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
            &mut self.pauses,
            &mut self.pauses_g2,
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
            pauses: vec![0.0; PAUSE_BINS * dim],
            pauses_g2: vec![1e-8; PAUSE_BINS * dim],
        }
    }

    fn run(&self, utterance: &[String], t: &mut Trace) {
        let (d, h, n) = (self.dim, self.hidden, utterance.len());
        t.ids.clear();
        t.ids.extend(utterance.iter().map(|w| ids(w)));
        t.inputs.resize(n, Vec::new());
        for (x, &(w, s, second)) in t.inputs.iter_mut().zip(&t.ids) {
            x.clear();
            x.extend(
                self.words[w * d..(w + 1) * d]
                    .iter()
                    .zip(&self.suffixes[s * d..(s + 1) * d])
                    .map(|(a, b)| a + b),
            );
            if let Some(w) = second {
                for (x, v) in x.iter_mut().zip(&self.words[w * d..(w + 1) * d]) {
                    *x += v;
                }
            }
        }
        for (x, &bin) in t.inputs.iter_mut().zip(&t.bins) {
            if bin > 0 {
                let row = usize::from(bin) * d;
                for (x, v) in x.iter_mut().zip(&self.pauses[row..row + d]) {
                    *x += v;
                }
            }
        }
        t.fwd.resize(n, Step::default());
        t.bwd.resize(n, Step::default());
        let zero = vec![0.0f32; h];
        for i in 0..n {
            let (done, rest) = t.fwd.split_at_mut(i);
            let prev = done.last().map_or(&zero[..], |s| &s.out[..]);
            self.forward
                .step(&t.inputs[i], prev, &mut rest[0], &mut t.sums);
        }
        for i in (0..n).rev() {
            let (rest, done) = t.bwd.split_at_mut(i + 1);
            let prev = done.first().map_or(&zero[..], |s| &s.out[..]);
            self.backward
                .step(&t.inputs[i], prev, &mut rest[i], &mut t.sums);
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
    utterance: &Utterance,
    t: &mut Trace,
    lr: f32,
    scratch: &mut Scratch,
    open_end: bool,
) -> f32 {
    let loss = gradients(net, utterance, t, scratch, open_end);
    let d = net.dim;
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
    for (i, &(w, s, second)) in t.ids.iter().enumerate() {
        for w in [Some(w), second].into_iter().flatten() {
            adagrad(
                &mut net.words[w * d..(w + 1) * d],
                &mut net.words_g2[w * d..(w + 1) * d],
                &scratch.dinput[i],
                lr,
            );
        }
        adagrad(
            &mut net.suffixes[s * d..(s + 1) * d],
            &mut net.suffixes_g2[s * d..(s + 1) * d],
            &scratch.dinput[i],
            lr,
        );
        if let Some(&bin @ 1..) = t.bins.get(i) {
            let row = usize::from(bin) * d;
            adagrad(
                &mut net.pauses[row..row + d],
                &mut net.pauses_g2[row..row + d],
                &scratch.dinput[i],
                lr,
            );
        }
    }
    loss / utterance.0.len().max(1) as f32
}

/// The loss of one utterance (summed over its gaps) and, in `scratch`, its
/// gradient at every weight; `dinput[i]` is the gradient at the vector of
/// word i, which is that of its word row and of its suffix row.
fn gradients(
    net: &mut Net,
    (words, marks): &Utterance,
    t: &mut Trace,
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
            &mut t.sums,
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
            &mut t.sums,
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
    loss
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
    evaluate_with(net, test, comma_at, false)
}

/// `timed`: with a pause drawn after every word, as in training.
fn evaluate_with(net: &Net, test: &[Utterance], comma_at: f32, timed: bool) -> Stats {
    let mut t = Trace::default();
    let started = std::time::Instant::now();
    let predicted: Vec<Vec<Mark>> = test
        .iter()
        .enumerate()
        .map(|(i, (words, marks))| {
            t.bins.clear();
            if timed {
                draw_bins(marks, 0x51ed_270b + i as u64 * 7919, &mut t.bins);
            }
            net.run(words, &mut t);
            decode(&t.probs, comma_at)
        })
        .collect();
    let seconds = started.elapsed().as_secs_f64();
    let mut s = common::score(test, &predicted);
    s.seconds = seconds;
    s
}

/// `--check`: the gradients against differences of the loss, on a small
/// net. Prints the largest disagreement and fails if it is not small.
fn check_gradients() {
    VOCAB_BITS.set(4).unwrap();
    TWO_ROWS
        .set(std::env::args().any(|a| a == "--two-rows"))
        .unwrap();
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut net = Net::new(5, 6, &mut rng);
    // Larger weights than a fresh net has, so that every path matters.
    for part in [&mut net.words, &mut net.suffixes, &mut net.out] {
        part.iter_mut().for_each(|v| *v *= 6.0);
    }
    let words: Vec<String> = "so what do you think of it then"
        .split(' ')
        .map(str::to_owned)
        .collect();
    let marks = vec![
        Mark::Comma,
        Mark::None,
        Mark::None,
        Mark::None,
        Mark::None,
        Mark::Question,
        Mark::None,
        Mark::Period,
    ];
    let utterance: Utterance = (words, marks);
    let (mut trace, mut scratch) = (Trace::default(), Scratch::default());
    let mut worst = 0.0f64;
    for open_end in [false, true] {
        gradients(&mut net, &utterance, &mut trace, &mut scratch, open_end);
        let d = net.dim;
        // The gradient at each weight, as the trainer would apply it.
        let mut analytic: Vec<Vec<f32>> = vec![
            vec![0.0; net.words.len()],
            vec![0.0; net.suffixes.len()],
            scratch.forward.clone(),
            scratch.backward.clone(),
            scratch.out.clone(),
        ];
        for (i, &(w, s, second)) in trace.ids.iter().enumerate() {
            for k in 0..d {
                analytic[0][w * d + k] += scratch.dinput[i][k];
                analytic[1][s * d + k] += scratch.dinput[i][k];
                if let Some(w) = second {
                    analytic[0][w * d + k] += scratch.dinput[i][k];
                }
            }
        }
        for part in 0..5 {
            let len = analytic[part].len();
            for at in (0..len).step_by((len / 60).max(1)) {
                let mut loss_at = |delta: f32, net: &mut Net| -> f64 {
                    let weights = [
                        &mut net.words,
                        &mut net.suffixes,
                        &mut net.forward.w,
                        &mut net.backward.w,
                        &mut net.out,
                    ];
                    weights.into_iter().nth(part).unwrap()[at] += delta;
                    let mut scratch = Scratch::default();
                    f64::from(gradients(
                        net,
                        &utterance,
                        &mut trace,
                        &mut scratch,
                        open_end,
                    ))
                };
                let step = 5e-3f32;
                let up = loss_at(step, &mut net);
                let down = loss_at(-2.0 * step, &mut net);
                loss_at(step, &mut net);
                let numeric = (up - down) / f64::from(2.0 * step);
                let differs = (numeric - f64::from(analytic[part][at])).abs()
                    / (numeric.abs() + f64::from(analytic[part][at].abs()) + 1e-2);
                worst = worst.max(differs);
            }
        }
    }
    println!("largest relative disagreement between gradient and loss difference: {worst:.4}");
    assert!(worst < 0.03, "the gradients are wrong");
    // And the model the library reads from these weights answers as this
    // code does, up to what one byte per weight costs.
    let bytes = gtscribe_punct::recurrent::quantize(&gtscribe_punct::recurrent::Floats {
        dim: net.dim,
        hidden: net.hidden,
        vocab_bits: 4,
        suffix_bits: SUFFIXES.trailing_zeros(),
        words: &net.words,
        suffixes: &net.suffixes,
        forward: &net.forward.rows(),
        backward: &net.backward.rows(),
        out: &net.out,
        comma_at: 0.5,
        two_rows: two_rows(),
        pauses: None,
    });
    let shipped = gtscribe_punct::recurrent::Recurrent::from_bytes(&bytes).expect("model");
    let refs: Vec<&str> = utterance.0.iter().map(String::as_str).collect();
    net.run(&utterance.0, &mut trace);
    let apart = shipped
        .probabilities(&refs, 0)
        .iter()
        .zip(&trace.probs)
        .flat_map(|(a, b)| a.iter().zip(b).map(|(x, y)| (x - y).abs()))
        .fold(0.0f32, f32::max);
    println!("largest difference between the trainer's probabilities and the written model's: {apart:.4}");
    assert!(apart < 0.05, "the written model is not this model");
}

fn main() {
    if std::env::args().any(|a| a == "--check") {
        return check_gradients();
    }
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
    TWO_ROWS
        .set(args.iter().any(|a| a == "--two-rows"))
        .unwrap();
    PAUSES.set(args.iter().any(|a| a == "--pauses")).unwrap();
    HESITATION
        .set((flag("--hesitation", 1.0) as u32).max(1))
        .unwrap();
    let with_pauses = *PAUSES.get().unwrap();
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
    // 50,000 utterances (`--checkpoint-every`), and a run that finds the
    // file goes on from it.
    let checkpoint = args
        .iter()
        .position(|a| a == "--checkpoint")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let stop_after = flag("--stop-after", 0.0) as usize;
    let cut = flag("--cut", 0.0);
    // How often the checkpoint is written, in utterances.
    let every = (flag("--checkpoint-every", 50_000.0) as usize).max(1);
    let threads = (flag("--threads", 1.0) as usize).max(1);
    let mut workers: Vec<(Trace, Scratch)> = (0..threads)
        .map(|_| (Trace::default(), Scratch::default()))
        .collect();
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
        // A checkpoint from before there were pause vectors ends ten
        // parts in: the vectors then start at zero.
        'parts: for (k, part) in net.parts_mut().into_iter().enumerate() {
            for v in part.iter_mut() {
                match floats.next() {
                    Some(f) => *v = f,
                    None if k >= 10 => break 'parts,
                    None => panic!("a checkpoint of another shape"),
                }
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
        let mut base = if threads > 1 {
            net.clone()
        } else {
            Net::empty()
        };
        // One utterance of the pass: `--cut P` cuts that share of them off
        // at a random word, as the text of a partial result is, so that the
        // model also learns to judge a gap with only a few words after it
        // and no end in sight.
        let learn = |net: &mut Net, i: usize, trace: &mut Trace, scratch: &mut Scratch| -> f32 {
            let utterance = &train[i];
            let draw = fnv(epoch as u64 + 77, &i.to_string());
            let cut_here =
                cut > 0.0 && utterance.0.len() > 3 && (draw % 1000) as f64 / 1000.0 < cut;
            let timed = with_pauses && (draw >> 40) % 2 == 0;
            trace.bins.clear();
            if cut_here {
                let keep = 2 + (draw >> 20) as usize % (utterance.0.len() - 2);
                let shortened = (utterance.0[..keep].to_vec(), utterance.1[..keep].to_vec());
                if timed {
                    draw_bins(&shortened.1, draw, &mut trace.bins);
                }
                train_one(net, &shortened, trace, rate, scratch, true)
            } else {
                if timed {
                    draw_bins(&utterance.1, draw, &mut trace.bins);
                }
                train_one(net, utterance, trace, rate, scratch, false)
            }
        };
        // With `--threads N` the utterances are taken a few hundred at a
        // time: every thread trains its own copy on its share of them, and
        // what each copy changed is then added up. The result depends on N
        // but not on timing, so a run still goes on from a checkpoint to
        // the same weights.
        let block = if threads > 1 { 128 * threads } else { 1000 };
        let mut i = skip;
        let mut next_save = (skip / every + 1) * every;
        while i < train.len() {
            if i >= next_save {
                save_checkpoint(&mut net, epoch, i);
                next_save = (i / every + 1) * every;
            }
            // `--stop-after N` ends the run there without a word, as an
            // interruption would (to try going on from the checkpoint).
            if stop_after > 0 && i >= stop_after {
                return;
            }
            let end = (i + block).min(train.len());
            if threads > 1 {
                let mut copies: Vec<Net> = (0..threads).map(|_| net.clone()).collect();
                let losses: Vec<f64> = std::thread::scope(|scope| {
                    let handles: Vec<_> = copies
                        .iter_mut()
                        .zip(workers.iter_mut())
                        .enumerate()
                        .map(|(t, (copy, (trace, scratch)))| {
                            let learn = &learn;
                            scope.spawn(move || {
                                (i..end)
                                    .filter(|j| j % threads == t)
                                    .map(|j| f64::from(learn(copy, j, trace, scratch)))
                                    .sum::<f64>()
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| h.join().expect("a training thread"))
                        .collect()
                });
                loss += losses.iter().sum::<f64>();
                // Add up what the copies changed.
                for copy in &mut copies {
                    let changed = copy.parts_mut();
                    for (part, changed) in net_parts(&mut net, &mut base).into_iter().zip(changed) {
                        let (whole, before) = part;
                        for ((w, b), c) in whole.iter_mut().zip(before.iter()).zip(changed.iter()) {
                            *w += c - b;
                        }
                    }
                }
                base = net.clone();
            } else {
                for j in i..end {
                    loss += f64::from(learn(&mut net, j, &mut trace, &mut scratch));
                }
            }
            count += (end - i) as u64;
            if end / 100_000 != i / 100_000 {
                let dev: Stats = evaluate(&net, &tests[0].1[..tests[0].1.len().min(2000)], 0.5);
                eprintln!(
                    "epoch {} {:>8} utterances, loss {:.4}, {:.0} s; first set (2000): {}",
                    epoch + 1,
                    end,
                    loss / count as f64,
                    started.elapsed().as_secs_f64(),
                    dev.summary()
                );
                (loss, count) = (0.0, 0);
            }
            i = end;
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
        if with_pauses {
            let mut whole = Stats::default();
            for (_, test) in &tests {
                whole.add(&evaluate_with(&net, test, 0.5, true));
            }
            whole.print("the same at 0.5 with a pause drawn after every word");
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
    let (forward_rows, backward_rows) = (net.forward.rows(), net.backward.rows());
    let build = |comma_at: f32| {
        gtscribe_punct::recurrent::quantize(&gtscribe_punct::recurrent::Floats {
            dim,
            hidden,
            vocab_bits: *VOCAB_BITS.get().unwrap() as u32,
            suffix_bits: SUFFIXES.trailing_zeros(),
            words: &net.words,
            suffixes: &net.suffixes,
            forward: &forward_rows,
            backward: &backward_rows,
            out: &net.out,
            comma_at,
            two_rows: two_rows(),
            pauses: with_pauses.then_some(&net.pauses[..]),
        })
    };
    // The lowest of thirteen thresholds that reaches the precision asked
    // for, found by halving: precision rises with the threshold.
    let (mut low, mut high) = (0usize, 12usize);
    while low < high {
        let step = (low + high) / 2;
        let comma_at = 0.2 + 0.05 * step as f32;
        let model = gtscribe_punct::Model::from_bytes(&build(comma_at)).expect("model");
        let (p, r, _) = common::evaluate(&model, &tune).prf(1);
        eprintln!(
            "comma at {comma_at:.2}: precision {:.1} %, recall {:.1} % on the tuning text",
            100.0 * p,
            100.0 * r
        );
        if p >= target {
            high = step;
        } else {
            low = step + 1;
        }
    }
    let chosen = 0.2 + 0.05 * low as f32;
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
