//! A small bidirectional recurrent model: for the gap after each word, the
//! state of a layer that has read the words up to it and of one that has
//! read the words after it, backwards, decide between nothing, a comma, a
//! full stop and a question mark. Words enter as the sum of two learned
//! vectors, one for the word and one for its last three letters, both
//! found by hashing, so there is no word list.
//!
//! Weights are stored as one signed byte each with one scale per matrix.

use crate::{Mark, Options};

const MAGIC: &[u8; 8] = b"GTSPUNR1";
/// As `MAGIC`, with every word's vector the sum of two rows of the word
/// table, found by two hashes: words that share one row still differ in
/// the other, at no cost in size.
const MAGIC_TWO_ROWS: &[u8; 8] = b"GTSPUNR2";
/// As `MAGIC`, with a table of vectors for the pause after a word: the
/// model has learnt what a pause of each length says where, instead of
/// having the same amount added for it everywhere.
const MAGIC_PAUSES: &[u8; 8] = b"GTSPUNR3";
const HEAD: usize = 8 + 4 * 4 + 4 + 5 * 4;
/// Classes of pause a model with pause vectors knows: 0 for a word whose
/// pause is not known, then seven lengths ([`pause_bin`]).
pub const PAUSE_BINS: usize = 8;

/// The class of a pause of this many seconds after a word that was timed.
pub fn pause_bin(seconds: f32) -> u8 {
    const UP_TO: [f32; 6] = [0.15, 0.3, 0.5, 0.75, 1.0, 1.5];
    1 + UP_TO.iter().filter(|&&limit| seconds >= limit).count() as u8
}

/// Words before the first one asked for that are read to bring the
/// forward layer's state close to what the whole text would give.
const LEAD_IN: usize = 64;

/// How many words before and after a measured pause the lack of a pause
/// counts against a sentence end.
const PAUSE_REACH: usize = 24;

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

/// The second row of the word table for a word, in models that use two.
pub fn second_row(word: &str, vocab_bits: u32) -> usize {
    (fnv(3, &spelled(word)) & ((1 << vocab_bits) - 1)) as usize
}

/// A word as the tables know it: spellings that differ only in what
/// writers and the recognizer leave out at will are one word. Arabic alef
/// with or without its hamza, the final "ة" and "ى" written as "ه" and
/// "ي" (the recognizer's Egyptian spelling), and the Hindi nukta ("ज़"
/// or "ज").
pub fn spelled(word: &str) -> std::borrow::Cow<'_, str> {
    let folds = |c: char| {
        matches!(
            c,
            '\u{622}' | '\u{623}' | '\u{625}' | '\u{671}' | '\u{629}' | '\u{649}' | '\u{93c}'
        )
    };
    if !word.contains(folds) {
        return std::borrow::Cow::Borrowed(word);
    }
    word.chars()
        .filter_map(|c| match c {
            '\u{622}' | '\u{623}' | '\u{625}' | '\u{671}' => Some('\u{627}'),
            '\u{629}' => Some('\u{647}'),
            '\u{649}' => Some('\u{64a}'),
            '\u{93c}' => None,
            other => Some(other),
        })
        .collect::<String>()
        .into()
}

/// Rows of the word and suffix tables for a word.
pub fn ids(word: &str, vocab_bits: u32, suffix_bits: u32) -> (usize, usize) {
    let word = &*spelled(word);
    let suffix = match word.char_indices().rev().nth(2) {
        Some((at, _)) => &word[at..],
        None => word,
    };
    (
        (fnv(1, word) & ((1 << vocab_bits) - 1)) as usize,
        (fnv(2, suffix) & ((1 << suffix_bits) - 1)) as usize,
    )
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// The model as floating-point numbers, as a trainer has it. A recurrent
/// layer is three blocks of `hidden` rows (update, reset, candidate), each
/// row the weights for the input, for the state, and a bias.
pub struct Floats<'a> {
    pub dim: usize,
    pub hidden: usize,
    pub vocab_bits: u32,
    pub suffix_bits: u32,
    pub words: &'a [f32],
    pub suffixes: &'a [f32],
    pub forward: &'a [f32],
    pub backward: &'a [f32],
    /// Four rows (none, comma, full stop, question mark) of
    /// `2 * hidden + 1`.
    pub out: &'a [f32],
    /// A comma needs at least this probability.
    pub comma_at: f32,
    /// Every word's vector is the sum of two rows of `words`.
    pub two_rows: bool,
    /// [`PAUSE_BINS`] vectors of `dim`, added to a word's vector by the
    /// pause after it (not together with `two_rows`).
    pub pauses: Option<&'a [f32]>,
}

/// Write a model file: every matrix as bytes with its own scale.
pub fn quantize(f: &Floats) -> Vec<u8> {
    let layer = 3 * f.hidden * (f.dim + f.hidden + 1);
    assert_eq!(f.words.len(), f.dim << f.vocab_bits);
    assert_eq!(f.suffixes.len(), f.dim << f.suffix_bits);
    assert!(f.forward.len() == layer && f.backward.len() == layer);
    assert_eq!(f.out.len(), 4 * (2 * f.hidden + 1));
    assert!(!(f.two_rows && f.pauses.is_some()));
    let mut out = if let Some(pauses) = f.pauses {
        assert_eq!(pauses.len(), PAUSE_BINS * f.dim);
        MAGIC_PAUSES.to_vec()
    } else if f.two_rows {
        MAGIC_TWO_ROWS.to_vec()
    } else {
        MAGIC.to_vec()
    };
    for n in [f.dim as u32, f.hidden as u32, f.vocab_bits, f.suffix_bits] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.extend_from_slice(&f.comma_at.to_le_bytes());
    let mut parts = vec![f.words, f.suffixes, f.forward, f.backward, f.out];
    parts.extend(f.pauses);
    let mut body = Vec::new();
    for part in parts {
        // A few extreme weights are cut off rather than costing every
        // other weight its precision.
        let mut mags: Vec<f32> = part.iter().map(|w| w.abs()).collect();
        mags.sort_by(|a, b| a.total_cmp(b));
        let clip = mags[(mags.len() * 9999 / 10_000).min(mags.len() - 1)].max(1e-6);
        let unit = clip / 127.0;
        out.extend_from_slice(&unit.to_le_bytes());
        body.extend(
            part.iter()
                .map(|w| ((w / unit).round().clamp(-127.0, 127.0) as i8) as u8),
        );
    }
    out.extend(body);
    out
}

/// One recurrent layer, laid out for speed: the weights of one input (or
/// one state unit) for all `3 * hidden` rows lie together, so a step is a
/// few dozen scaled vector additions. The weights stay bytes: a step reads
/// every one of them, and as bytes a layer fits in a small processor cache
/// where four times the size as floating-point numbers does not.
struct Layer {
    /// `dim` blocks of `3 * hidden`.
    from_input: Vec<i8>,
    /// `hidden` blocks of `3 * hidden`.
    from_state: Vec<i8>,
    bias: Vec<f32>,
    /// What one step of a byte is worth.
    unit: f32,
}

/// Working memory of a step.
struct Sums {
    input: Vec<f32>,
    state: Vec<f32>,
}

impl Layer {
    /// From the file's layout: `3 * hidden` rows of `dim + hidden + 1`.
    fn new(rows: &[i8], unit: f32, d: usize, h: usize) -> Layer {
        let width = d + h + 1;
        let mut layer = Layer {
            from_input: vec![0; d * 3 * h],
            from_state: vec![0; h * 3 * h],
            bias: vec![0.0; 3 * h],
            unit,
        };
        for (r, row) in rows.chunks_exact(width).enumerate() {
            for (k, w) in row[..d].iter().enumerate() {
                layer.from_input[k * 3 * h + r] = *w;
            }
            for (k, w) in row[d..d + h].iter().enumerate() {
                layer.from_state[k * 3 * h + r] = *w;
            }
            layer.bias[r] = f32::from(row[d + h]) * unit;
        }
        layer
    }

    fn step(&self, h: usize, x: &[f32], prev: &[f32], sums: &mut Sums, out: &mut [f32]) {
        let rows = 3 * h;
        sums.input.copy_from_slice(&self.bias);
        for (&v, column) in x.iter().zip(self.from_input.chunks_exact(rows)) {
            let v = v * self.unit;
            for (sum, &w) in sums.input.iter_mut().zip(column) {
                *sum += f32::from(w) * v;
            }
        }
        sums.state.iter_mut().for_each(|v| *v = 0.0);
        for (&v, column) in prev.iter().zip(self.from_state.chunks_exact(rows)) {
            let v = v * self.unit;
            for (sum, &w) in sums.state.iter_mut().zip(column) {
                *sum += f32::from(w) * v;
            }
        }
        for i in 0..h {
            let z = sigmoid(sums.input[i] + sums.state[i]);
            let r = sigmoid(sums.input[h + i] + sums.state[h + i]);
            let n = (sums.input[2 * h + i] + r * sums.state[2 * h + i]).tanh();
            out[i] = (1.0 - z) * n + z * prev[i];
        }
    }
}

pub struct Recurrent {
    dim: usize,
    hidden: usize,
    vocab_bits: u32,
    suffix_bits: u32,
    two_rows: bool,
    comma_at: f32,
    words: Vec<i8>,
    words_unit: f32,
    suffixes: Vec<i8>,
    suffixes_unit: f32,
    forward: Layer,
    backward: Layer,
    out: Vec<f32>,
    /// [`PAUSE_BINS`] vectors of `dim`, if the model has them.
    pauses: Option<Vec<f32>>,
}

impl Recurrent {
    pub fn is(data: &[u8]) -> bool {
        data.len() >= 8
            && (&data[..8] == MAGIC || &data[..8] == MAGIC_TWO_ROWS || &data[..8] == MAGIC_PAUSES)
    }

    /// Whether the model reads the pauses itself.
    pub fn knows_pauses(&self) -> bool {
        self.pauses.is_some()
    }

    pub fn from_bytes(data: &[u8]) -> Result<Recurrent, &'static str> {
        const BAD: &str = "punctuation model is truncated or corrupt";
        if data.len() < HEAD || !Self::is(data) {
            return Err("not a gtscribe punctuation model");
        }
        // One more scale in the head and one more table at the end.
        let with_pauses = &data[..8] == MAGIC_PAUSES;
        let head = HEAD + if with_pauses { 4 } else { 0 };
        if data.len() < head {
            return Err(BAD);
        }
        let int =
            |at: usize| u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
        let float = |at: usize| f32::from_bits(int(at));
        let (dim, hidden, vocab_bits, suffix_bits) =
            (int(8) as usize, int(12) as usize, int(16), int(20));
        if !(1..=256).contains(&dim)
            || !(1..=512).contains(&hidden)
            || !(4..=20).contains(&vocab_bits)
            || !(4..=20).contains(&suffix_bits)
        {
            return Err(BAD);
        }
        let comma_at = float(24);
        let layer = 3 * hidden * (dim + hidden + 1);
        let sizes = [
            dim << vocab_bits,
            dim << suffix_bits,
            layer,
            layer,
            4 * (2 * hidden + 1),
            if with_pauses { PAUSE_BINS * dim } else { 0 },
        ];
        if data.len() != head + sizes.iter().sum::<usize>() {
            return Err(BAD);
        }
        let mut at = head;
        let mut part = |k: usize| -> (&[u8], f32) {
            let bytes = &data[at..at + sizes[k]];
            at += sizes[k];
            (bytes, float(28 + 4 * k))
        };
        let bytes = |(b, _): (&[u8], f32)| -> Vec<i8> { b.iter().map(|&v| v as i8).collect() };
        let floats = |(b, unit): (&[u8], f32)| -> Vec<f32> {
            b.iter().map(|&v| f32::from(v as i8) * unit).collect()
        };
        let (w, s, f, b, o) = (part(0), part(1), part(2), part(3), part(4));
        if ![w.1, s.1, f.1, b.1, o.1, comma_at]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(BAD);
        }
        let pauses = if with_pauses {
            let p = part(5);
            if !p.1.is_finite() {
                return Err(BAD);
            }
            Some(floats(p))
        } else {
            None
        };
        Ok(Recurrent {
            dim,
            hidden,
            vocab_bits,
            suffix_bits,
            two_rows: &data[..8] == MAGIC_TWO_ROWS,
            comma_at,
            words_unit: w.1,
            words: bytes(w),
            suffixes_unit: s.1,
            suffixes: bytes(s),
            forward: Layer::new(&bytes(f), f.1, dim, hidden),
            backward: Layer::new(&bytes(b), b.1, dim, hidden),
            out: floats(o),
            pauses,
        })
    }

    fn input(&self, word: &str, bin: u8, x: &mut [f32]) {
        let d = self.dim;
        let (w, s) = ids(word, self.vocab_bits, self.suffix_bits);
        let (w, s) = (
            &self.words[w * d..(w + 1) * d],
            &self.suffixes[s * d..(s + 1) * d],
        );
        for ((x, &w), &s) in x.iter_mut().zip(w).zip(s) {
            *x = f32::from(w) * self.words_unit + f32::from(s) * self.suffixes_unit;
        }
        if self.two_rows {
            let w = second_row(word, self.vocab_bits);
            for (x, &w) in x.iter_mut().zip(&self.words[w * d..(w + 1) * d]) {
                *x += f32::from(w) * self.words_unit;
            }
        }
        if let (Some(pauses), 1..) = (&self.pauses, bin) {
            let row = usize::from(bin).min(PAUSE_BINS - 1);
            for (x, &p) in x.iter_mut().zip(&pauses[row * d..(row + 1) * d]) {
                *x += p;
            }
        }
    }

    /// Probabilities of nothing, comma, full stop and question mark after
    /// each word from `from` on.
    pub fn probabilities(&self, words: &[&str], from: usize) -> Vec<[f32; 4]> {
        self.probabilities_timed(words, &[], from)
    }

    /// The same with the class of the pause after each word
    /// ([`pause_bin`]; 0 or nothing where it is not known). Only a model
    /// with pause vectors looks at them.
    pub fn probabilities_timed(&self, words: &[&str], bins: &[u8], from: usize) -> Vec<[f32; 4]> {
        let bin = |i: usize| bins.get(i).copied().unwrap_or(0);
        let (d, h, n) = (self.dim, self.hidden, words.len());
        if from >= n {
            return Vec::new();
        }
        let count = n - from;
        let mut x = vec![0.0f32; d];
        // Forward: states after each of the words asked for.
        let mut fwd = vec![0.0f32; count * h];
        let mut state = vec![0.0f32; h];
        let mut next = vec![0.0f32; h];
        let mut sums = Sums {
            input: vec![0.0; 3 * h],
            state: vec![0.0; 3 * h],
        };
        for (i, word) in words.iter().enumerate().skip(from.saturating_sub(LEAD_IN)) {
            self.input(word, bin(i), &mut x);
            self.forward.step(h, &x, &state, &mut sums, &mut next);
            std::mem::swap(&mut state, &mut next);
            if i >= from {
                fwd[(i - from) * h..(i - from + 1) * h].copy_from_slice(&state);
            }
        }
        // Backward: for the gap after word i, the state after reading
        // words n-1 down to i+1.
        let mut out = vec![[0.0f32; 4]; count];
        state.iter_mut().for_each(|v| *v = 0.0);
        let width = 2 * h + 1;
        for i in (from..n).rev() {
            let before = &fwd[(i - from) * h..(i - from + 1) * h];
            let mut logits = [0.0f32; 4];
            for (k, logit) in logits.iter_mut().enumerate() {
                let row = &self.out[k * width..(k + 1) * width];
                *logit = row[2 * h]
                    + row[..h].iter().zip(before).map(|(a, b)| a * b).sum::<f32>()
                    + row[h..2 * h]
                        .iter()
                        .zip(&state)
                        .map(|(a, b)| a * b)
                        .sum::<f32>();
            }
            let top = logits.iter().cloned().fold(f32::MIN, f32::max);
            let mut p = logits.map(|l| (l - top).exp());
            let sum: f32 = p.iter().sum();
            p.iter_mut().for_each(|v| *v /= sum);
            out[i - from] = p;
            self.input(words[i], bin(i), &mut x);
            self.backward.step(h, &x, &state, &mut sums, &mut next);
            std::mem::swap(&mut state, &mut next);
        }
        out
    }

    /// Marks for every word; those before `from` are left as
    /// [`Mark::None`] without being worked out.
    pub fn predict(
        &self,
        words: &[&str],
        pauses: Option<&[f32]>,
        options: &Options,
        from: usize,
    ) -> Vec<Mark> {
        self.predict_cued(words, pauses, &[], options, from)
    }

    /// As [`Self::predict`], with what the voice says at the pause after
    /// each word besides its length (`cues`, in logits; missing or 0 for
    /// none): positive speaks for a sentence end there, negative against
    /// one. It moves the sentence end only, so it never makes a comma by
    /// itself (measured both ways: the same sentence ends, more precise
    /// commas).
    pub fn predict_cued(
        &self,
        words: &[&str],
        pauses: Option<&[f32]>,
        cues: &[f32],
        options: &Options,
        from: usize,
    ) -> Vec<Mark> {
        let n = words.len();
        let mut marks = vec![Mark::None; n];
        let logit = |p: f32| (p.max(1e-9) / (1.0 - p).max(1e-9)).ln();
        let comma_bias = -logit(self.comma_at.clamp(0.01, 0.99));
        // "No pause here, so hardly a sentence end" is what a pause nearby
        // says about how this speaker talks. It says nothing about speech
        // long before or after it: someone who stopped once to think and
        // then dictates without a break would otherwise get no sentence
        // end from then on (and with none shown, a live dictation never
        // settles its beginning, so the pause never leaves the window).
        let mut near_pause = vec![false; n];
        if let Some(p) = pauses {
            for (j, _) in p
                .iter()
                .enumerate()
                .take(n)
                .filter(|(_, &x)| x >= options.pause.min)
            {
                let to = (j + PAUSE_REACH).min(n - 1);
                near_pause[j.saturating_sub(PAUSE_REACH)..=to].fill(true);
            }
        }
        // A model with pause vectors is told the pauses and decides by
        // itself; nothing is added for them afterwards. The pause after
        // the last word is not known yet.
        let bins: Vec<u8> = match pauses {
            Some(p) if self.pauses.is_some() => (0..n)
                .map(|i| match p.get(i) {
                    Some(&pause) if near_pause[i] && i + 1 < n => pause_bin(pause),
                    _ => 0,
                })
                .collect(),
            _ => Vec::new(),
        };
        let pauses = if self.pauses.is_some() { None } else { pauses };
        for (k, p) in self
            .probabilities_timed(words, &bins, from)
            .into_iter()
            .enumerate()
        {
            let i = from + k;
            let question = p[3] > p[2];
            let end_mark = if question {
                Mark::Question
            } else {
                Mark::Period
            };
            if i + 1 == n {
                marks[i] = end_mark;
                continue;
            }
            let (pause_end, pause_comma) = match pauses.and_then(|p| p.get(i)) {
                Some(&pause) if near_pause[i] => options.pause.logits(pause),
                Some(_) => (0.0, 0.0),
                None => (0.0, 0.0),
            };
            let cue = cues.get(i).copied().unwrap_or(0.0) * options.cue_weight;
            // Only where the pauses around this word are known.
            let timed = match pauses.and_then(|p| p.get(i)) {
                Some(_) if near_pause[i] => options.timed_end_bias,
                _ => 0.0,
            };
            let end = logit(p[2] + p[3]) + options.end_bias + timed + pause_end + cue;
            let comma = logit(p[1]) + comma_bias + pause_comma;
            marks[i] = if end > 0.0 && end >= comma {
                end_mark
            } else if comma + options.comma_lean > 0.0 {
                Mark::Comma
            } else {
                Mark::None
            };
        }
        marks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_the_recognizer_and_writers_mix_are_one_word() {
        for (a, b) in [
            ("\u{623}\u{631}\u{636}", "\u{627}\u{631}\u{636}"),
            (
                "\u{643}\u{628}\u{64a}\u{631}\u{629}",
                "\u{643}\u{628}\u{64a}\u{631}\u{647}",
            ),
            ("\u{639}\u{644}\u{649}", "\u{639}\u{644}\u{64a}"),
            (
                "\u{91c}\u{93c}\u{94d}\u{92f}\u{93e}\u{926}\u{93e}",
                "\u{91c}\u{94d}\u{92f}\u{93e}\u{926}\u{93e}",
            ),
        ] {
            assert_ne!(a, b);
            assert_eq!(ids(a, 14, 10), ids(b, 14, 10), "{a} {b}");
            assert_eq!(second_row(a, 14), second_row(b, 14));
        }
        // Any other word is taken as it is.
        assert!(matches!(spelled("straße"), std::borrow::Cow::Borrowed(_)));
        assert_ne!(ids("resume", 14, 10), ids("résumé", 14, 10));
    }

    /// A small model with arbitrary weights.
    fn sample() -> Vec<u8> {
        sample_with(false)
    }

    fn sample_with(two_rows: bool) -> Vec<u8> {
        sample_of(two_rows, false)
    }

    fn sample_of(two_rows: bool, with_pauses: bool) -> Vec<u8> {
        let (dim, hidden, vocab_bits, suffix_bits) = (6usize, 5usize, 6u32, 5u32);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut values = |n: usize| -> Vec<f32> {
            (0..n)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed % 2001) as f32 / 1000.0 - 1.0
                })
                .collect()
        };
        let layer = 3 * hidden * (dim + hidden + 1);
        let (words, suffixes) = (values(dim << vocab_bits), values(dim << suffix_bits));
        let (forward, backward, out) = (values(layer), values(layer), values(4 * (2 * hidden + 1)));
        let pauses = values(PAUSE_BINS * dim);
        quantize(&Floats {
            dim,
            hidden,
            vocab_bits,
            suffix_bits,
            words: &words,
            suffixes: &suffixes,
            forward: &forward,
            backward: &backward,
            out: &out,
            comma_at: 0.4,
            two_rows,
            pauses: with_pauses.then_some(&pauses[..]),
        })
    }

    #[test]
    fn a_model_with_pause_vectors_reads_the_pauses_itself() {
        let (plain, timed) = (sample_of(false, false), sample_of(false, true));
        assert!(Recurrent::is(&timed));
        assert_eq!(timed.len(), plain.len() + 4 + PAUSE_BINS * 6);
        let words: Vec<&str> = "so what do you think we should do about it then"
            .split(' ')
            .collect();
        let plain = Recurrent::from_bytes(&plain).unwrap();
        let model = Recurrent::from_bytes(&timed).unwrap();
        assert!(model.knows_pauses() && !plain.knows_pauses());
        // Without pauses it is the model without the vectors.
        assert_eq!(
            model.probabilities(&words, 0),
            plain.probabilities(&words, 0)
        );
        assert_eq!(
            model.probabilities_timed(&words, &[0; 11], 0),
            model.probabilities(&words, 0)
        );
        // A pause changes the answer, a longer one differently; the
        // model without the vectors does not look.
        let mut bins = [1u8; 11];
        let short = model.probabilities_timed(&words, &bins, 0);
        bins[4] = 7;
        let long = model.probabilities_timed(&words, &bins, 0);
        assert_ne!(short, model.probabilities(&words, 0));
        assert_ne!(short, long);
        assert_eq!(
            plain.probabilities_timed(&words, &bins, 0),
            plain.probabilities(&words, 0)
        );
        // From a later word on: the same numbers as for the whole.
        let tail = model.probabilities_timed(&words, &bins, 6);
        for (a, b) in tail.iter().zip(&long[6..]) {
            for k in 0..4 {
                assert!((a[k] - b[k]).abs() < 1e-5);
            }
        }
        // The pause weights are not added on top: with pauses given, the
        // marks are what the probabilities alone say.
        let options = Options::default();
        let pauses = [0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let marks = model.predict(&words, Some(&pauses), &options, 0);
        let mut weightless = options;
        weightless.pause.end_per_second = 50.0;
        weightless.pause.comma_per_second = 50.0;
        assert_eq!(marks, model.predict(&words, Some(&pauses), &weightless, 0));
        // Cut off or with a byte too many: refused.
        assert!(Recurrent::from_bytes(&timed[..timed.len() - 1]).is_err());
        let mut longer = timed.clone();
        longer.push(0);
        assert!(Recurrent::from_bytes(&longer).is_err());
        assert!(Recurrent::from_bytes(&timed[..HEAD + 2]).is_err());
    }

    #[test]
    fn pauses_fall_into_seven_classes() {
        let classes: Vec<u8> = [0.0, 0.14, 0.15, 0.3, 0.5, 0.75, 1.0, 1.5, 9.0]
            .iter()
            .map(|&s| pause_bin(s))
            .collect();
        assert_eq!(classes, [1, 1, 2, 3, 4, 5, 6, 7, 7]);
    }

    #[test]
    fn a_model_with_two_rows_per_word_reads_back_and_differs() {
        let (one, two) = (sample_with(false), sample_with(true));
        assert!(Recurrent::is(&two));
        assert_eq!(one.len(), two.len());
        let words: Vec<&str> = "so what do you think we should do about it then"
            .split(' ')
            .collect();
        let a = Recurrent::from_bytes(&one)
            .unwrap()
            .probabilities(&words, 0);
        let b = Recurrent::from_bytes(&two)
            .unwrap()
            .probabilities(&words, 0);
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).any(|(x, y)| (x[0] - y[0]).abs() > 1e-4));
        for row in &b {
            assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        }
    }

    /// A step worked out row by row, as the trainer does.
    fn slow_step(rows: &[f32], d: usize, h: usize, x: &[f32], prev: &[f32]) -> Vec<f32> {
        let width = d + h + 1;
        let dot = |row: &[f32]| -> (f32, f32) {
            (
                row[d + h] + row[..d].iter().zip(x).map(|(a, b)| a * b).sum::<f32>(),
                row[d..d + h]
                    .iter()
                    .zip(prev)
                    .map(|(a, b)| a * b)
                    .sum::<f32>(),
            )
        };
        (0..h)
            .map(|i| {
                let (zx, zh) = dot(&rows[i * width..(i + 1) * width]);
                let (rx, rh) = dot(&rows[(h + i) * width..(h + i + 1) * width]);
                let (nx, nh) = dot(&rows[(2 * h + i) * width..(2 * h + i + 1) * width]);
                let (z, r) = (sigmoid(zx + zh), sigmoid(rx + rh));
                (1.0 - z) * (nx + r * nh).tanh() + z * prev[i]
            })
            .collect()
    }

    #[test]
    fn the_fast_step_is_the_step_the_trainer_takes() {
        let (d, h) = (7usize, 9usize);
        let bytes: Vec<i8> = (0..3 * h * (d + h + 1))
            .map(|i| (i * 37 % 101) as i8 - 50)
            .collect();
        let rows: Vec<f32> = bytes.iter().map(|&b| f32::from(b) / 60.0).collect();
        let x: Vec<f32> = (0..d).map(|i| (i as f32 - 3.0) / 4.0).collect();
        let prev: Vec<f32> = (0..h).map(|i| ((i * 5 % 7) as f32 - 3.0) / 5.0).collect();
        let layer = Layer::new(&bytes, 1.0 / 60.0, d, h);
        let mut sums = Sums {
            input: vec![0.0; 3 * h],
            state: vec![0.0; 3 * h],
        };
        let mut fast = vec![0.0; h];
        layer.step(h, &x, &prev, &mut sums, &mut fast);
        let slow = slow_step(&rows, d, h, &x, &prev);
        assert!(
            fast.iter().zip(&slow).all(|(a, b)| (a - b).abs() < 1e-5),
            "{fast:?} {slow:?}"
        );
    }

    #[test]
    fn a_written_model_reads_back_and_gives_probabilities() {
        let bytes = sample();
        assert!(Recurrent::is(&bytes));
        let model = Recurrent::from_bytes(&bytes).unwrap();
        let words: Vec<&str> = "so what do you think we should do about it then"
            .split(' ')
            .collect();
        let p = model.probabilities(&words, 0);
        assert_eq!(p.len(), words.len());
        for row in &p {
            assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-4 && row.iter().all(|v| *v >= 0.0));
        }
        // The same words give the same answer, and other words another.
        assert_eq!(p, model.probabilities(&words, 0));
        let other: Vec<&str> = "so what did you think we should do about it then"
            .split(' ')
            .collect();
        assert_ne!(p, model.probabilities(&other, 0));
        // A mark for every word, and the last word ends a sentence.
        let marks = model.predict(&words, None, &Options::default(), 0);
        assert_eq!(marks.len(), words.len());
        assert!(matches!(
            marks[words.len() - 1],
            Mark::Period | Mark::Question
        ));
        assert!(model.probabilities(&[], 0).is_empty());
    }

    #[test]
    fn marks_from_a_word_on_are_those_of_the_whole_text() {
        let model = Recurrent::from_bytes(&sample()).unwrap();
        let text = "one two three four five six seven eight nine ten eleven twelve thirteen";
        let words: Vec<&str> = text.split(' ').collect();
        let whole = model.probabilities(&words, 0);
        // Within the lead-in, starting later changes nothing.
        for from in [1, 5, 12] {
            let tail = model.probabilities(&words, from);
            assert_eq!(tail.len(), words.len() - from);
            for (a, b) in tail.iter().zip(&whole[from..]) {
                assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5), "{from}");
            }
            let marks = model.predict(&words, None, &Options::default(), from);
            assert!(marks[..from].iter().all(|m| *m == Mark::None));
            assert_eq!(
                marks[from..],
                model.predict(&words, None, &Options::default(), 0)[from..]
            );
        }
        assert!(model.probabilities(&words, words.len()).is_empty());
        // Far beyond the lead-in the start is approximate but still a
        // probability for every word asked for.
        let long: Vec<&str> = std::iter::repeat_n(words.iter().copied(), 20)
            .flatten()
            .collect();
        let tail = model.probabilities(&long, 200);
        assert_eq!(tail.len(), long.len() - 200);
        assert!(tail
            .iter()
            .all(|row| (row.iter().sum::<f32>() - 1.0).abs() < 1e-4));
    }

    #[test]
    fn a_pause_makes_a_mark_more_likely() {
        let model = Recurrent::from_bytes(&sample()).unwrap();
        let words: Vec<&str> = "alpha beta gamma delta epsilon zeta eta theta"
            .split(' ')
            .collect();
        let options = Options::default();
        let without = model.predict(&words, None, &options, 0);
        // Find a gap left empty, and put a long pause there.
        let gap = without[..words.len() - 1]
            .iter()
            .position(|m| *m == Mark::None);
        if let Some(gap) = gap {
            let mut pauses = vec![0.0f32; words.len()];
            pauses[gap] = 3.0;
            let with = model.predict(&words, Some(&pauses), &options, 0);
            assert_ne!(with[gap], Mark::None, "{without:?} {with:?}");
        }
    }

    #[test]
    fn damaged_files_are_refused() {
        let bytes = sample();
        assert!(Recurrent::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(Recurrent::from_bytes(&bytes[..20]).is_err());
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(Recurrent::from_bytes(&longer).is_err());
        let mut other = bytes.clone();
        other[0] = b'X';
        assert!(Recurrent::from_bytes(&other).is_err());
        let mut sizes = bytes.clone();
        sizes[12] = 0xff;
        sizes[13] = 0xff;
        assert!(Recurrent::from_bytes(&sizes).is_err());
        let mut scale = bytes;
        scale[28..32].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(Recurrent::from_bytes(&scale).is_err());
        // The general loader takes it as well.
        assert!(crate::Model::from_bytes(&sample()).is_ok());
    }
}
