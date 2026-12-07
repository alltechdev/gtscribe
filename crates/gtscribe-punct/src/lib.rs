//! Small automatic punctuation for unpunctuated recognized speech.
//!
//! Three tiny linear classifiers over hashed word features, with 4- or
//! 8-bit weights: where sentences end, whether a sentence is a question,
//! and where commas go. Sentence ends are decoded with a small beam search.
//! Under a megabyte, about a microsecond per word, no dependencies, so it
//! runs on any phone or desktop. It never changes, removes or adds a word.

/// Punctuation decided after a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mark {
    None = 0,
    Comma = 1,
    Period = 2,
    Question = 3,
}

mod clauses;
mod lists;
mod phrases;
pub mod recurrent;
pub use clauses::embedded_questions;
pub use lists::list_commas;

const MAGIC: &[u8; 8] = b"GTSPUNC3";
/// The three classifiers, in file order.
pub const TABLES: usize = 3;
pub const BOUNDARY: usize = 0;
pub const QUESTION: usize = 1;
pub const COMMA: usize = 2;
/// Bytes of the file header: magic, then per table bits, weight bits,
/// two reserved bytes, threshold, logit per unit and a 16-entry codebook.
const TABLE_HEAD: usize = 4 + 4 + 4 + 16;
const HEAD: usize = 8 + TABLES * TABLE_HEAD;

/// FNV-1a over a feature template id and its strings. The top bit is the
/// sign of the feature (signed hashing halves the damage of collisions).
fn hash(template: u8, parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ u64::from(template);
    h = h.wrapping_mul(0x0000_0100_0000_01b3);
    for p in parts {
        for b in p.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // Final mix so that low bits (the index) and the top bit (the sign)
    // depend on every input byte.
    h ^= h >> 29;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^ (h >> 32)
}

fn bucket(n: usize) -> &'static str {
    match n {
        0 => "0",
        1 => "1",
        2 => "2",
        3 => "3",
        4 => "4",
        5..=6 => "5",
        7..=9 => "7",
        10..=14 => "10",
        15..=24 => "15",
        _ => "25",
    }
}

fn suffix(s: &str) -> &str {
    match s.char_indices().rev().nth(2) {
        Some((at, _)) => &s[at..],
        None => s,
    }
}

/// Coarse shape of a word: number, word, or a mix.
fn shape(s: &str) -> &'static str {
    let digits = s.bytes().filter(u8::is_ascii_digit).count();
    if digits == 0 {
        "a"
    } else if digits == s.len() {
        "9"
    } else {
        "a9"
    }
}

/// Features for the gap after `words[i]` that do not depend on where the
/// current sentence started. Used by the sentence-end and comma classifiers.
pub fn gap_features(words: &[&str], i: usize, out: &mut Vec<u64>) {
    out.clear();
    let w = |k: isize| -> &str {
        let j = i as isize + k;
        if j < 0 {
            "<s>"
        } else {
            words.get(j as usize).copied().unwrap_or("</s>")
        }
    };
    let (p2, p1, c, n1, n2, n3) = (w(-2), w(-1), w(0), w(1), w(2), w(3));
    let left = bucket(words.len() - 1 - i);
    out.push(hash(0, &[]));
    out.push(hash(1, &[c]));
    out.push(hash(2, &[n1]));
    out.push(hash(3, &[p1]));
    out.push(hash(4, &[n2]));
    out.push(hash(5, &[c, n1]));
    out.push(hash(6, &[p1, c]));
    out.push(hash(7, &[n1, n2]));
    out.push(hash(8, &[p1, c, n1]));
    out.push(hash(9, &[c, n1, n2]));
    out.push(hash(10, &[p2, p1, c]));
    out.push(hash(11, &[n1, n2, n3]));
    out.push(hash(16, &[left]));
    out.push(hash(18, &[c, left]));
    out.push(hash(20, &[p1, c, n1, n2]));
    // Suffixes help with unseen words (-ing, -ly, -ed ...).
    let (cs, ns) = (suffix(c), suffix(n1));
    out.push(hash(22, &[cs]));
    out.push(hash(23, &[ns]));
    out.push(hash(24, &[cs, n1]));
    out.push(hash(25, &[c, ns]));
    out.push(hash(27, &[shape(c), shape(n1)]));
}

/// Features for the gap after `words[i]` that depend on the current
/// sentence, which began at `start`, and on the last comma in it
/// (`last_comma` is the number of words since it, 0 if none).
pub fn sentence_gap_features(
    words: &[&str],
    i: usize,
    start: usize,
    last_comma: usize,
    out: &mut Vec<u64>,
) {
    let c = words[i];
    let n1 = words.get(i + 1).copied().unwrap_or("</s>");
    let first = words[start];
    let second = words.get(start + 1).copied().unwrap_or("</s>");
    let len = bucket(i + 1 - start);
    out.push(hash(12, &[first]));
    out.push(hash(13, &[first, second]));
    out.push(hash(14, &[first, n1]));
    out.push(hash(15, &[len]));
    out.push(hash(17, &[first, len]));
    out.push(hash(19, &[len, n1]));
    if i - start < 3 {
        out.push(hash(26, &[c, len]));
    }
    let since = bucket(last_comma);
    out.push(hash(30, &[since]));
    out.push(hash(31, &[since, n1]));
    out.push(hash(32, &[since, c]));
}

/// Extra features for the comma classifier: how far ahead the next "and"
/// or "or" is, which marks lists ("eggs milk bread and butter").
pub fn comma_features(words: &[&str], i: usize, out: &mut Vec<u64>) {
    let c = words[i];
    let ahead = words[i + 1..]
        .iter()
        .take(6)
        .position(|w| matches!(*w, "and" | "or"))
        .map_or("-", bucket);
    out.push(hash(33, &[ahead]));
    out.push(hash(34, &[ahead, c]));
    out.push(hash(35, &[ahead, suffix(c)]));
}

/// Features describing a whole sentence, for question detection.
pub fn sentence_features(sentence: &[&str], out: &mut Vec<u64>) {
    out.clear();
    let at = |k: usize| sentence.get(k).copied().unwrap_or("</s>");
    let n = sentence.len();
    let last = at(n.saturating_sub(1));
    let before_last = if n >= 2 { at(n - 2) } else { "<s>" };
    out.push(hash(40, &[]));
    out.push(hash(41, &[at(0)]));
    out.push(hash(42, &[at(0), at(1)]));
    out.push(hash(43, &[at(0), at(1), at(2)]));
    out.push(hash(44, &[at(1)]));
    out.push(hash(45, &[at(1), at(2)]));
    out.push(hash(46, &[last]));
    out.push(hash(47, &[before_last, last]));
    out.push(hash(48, &[bucket(n)]));
    out.push(hash(49, &[at(0), bucket(n)]));
    out.push(hash(50, &[at(0), last]));
    out.push(hash(51, &[at(2)]));
    // Every word once, and where a question word or auxiliary sits.
    for (k, word) in sentence.iter().enumerate().take(40) {
        out.push(hash(52, &[word]));
        if k < 4 {
            out.push(hash(53, &[word, bucket(k)]));
        }
        if k > 0 {
            out.push(hash(54, &[sentence[k - 1], word]));
        }
    }
}

struct Table {
    mask: u64,
    threshold: i32,
    /// Logistic-regression logit of one weight unit.
    unit: f32,
    weights: Vec<i8>,
}

impl Table {
    #[inline]
    fn sum(&self, feats: &[u64]) -> i32 {
        feats
            .iter()
            .map(|f| {
                let w = i32::from(self.weights[(f & self.mask) as usize]);
                let s = -((f >> 63) as i32);
                (w ^ s) - s
            })
            .sum()
    }
}

/// Decoding settings.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Hypotheses kept while deciding sentence ends (1 is greedy).
    pub beam: usize,
    /// Logit added to every sentence end; negative values favour longer sentences.
    pub end_bias: f32,
    /// How a pause in speech after a word (see [`Model::predict_timed`])
    /// changes the decision there.
    pub pause: PauseWeights,
    /// Apply the rules written for English after the model (commas in
    /// lists, questions inside statements, no comma after words that go
    /// on). Turn off for a model of another language.
    pub english_rules: bool,
    /// The capital of "i" at a sentence start is "İ" (Turkish).
    pub dotted_capital: bool,
    /// How much the voice cues at pauses count ([`Model::predict_cued_from`];
    /// 1 as fitted on English speech, 0 to leave them out).
    pub cue_weight: f32,
    /// Added to the comma's logit where no sentence end was chosen: more
    /// commas, sentence ends as they were. 0.75 by default; the built-in
    /// English model ([`english`]) has 1, fitted with its sentence end bias
    /// on speech recognized live (docs/text-quality.md). `gtscribe-auto`
    /// sets each other language's own.
    pub comma_lean: f32,
    /// Added to the sentence end after a word whose pauses are known (text
    /// alone keeps [`end_bias`](Self::end_bias) only): fitted with the pause
    /// weights, which make ends at pauses likelier.
    pub timed_end_bias: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            beam: 4,
            end_bias: 0.0,
            pause: PauseWeights::default(),
            english_rules: true,
            dotted_capital: false,
            cue_weight: 1.0,
            comma_lean: 0.75,
            timed_end_bias: 0.0,
        }
    }
}

/// Logits added for a pause of `p` seconds after a word. When `p` is at
/// least `min`: `comma_per_second × (min(p, cap) − min)` for a comma and
/// `end_per_second × (min(p, end_cap) − end_from)`, if positive, for a
/// sentence end. `below` (normally negative or zero) for a word followed
/// by no pause longer than `min`.
#[derive(Clone, Copy, Debug)]
pub struct PauseWeights {
    pub min: f32,
    pub cap: f32,
    pub end_per_second: f32,
    pub end_below: f32,
    pub comma_per_second: f32,
    pub comma_below: f32,
    /// The sentence end's share starts at a pause this long instead of
    /// `min` and grows up to `end_cap`: `end_per_second × (min(p, end_cap)
    /// − end_from)`.
    pub end_from: f32,
    pub end_cap: f32,
}

impl Default for PauseWeights {
    /// From live sessions of long dictation and of single utterances
    /// fitted together (299 recordings of six LibriSpeech utterances in a
    /// row and the 2,017 utterances alone; the `pauses` workflow,
    /// docs/text-quality.md): a pause makes a comma more likely, a longer
    /// one a sentence end, and no pause after a word makes a sentence end
    /// there much less likely. Utterances alone say that a pause never
    /// ends a sentence, because they were cut where the sentences end;
    /// weights fitted on them alone turn the sentence ends of a long
    /// dictation into commas. The sentence end gains 6 per second from
    /// 0.4 s to 1.35 s, so that from about 0.9 s on it outweighs the comma;
    /// below 0.4 s it gains nothing. Measured with the voice cue on read
    /// and on spontaneous speech recognized live (docs/text-quality.md):
    /// long read dictation +3 points of sentence end F1, 832 stretches of
    /// earnings calls +1.5 at the same precision, single sentences within
    /// half a point. Rhetorical pauses of more than a second inside a
    /// sentence (the test recording's "Americans") become sentence ends.
    fn default() -> Self {
        PauseWeights {
            min: 0.15,
            cap: 0.75,
            end_per_second: 6.0,
            end_below: -3.0,
            comma_per_second: 6.0,
            comma_below: 0.0,
            end_from: 0.4,
            end_cap: 1.35,
        }
    }
}

impl PauseWeights {
    /// Logits added to a sentence end and to a comma after a pause of `p`
    /// seconds.
    pub fn logits(&self, p: f32) -> (f32, f32) {
        if p >= self.min {
            let x = p.min(self.cap) - self.min;
            let end = (p.min(self.end_cap) - self.end_from).max(0.0);
            (self.end_per_second * end, self.comma_per_second * x)
        } else {
            (self.end_below, self.comma_below)
        }
    }
}

/// A trained model: three tables of 8-bit weights (stored as 4 or 8 bits)
/// and a decision threshold for each.
pub struct Model {
    tables: [Table; TABLES],
    /// When the file holds the recurrent model, it decides and the tables
    /// are empty.
    recurrent: Option<recurrent::Recurrent>,
    size: usize,
    pub options: Options,
}

/// One table of float weights to be written by [`Model::quantize`].
pub struct TableSpec<'a> {
    pub weights: &'a [f32],
    /// Decision threshold, in the same units as the weights.
    pub threshold: f32,
    /// 4 or 8.
    pub weight_bits: u32,
}

#[derive(Clone, Copy)]
struct Hyp {
    logp: f32,
    start: usize,
    since_comma: usize,
    /// Index of the parent hypothesis in the previous step.
    parent: u8,
    mark: Mark,
}

const MAX_BEAM: usize = 8;

impl Model {
    /// Parse a model file produced by the trainer.
    pub fn from_bytes(data: &[u8]) -> Result<Model, &'static str> {
        if recurrent::Recurrent::is(data) {
            let empty = || Table {
                mask: 0,
                threshold: 0,
                unit: 1.0,
                weights: vec![0],
            };
            return Ok(Model {
                tables: [empty(), empty(), empty()],
                recurrent: Some(recurrent::Recurrent::from_bytes(data)?),
                size: data.len(),
                options: Options::default(),
            });
        }
        if data.len() < HEAD || &data[..8] != MAGIC {
            return Err("not a gtscribe punctuation model");
        }
        let int =
            |at: usize| i32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
        let mut at = HEAD;
        let mut tables = Vec::with_capacity(TABLES);
        for t in 0..TABLES {
            let h = 8 + t * TABLE_HEAD;
            let (bits, wbits) = (u32::from(data[h]), data[h + 1]);
            if !(8..=24).contains(&bits) || !matches!(wbits, 4 | 8) {
                return Err("punctuation model is truncated or corrupt");
            }
            let n = 1usize << bits;
            let len = if wbits == 8 { n } else { n / 2 };
            let body = data
                .get(at..at + len)
                .ok_or("punctuation model is truncated or corrupt")?;
            at += len;
            let codebook: Vec<i8> = data[h + 12..h + 28].iter().map(|&b| b as i8).collect();
            let weights = if wbits == 8 {
                body.iter().map(|&b| b as i8).collect()
            } else {
                body.iter()
                    .flat_map(|&b| [codebook[usize::from(b & 15)], codebook[usize::from(b >> 4)]])
                    .collect()
            };
            tables.push(Table {
                mask: (n - 1) as u64,
                threshold: int(h + 4),
                unit: f32::from_bits(int(h + 8) as u32),
                weights,
            });
        }
        if at != data.len() {
            return Err("punctuation model is truncated or corrupt");
        }
        let tables: [Table; TABLES] = tables.try_into().ok().unwrap();
        Ok(Model {
            tables,
            recurrent: None,
            size: data.len(),
            options: Options::default(),
        })
    }

    /// Serialize float weight tables, each at `2^bits` entries, with 8-bit
    /// linear or 4-bit codebook quantization.
    pub fn quantize(tables: [TableSpec; TABLES]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let mut body = Vec::new();
        for spec in &tables {
            let n = spec.weights.len();
            assert!(n.is_power_of_two() && n >= 256);
            let bits = n.trailing_zeros();
            // Clip at a high percentile so a few large weights do not waste range.
            let mut mags: Vec<f32> = spec
                .weights
                .iter()
                .map(|w| w.abs())
                .filter(|w| *w > 0.0)
                .collect();
            mags.sort_by(|a, b| a.total_cmp(b));
            let clip = mags
                .get(mags.len().saturating_sub(1).min(mags.len() * 9995 / 10_000))
                .copied()
                .unwrap_or(1.0)
                .max(1e-6);
            let scale = 127.0 / clip;
            let mut codebook = [0i8; 16];
            if spec.weight_bits == 8 {
                body.extend(
                    spec.weights
                        .iter()
                        .map(|w| ((w * scale).round().clamp(-127.0, 127.0) as i8) as u8),
                );
            } else {
                assert_eq!(spec.weight_bits, 4);
                let levels = codebook_levels(&mags, clip);
                for (k, l) in levels.iter().enumerate() {
                    codebook[k] = (l * scale).round().clamp(-127.0, 127.0) as i8;
                }
                let nearest = |w: f32| -> u8 {
                    let q = (w * scale).clamp(-127.0, 127.0);
                    (0..16)
                        .min_by(|&a, &b| {
                            (q - f32::from(codebook[a]))
                                .abs()
                                .total_cmp(&(q - f32::from(codebook[b])).abs())
                        })
                        .unwrap() as u8
                };
                body.extend(
                    spec.weights
                        .chunks(2)
                        .map(|p| nearest(p[0]) | (nearest(p[1]) << 4)),
                );
            }
            out.push(bits as u8);
            out.push(spec.weight_bits as u8);
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(&((spec.threshold * scale).round() as i32).to_le_bytes());
            out.extend_from_slice(&(1.0 / scale).to_bits().to_le_bytes());
            out.extend(codebook.iter().map(|&c| c as u8));
        }
        out.extend(body);
        out
    }

    /// Every table as float weights and threshold in logit units, for
    /// tools that combine models (see `examples/merge.rs`).
    pub fn logit_tables(&self) -> Vec<(Vec<f32>, f32)> {
        self.tables
            .iter()
            .map(|t| {
                (
                    t.weights.iter().map(|&w| f32::from(w) * t.unit).collect(),
                    t.threshold as f32 * t.unit,
                )
            })
            .collect()
    }

    /// Size of the model file in bytes.
    pub fn size_bytes(&self) -> usize {
        self.size
    }

    /// Score of `feats` under one classifier, relative to its threshold:
    /// positive means "yes".
    pub fn score(&self, table: usize, feats: &[u64]) -> i32 {
        self.tables[table].sum(feats) - self.tables[table].threshold
    }

    /// Decide the mark after every word. The last word always ends a sentence.
    pub fn predict(&self, words: &[&str]) -> Vec<Mark> {
        self.predict_timed(words, None)
    }

    /// As [`Model::predict`], with the silence in seconds after each word
    /// when it is known (live speech): a pause makes a sentence end or a
    /// comma there more likely, as set by [`Options::pause`]. Words past the
    /// end of `pauses` count as having no known pause.
    ///
    /// Timing counts only if at least one pause reached `pause.min`: with
    /// none (noisy audio, or no detector), the words are punctuated from
    /// the text alone, as by [`Model::predict`].
    pub fn predict_timed(&self, words: &[&str], pauses: Option<&[f32]>) -> Vec<Mark> {
        self.predict_from(words, pauses, 0)
    }

    /// As [`Model::predict_timed`] for the words from `from` on; the marks
    /// before it are returned as [`Mark::None`] and may not have been
    /// worked out at all. For text that grows (partial results), where the
    /// earlier marks are already known.
    pub fn predict_from(&self, words: &[&str], pauses: Option<&[f32]>, from: usize) -> Vec<Mark> {
        self.predict_cued_from(words, pauses, &[], from)
    }

    /// As [`Model::predict_from`], with what the voice says at the pause
    /// after each word besides its length (`cues`, in logits): positive
    /// speaks for a sentence end there, negative against one. Only the
    /// recurrent models look at them.
    pub fn predict_cued_from(
        &self,
        words: &[&str],
        pauses: Option<&[f32]>,
        cues: &[f32],
        from: usize,
    ) -> Vec<Mark> {
        let pauses = pauses.filter(|p| p.iter().any(|&x| x >= self.options.pause.min));
        let n = words.len();
        if n == 0 {
            return Vec::new();
        }
        if let Some(model) = &self.recurrent {
            let mut marks = model.predict_cued(words, pauses, cues, &self.options, from.min(n));
            if self.options.english_rules {
                list_commas(words, &mut marks);
                embedded_questions(words, &mut marks, pauses);
                phrases::no_comma_after_a_word_that_goes_on(words, &mut marks);
            }
            return marks;
        }
        let beam = self.options.beam.clamp(1, MAX_BEAM);
        let (b, c) = (&self.tables[BOUNDARY], &self.tables[COMMA]);
        let mut base = Vec::with_capacity(32);
        let mut feats = Vec::with_capacity(64);
        let mut sent = Vec::with_capacity(96);
        // history[i] holds the hypotheses after deciding the mark of word i.
        let mut history: Vec<[Hyp; MAX_BEAM]> = Vec::with_capacity(n);
        let mut counts: Vec<usize> = Vec::with_capacity(n);
        let root = Hyp {
            logp: 0.0,
            start: 0,
            since_comma: 0,
            parent: 0,
            mark: Mark::None,
        };
        let mut current = [root; MAX_BEAM];
        let mut alive = 1;
        for i in 0..n {
            let last = i + 1 == n;
            gap_features(words, i, &mut base);
            let (base_b, base_c) = (b.sum(&base), c.sum(&base));
            comma_features(words, i, &mut base);
            let comma_only = c.sum(&base[base.len() - 3..]);
            let (pause_end, pause_comma) = match pauses.and_then(|p| p.get(i)) {
                Some(&p) => self.options.pause.logits(p),
                None => (0.0, 0.0),
            };
            let mut next: [Hyp; 2 * MAX_BEAM] = [root; 2 * MAX_BEAM];
            let mut count = 0;
            for (k, h) in current[..alive].iter().enumerate() {
                feats.clear();
                sentence_gap_features(words, i, h.start, h.since_comma, &mut feats);
                let end_logit = if last {
                    f32::INFINITY
                } else {
                    (base_b + b.sum(&feats) - b.threshold) as f32 * b.unit
                        + self.options.end_bias
                        + if pauses.is_some() {
                            self.options.timed_end_bias
                        } else {
                            0.0
                        }
                        + pause_end
                };
                // log sigmoid of the logit and of its negation.
                let (lp_end, lp_go) = (-softplus(-end_logit), -softplus(end_logit));
                let end_mark = if lp_end > f32::NEG_INFINITY {
                    sentence_features(&words[h.start..=i], &mut sent);
                    if self.score(QUESTION, &sent) > 0 {
                        Mark::Question
                    } else {
                        Mark::Period
                    }
                } else {
                    Mark::Period
                };
                next[count] = Hyp {
                    logp: h.logp + lp_end,
                    start: i + 1,
                    since_comma: 0,
                    parent: k as u8,
                    mark: end_mark,
                };
                count += 1;
                if !last {
                    let comma = (base_c + comma_only + c.sum(&feats) - c.threshold) as f32 * c.unit
                        + pause_comma
                        > 0.0;
                    let since = if comma {
                        1
                    } else if h.since_comma > 0 {
                        h.since_comma + 1
                    } else {
                        0
                    };
                    next[count] = Hyp {
                        logp: h.logp + lp_go,
                        start: h.start,
                        since_comma: since,
                        parent: k as u8,
                        mark: if comma { Mark::Comma } else { Mark::None },
                    };
                    count += 1;
                }
            }
            // Keep the best hypothesis per state, then the best `beam` of them.
            let cand = &mut next[..count];
            cand.sort_by(|a, b| b.logp.total_cmp(&a.logp));
            alive = 0;
            for h in cand.iter() {
                if alive == beam {
                    break;
                }
                if current_has(&current[..alive], h) {
                    continue;
                }
                current[alive] = *h;
                alive += 1;
            }
            history.push(current);
            counts.push(alive);
        }
        // Follow the best final hypothesis back.
        let mut marks = vec![Mark::None; n];
        let mut k = 0;
        for i in (0..n).rev() {
            let h = history[i][k];
            marks[i] = h.mark;
            k = usize::from(h.parent);
        }
        let _ = counts;
        list_commas(words, &mut marks);
        embedded_questions(words, &mut marks, pauses);
        marks
    }

    /// Add punctuation to unpunctuated text and capitalize sentence starts.
    /// Words are kept exactly as given, apart from that capital letter.
    pub fn punctuate(&self, text: &str) -> String {
        self.punctuate_timed(text, None)
    }

    /// As [`Model::punctuate`], with the silence in seconds after each
    /// whitespace-separated word, as for [`Model::predict_timed`].
    pub fn punctuate_timed(&self, text: &str, pauses: Option<&[f32]>) -> String {
        self.punctuate_cued(text, pauses, &[])
    }

    /// As [`Model::punctuate_timed`], with the voice cues at the pauses, as
    /// for [`Model::predict_cued_from`].
    pub fn punctuate_cued(&self, text: &str, pauses: Option<&[f32]>, cues: &[f32]) -> String {
        let original: Vec<&str> = text.split_whitespace().collect();
        if original.is_empty() {
            return String::new();
        }
        let lower: Vec<String> = original.iter().map(|w| w.to_lowercase()).collect();
        let refs: Vec<&str> = lower.iter().map(String::as_str).collect();
        let marks = self.predict_cued_from(&refs, pauses, cues, 0);
        let mut out = String::with_capacity(text.len() + original.len() / 4 + 2);
        let mut sentence_start = true;
        for (word, mark) in original.iter().zip(marks) {
            if !out.is_empty() {
                out.push(' ');
            }
            if sentence_start {
                let mut chars = word.chars();
                if let Some(first) = chars.next() {
                    let mut upper = first.to_uppercase();
                    match (upper.next(), upper.next()) {
                        _ if first == 'i' && self.options.dotted_capital => out.push('İ'),
                        (Some(u), None) => out.push(u),
                        _ => out.push(first),
                    }
                    out.push_str(chars.as_str());
                }
            } else {
                out.push_str(word);
            }
            sentence_start = false;
            match mark {
                Mark::None => {}
                Mark::Comma => out.push(','),
                Mark::Period => {
                    out.push('.');
                    sentence_start = true;
                }
                Mark::Question => {
                    out.push('?');
                    sentence_start = true;
                }
            }
        }
        out
    }
}

/// Hypotheses in the same state (same sentence start and comma history)
/// have the same future, so only the best of them is kept.
fn current_has(kept: &[Hyp], h: &Hyp) -> bool {
    kept.iter()
        .any(|k| k.start == h.start && k.since_comma == h.since_comma)
}

/// ln(1 + e^x), stable for large |x|.
fn softplus(x: f32) -> f32 {
    if x > 20.0 {
        x
    } else if x < -20.0 {
        x.exp()
    } else {
        x.exp().ln_1p()
    }
}

/// Sixteen weight levels for 4-bit quantization: zero plus fifteen levels
/// fitted to the weight magnitudes by Lloyd's algorithm (in absolute value,
/// mirrored for the sign: seven positive, seven negative, and the largest
/// magnitude on the positive side).
fn codebook_levels(sorted_mags: &[f32], clip: f32) -> [f32; 16] {
    let mags: Vec<f32> = sorted_mags.iter().map(|m| m.min(clip)).collect();
    // Seven magnitude levels shared by both signs, started at quantiles.
    let mut levels: Vec<f32> = (0..7)
        .map(|k| {
            mags.get(mags.len() * (2 * k + 1) / 14)
                .copied()
                .unwrap_or(clip * (k as f32 + 1.0) / 7.0)
        })
        .collect();
    for _ in 0..20 {
        let mut sum = [0f64; 7];
        let mut cnt = [0u64; 7];
        for &m in &mags {
            // Zero is a level too: tiny weights round to it.
            let mut best = (m, usize::MAX);
            for (k, l) in levels.iter().enumerate() {
                if (m - l).abs() < best.0 {
                    best = ((m - l).abs(), k);
                }
            }
            if best.1 != usize::MAX {
                sum[best.1] += f64::from(m);
                cnt[best.1] += 1;
            }
        }
        for k in 0..7 {
            if cnt[k] > 0 {
                levels[k] = (sum[k] / cnt[k] as f64) as f32;
            }
        }
    }
    levels.sort_by(|a, b| a.total_cmp(b));
    let mut out = [0f32; 16];
    for k in 0..7 {
        out[1 + k] = levels[k];
        out[8 + k] = -levels[k];
    }
    out[15] = clip;
    out
}

/// A character that belongs to a word: letters and digits, and the vowel
/// signs and other combining marks of the Indic scripts, which are not
/// letters by themselves but are part of the word they are written in
/// (the danda, a sentence mark, is not). The vowel marks of Arabic are
/// left out: the recognizer writes hardly any, so words are compared
/// without them.
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
        || (matches!(c, '\u{900}'..='\u{dff}') && !matches!(c, '\u{964}' | '\u{965}' | '\u{970}'))
}

/// Split punctuated text into lower-case words and the mark after each.
/// Used to build training and evaluation data from ordinary sentences.
const TITLES: [&str; 8] = ["mr", "mrs", "ms", "dr", "prof", "jr", "sr", "st"];

pub fn labelled_words(text: &str) -> (Vec<String>, Vec<Mark>) {
    let (mut words, mut marks) = (Vec::new(), Vec::new());
    for token in text.split_whitespace() {
        let trailing = token.trim_end_matches(['"', '\'', ')', ']', '\u{201d}', '\u{2019}']);
        let mark = match trailing.chars().last() {
            Some('.') | Some('!') | Some(';') | Some(':') => Mark::Period,
            // The danda of Hindi and its neighbours, the Arabic semicolon
            // and the Urdu full stop.
            Some('\u{964}' | '\u{965}' | '\u{61b}' | '\u{6d4}') => Mark::Period,
            Some('?' | '\u{61f}') => Mark::Question,
            Some(',' | '\u{60c}') => Mark::Comma,
            _ => Mark::None,
        };
        let word: String = token
            .trim_matches(|c: char| !is_word_char(c))
            .chars()
            .filter(|c| is_word_char(*c) || matches!(c, '\'' | '\u{2019}' | '-'))
            .collect::<String>()
            .to_lowercase()
            .replace('\u{2019}', "'");
        // The full stop of a title ("Dr. Smith") ends no sentence.
        let mark = if trailing.ends_with('.') && TITLES.contains(&word.as_str()) {
            Mark::None
        } else {
            mark
        };
        if word.is_empty() {
            // Punctuation standing alone attaches to the previous word.
            if let (Some(last), true) = (marks.last_mut(), mark != Mark::None) {
                *last = mark;
            }
            continue;
        }
        words.push(word);
        marks.push(mark);
    }
    (words, marks)
}

/// The built-in English model.
pub fn english() -> Model {
    let mut model =
        Model::from_bytes(include_bytes!("../model/en.bin")).expect("built-in model is valid");
    // Fitted on speech recognized live, the pause weights, comma lean and
    // sentence end bias together (`pauses --fit-all`, docs/text-quality.md):
    // sentence end F1 up 1.5 and 1.9 points on single LibriSpeech
    // utterances and parliament speeches, the same on long dictation and
    // earnings calls; commas the same or up to a point better.
    model.options.comma_lean = 1.0;
    model.options.timed_end_bias = -1.0;
    model.options.pause.end_cap = 1.25;
    model.options.pause.cap = 0.5;
    model
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_long_pause_speaks_for_a_sentence_end_and_a_short_one_for_a_comma() {
        let w = super::PauseWeights::default();
        // No pause: a sentence end is less likely, a comma as likely as
        // the words make it.
        let (end, comma) = w.logits(0.05);
        assert!(end < -1.0 && comma <= 0.0);
        // A third of a second: a comma, never a sentence end from it.
        let (end, comma) = w.logits(0.36);
        assert!(comma > 1.0 && end == 0.0);
        // Half a second: the comma gains more.
        let (end, comma) = w.logits(0.5);
        assert!(comma > end && end > 0.0);
        // More than a second: the sentence end.
        let (end, comma) = w.logits(1.1);
        assert!(end > comma);
        let (end, comma) = w.logits(2.0);
        assert!(end > comma + 2.0);
        // And no more for a longer one.
        assert_eq!(w.logits(2.0), w.logits(9.0));
    }
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace()
            .map(|w| {
                w.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase()
            })
            .filter(|w| !w.is_empty())
            .collect()
    }

    #[test]
    fn built_in_model_punctuates_plain_sentences() {
        let m = english();
        assert!(m.size_bytes() < 1 << 20);
        assert_eq!(
            m.punctuate("what time is it i think we should leave now"),
            "What time is it? I think we should leave now."
        );
        assert_eq!(m.punctuate("how are you"), "How are you?");
        assert_eq!(m.punctuate("i am fine"), "I am fine.");
        assert_eq!(m.punctuate(""), "");
        assert_eq!(m.punctuate("   "), "");
        // A lone word still gets an end mark and a capital.
        let one = m.punctuate("hello");
        assert!(one == "Hello." || one == "Hello?", "{one}");
    }

    #[test]
    fn words_are_never_changed() {
        let mut m = english();
        let mut seed = 0x243f_6a88_85a3_08d3u64;
        let vocabulary = [
            "i",
            "you",
            "what",
            "is",
            "the",
            "and",
            "NASA",
            "don't",
            "école",
            "x",
            "42",
            "o'clock",
            "why",
            "ß",
            "İstanbul",
        ];
        for round in 0..6000 {
            // Greedy and beam decoding both.
            m.options.beam = 1 + round % 2 * 3;
            let mut text = Vec::new();
            for _ in 0..1 + seed % 30 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                text.push(vocabulary[(seed % vocabulary.len() as u64) as usize]);
            }
            let input = text.join(" ");
            let output = m.punctuate(&input);
            assert_eq!(words(&output), words(&input), "{input:?} -> {output:?}");
            assert!(output.ends_with('.') || output.ends_with('?'));
            // Original capitals inside the text survive.
            assert_eq!(
                output.matches("NASA").count(),
                input.matches("NASA").count()
            );
        }
    }

    #[test]
    fn corrupt_models_are_rejected() {
        let good = include_bytes!("../model/en.bin");
        assert!(Model::from_bytes(&good[..good.len() - 1]).is_err());
        assert!(Model::from_bytes(&good[..10]).is_err());
        assert!(Model::from_bytes(b"").is_err());
        let mut wrong = good.to_vec();
        wrong[0] = b'X';
        assert!(Model::from_bytes(&wrong).is_err());
        let mut bits = good.to_vec();
        bits[8] = 30;
        assert!(Model::from_bytes(&bits).is_err());
        let mut wbits = good.to_vec();
        wbits[9] = 5;
        assert!(Model::from_bytes(&wbits).is_err());
    }

    #[test]
    fn quantized_tables_round_trip() {
        // 4-bit and 8-bit tables give the same decisions on clear-cut scores.
        let n = 1 << 10;
        let weights: Vec<f32> = (0..n)
            .map(|k| ((k * 37 % 101) as f32 - 50.0) / 25.0)
            .collect();
        for wbits in [4, 8] {
            let spec = |_| TableSpec {
                weights: &weights,
                threshold: 0.0,
                weight_bits: wbits,
            };
            let m = Model::from_bytes(&Model::quantize([spec(0), spec(1), spec(2)])).unwrap();
            assert_eq!(m.size_bytes(), HEAD + 3 * n * wbits as usize / 8);
            for k in 0..n as u64 {
                let w = weights[k as usize];
                if w.abs() > 0.5 {
                    assert_eq!(
                        m.score(COMMA, &[k]) > 0,
                        w > 0.0,
                        "{wbits} bits, weight {w}"
                    );
                    assert_eq!(m.score(COMMA, &[k | 1 << 63]) > 0, w < 0.0);
                }
            }
        }
    }

    #[test]
    fn labelled_words_reads_ordinary_punctuation() {
        let (w, m) = labelled_words("Well, \"is it?\" Yes! It's 5 o'clock.");
        assert_eq!(w, ["well", "is", "it", "yes", "it's", "5", "o'clock"]);
        assert_eq!(
            m,
            [
                Mark::Comma,
                Mark::None,
                Mark::Question,
                Mark::Period,
                Mark::None,
                Mark::None,
                Mark::Period
            ]
        );
    }
}
