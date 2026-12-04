//! Small automatic punctuation for unpunctuated recognized speech.
//!
//! After each word the model chooses one of: nothing, comma, period,
//! question mark. It is a linear classifier over hashed word features with
//! 8-bit weights: a few hundred kilobytes, microseconds per word, no
//! dependencies, so it runs on any phone or desktop. It never changes,
//! removes or adds a word.

/// Punctuation decided after a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mark {
    None = 0,
    Comma = 1,
    Period = 2,
    Question = 3,
}

pub const CLASSES: usize = 4;
const MARKS: [Mark; CLASSES] = [Mark::None, Mark::Comma, Mark::Period, Mark::Question];
const MAGIC: &[u8; 8] = b"GTSPUNC1";

/// FNV-1a over a feature template id and its strings.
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
    h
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

/// Feature hashes for the gap after `words[i]`, given where the current
/// sentence started (`start`, an index into `words`). Shared by training
/// and inference so the two can never drift apart.
pub fn features(words: &[&str], i: usize, start: usize, out: &mut Vec<u64>) {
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
    let first = words[start];
    let second = words.get(start + 1).copied().unwrap_or("</s>");
    let len = bucket(i + 1 - start);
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
    out.push(hash(12, &[first]));
    out.push(hash(13, &[first, second]));
    out.push(hash(14, &[first, n1]));
    out.push(hash(15, &[len]));
    out.push(hash(16, &[left]));
    out.push(hash(17, &[first, len]));
    out.push(hash(18, &[first, left]));
    out.push(hash(19, &[c, left]));
    out.push(hash(20, &[first, second, n1]));
    out.push(hash(21, &[len, n1]));
    // Suffixes help with unseen words (-ing, -ly, -ed ...).
    let suffix = |s: &str| -> String { s.chars().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect() };
    let (cs, ns) = (suffix(c), suffix(n1));
    out.push(hash(22, &[&cs]));
    out.push(hash(23, &[&ns]));
    out.push(hash(24, &[&cs, n1]));
}

/// A trained model: `2^bits` rows of four 8-bit weights.
pub struct Model {
    bits: u32,
    weights: Vec<i8>,
}

impl Model {
    /// Parse a model file produced by the trainer.
    pub fn from_bytes(data: &[u8]) -> Result<Model, &'static str> {
        if data.len() < 12 || &data[..8] != MAGIC {
            return Err("not a gtscribe punctuation model");
        }
        let bits = u32::from_le_bytes([data[8], data[9], data[10], data[11]]);
        if !(8..=24).contains(&bits) || data.len() != 12 + (CLASSES << bits) {
            return Err("punctuation model is truncated or corrupt");
        }
        Ok(Model { bits, weights: data[12..].iter().map(|&b| b as i8).collect() })
    }

    /// Serialize float weights (row-major, four per row) with 8-bit quantization.
    pub fn quantize(bits: u32, weights: &[f32]) -> Vec<u8> {
        assert_eq!(weights.len(), CLASSES << bits);
        // Clip at a high percentile so a few large weights do not waste range.
        let mut mags: Vec<f32> = weights.iter().map(|w| w.abs()).filter(|w| *w > 0.0).collect();
        mags.sort_by(|a, b| a.total_cmp(b));
        let clip = mags.get(mags.len().saturating_sub(1).min(mags.len() * 9995 / 10_000)).copied().unwrap_or(1.0).max(1e-6);
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend(weights.iter().map(|w| ((w / clip * 127.0).round().clamp(-127.0, 127.0) as i8) as u8));
        out
    }

    pub fn size_bytes(&self) -> usize {
        self.weights.len() + 12
    }

    fn scores(&self, feats: &[u64]) -> [i32; CLASSES] {
        let mask = (1u64 << self.bits) - 1;
        let mut s = [0i32; CLASSES];
        for f in feats {
            let row = ((f & mask) as usize) * CLASSES;
            for (k, v) in s.iter_mut().enumerate() {
                *v += i32::from(self.weights[row + k]);
            }
        }
        s
    }

    /// Decide the mark after every word. The last word always ends a
    /// sentence (period unless the model prefers a question mark).
    pub fn predict(&self, words: &[&str]) -> Vec<Mark> {
        let mut marks = Vec::with_capacity(words.len());
        let mut feats = Vec::with_capacity(32);
        let mut start = 0;
        for i in 0..words.len() {
            features(words, i, start, &mut feats);
            let s = self.scores(&feats);
            let last = i + 1 == words.len();
            let best = if last {
                if s[Mark::Question as usize] > s[Mark::Period as usize] {
                    Mark::Question
                } else {
                    Mark::Period
                }
            } else {
                MARKS[(0..CLASSES).max_by_key(|&k| (s[k], std::cmp::Reverse(k))).unwrap()]
            };
            if matches!(best, Mark::Period | Mark::Question) {
                start = i + 1;
            }
            marks.push(best);
        }
        marks
    }

    /// Add punctuation to unpunctuated text and capitalize sentence starts.
    /// Words are kept exactly as given, apart from that capital letter.
    pub fn punctuate(&self, text: &str) -> String {
        let original: Vec<&str> = text.split_whitespace().collect();
        if original.is_empty() {
            return String::new();
        }
        let lower: Vec<String> = original.iter().map(|w| w.to_lowercase()).collect();
        let refs: Vec<&str> = lower.iter().map(String::as_str).collect();
        let marks = self.predict(&refs);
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

/// Split punctuated text into lower-case words and the mark after each.
/// Used to build training and evaluation data from ordinary sentences.
pub fn labelled_words(text: &str) -> (Vec<String>, Vec<Mark>) {
    let (mut words, mut marks) = (Vec::new(), Vec::new());
    for token in text.split_whitespace() {
        let trailing = token.trim_end_matches(|c: char| matches!(c, '"' | '\'' | ')' | ']' | '\u{201d}' | '\u{2019}'));
        let mark = match trailing.chars().last() {
            Some('.') | Some('!') | Some(';') | Some(':') => Mark::Period,
            Some('?') => Mark::Question,
            Some(',') => Mark::Comma,
            _ => Mark::None,
        };
        let word: String = token
            .trim_matches(|c: char| !c.is_alphanumeric())
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}' | '-'))
            .collect::<String>()
            .to_lowercase()
            .replace('\u{2019}', "'");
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
