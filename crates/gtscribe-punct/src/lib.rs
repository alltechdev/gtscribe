//! Small automatic punctuation for unpunctuated recognized speech.
//!
//! Three tiny linear classifiers over hashed word features, with 8-bit
//! weights: where sentences end, whether a sentence is a question, and
//! where commas go. Under a megabyte, about a microsecond per word, no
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

const MAGIC: &[u8; 8] = b"GTSPUNC2";
/// The three classifiers, in file order.
pub const TABLES: usize = 3;
pub const BOUNDARY: usize = 0;
pub const QUESTION: usize = 1;
pub const COMMA: usize = 2;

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

fn suffix(s: &str) -> String {
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(3)).collect()
}

/// Features for the gap after `words[i]`, in a sentence that began at
/// `start`. Used for both the sentence-end and the comma classifier.
/// Shared by training and inference so the two cannot drift apart.
pub fn gap_features(words: &[&str], i: usize, start: usize, out: &mut Vec<u64>) {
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
    out.push(hash(18, &[c, left]));
    out.push(hash(19, &[len, n1]));
    out.push(hash(20, &[p1, c, n1, n2]));
    // Suffixes help with unseen words (-ing, -ly, -ed ...).
    let (cs, ns) = (suffix(c), suffix(n1));
    out.push(hash(22, &[&cs]));
    out.push(hash(23, &[&ns]));
    out.push(hash(24, &[&cs, n1]));
    out.push(hash(25, &[c, &ns]));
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

/// A trained model: three tables of `2^bits` 8-bit weights and a decision
/// threshold for each.
pub struct Model {
    bits: u32,
    thresholds: [i32; TABLES],
    weights: Vec<i8>,
}

impl Model {
    /// Parse a model file produced by the trainer.
    pub fn from_bytes(data: &[u8]) -> Result<Model, &'static str> {
        const HEAD: usize = 8 + 4 + 4 * TABLES;
        if data.len() < HEAD || &data[..8] != MAGIC {
            return Err("not a gtscribe punctuation model");
        }
        let int = |at: usize| i32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
        let bits = int(8) as u32;
        if !(8..=24).contains(&bits) || data.len() != HEAD + (TABLES << bits) {
            return Err("punctuation model is truncated or corrupt");
        }
        let mut thresholds = [0; TABLES];
        for (k, t) in thresholds.iter_mut().enumerate() {
            *t = int(12 + 4 * k);
        }
        Ok(Model { bits, thresholds, weights: data[HEAD..].iter().map(|&b| b as i8).collect() })
    }

    /// Serialize three float weight tables with 8-bit quantization.
    /// `thresholds` are in the same units as the float scores.
    pub fn quantize(bits: u32, tables: [&[f32]; TABLES], thresholds: [f32; TABLES]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(bits as i32).to_le_bytes());
        let mut body = Vec::with_capacity(TABLES << bits);
        for (table, threshold) in tables.iter().zip(thresholds) {
            assert_eq!(table.len(), 1 << bits);
            // Clip at a high percentile so a few large weights do not waste range.
            let mut mags: Vec<f32> = table.iter().map(|w| w.abs()).filter(|w| *w > 0.0).collect();
            mags.sort_by(|a, b| a.total_cmp(b));
            let clip = mags.get(mags.len().saturating_sub(1).min(mags.len() * 9995 / 10_000)).copied().unwrap_or(1.0).max(1e-6);
            let scale = 127.0 / clip;
            out.extend_from_slice(&((threshold * scale).round() as i32).to_le_bytes());
            body.extend(table.iter().map(|w| ((w * scale).round().clamp(-127.0, 127.0) as i8) as u8));
        }
        out.extend(body);
        out
    }

    pub fn size_bytes(&self) -> usize {
        self.weights.len() + 8 + 4 + 4 * TABLES
    }

    /// Score of `feats` under one classifier, relative to its threshold:
    /// positive means "yes".
    pub fn score(&self, table: usize, feats: &[u64]) -> i32 {
        let mask = (1u64 << self.bits) - 1;
        let base = table << self.bits;
        feats.iter().map(|f| i32::from(self.weights[base + (f & mask) as usize])).sum::<i32>() - self.thresholds[table]
    }

    /// Decide the mark after every word. The last word always ends a sentence.
    pub fn predict(&self, words: &[&str]) -> Vec<Mark> {
        let mut marks = vec![Mark::None; words.len()];
        let mut feats = Vec::with_capacity(96);
        let mut start = 0;
        for i in 0..words.len() {
            gap_features(words, i, start, &mut feats);
            let last = i + 1 == words.len();
            if last || self.score(BOUNDARY, &feats) > 0 {
                sentence_features(&words[start..=i], &mut feats);
                marks[i] = if self.score(QUESTION, &feats) > 0 { Mark::Question } else { Mark::Period };
                start = i + 1;
            } else if self.score(COMMA, &feats) > 0 {
                marks[i] = Mark::Comma;
            }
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

/// The built-in English model (about 0.8 MB).
pub fn english() -> Model {
    Model::from_bytes(include_bytes!("../model/en.bin")).expect("built-in model is valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).filter(|w| !w.is_empty()).collect()
    }

    #[test]
    fn built_in_model_punctuates_plain_sentences() {
        let m = english();
        assert!(m.size_bytes() < 1 << 20);
        assert_eq!(m.punctuate("what time is it i think we should leave now"), "What time is it? I think we should leave now.");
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
        let m = english();
        let mut seed = 0x243f_6a88_85a3_08d3u64;
        let vocabulary = ["i", "you", "what", "is", "the", "and", "NASA", "don't", "école", "x", "42", "o'clock", "why", "ß", "İstanbul"];
        for _ in 0..3000 {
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
            assert_eq!(output.matches("NASA").count(), input.matches("NASA").count());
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
    }

    #[test]
    fn labelled_words_reads_ordinary_punctuation() {
        let (w, m) = labelled_words("Well, \"is it?\" Yes! It's 5 o'clock.");
        assert_eq!(w, ["well", "is", "it", "yes", "it's", "5", "o'clock"]);
        assert_eq!(m, [Mark::Comma, Mark::None, Mark::Question, Mark::Period, Mark::None, Mark::None, Mark::Period]);
    }
}
