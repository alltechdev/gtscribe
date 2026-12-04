//! SentencePiece unigram tokenizer (encode only), reading the standard
//! `.model` file. Enough for lower-cased Latin-script text.

use std::collections::HashMap;

pub struct Spm {
    scores: Vec<f32>,
    index: HashMap<String, u32>,
    max_piece_chars: usize,
    pub unk: u32,
    pub bos: u32,
    pub eos: u32,
    unk_score: f32,
}

fn varint(d: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *d.get(*i)?;
        *i += 1;
        v |= u64::from(b & 0x7f) << shift;
        if b < 0x80 {
            return Some(v);
        }
    }
    None
}

/// Iterate (field number, wire type, varint value, bytes) of one message.
fn fields(d: &[u8]) -> Option<Vec<(u64, u8, u64, &[u8])>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let tag = varint(d, &mut i)?;
        let (n, w) = (tag >> 3, (tag & 7) as u8);
        match w {
            0 => out.push((n, w, varint(d, &mut i)?, &d[0..0])),
            1 | 5 => {
                let len = if w == 1 { 8 } else { 4 };
                out.push((n, w, 0, d.get(i..i + len)?));
                i += len;
            }
            2 => {
                let len = varint(d, &mut i)? as usize;
                out.push((n, w, 0, d.get(i..i.checked_add(len)?)?));
                i += len;
            }
            _ => return None,
        }
    }
    Some(out)
}

impl Spm {
    pub fn load(bytes: &[u8]) -> Result<Spm, String> {
        let top = fields(bytes).ok_or("not a SentencePiece model")?;
        let (mut pieces, mut scores, mut kinds) = (Vec::new(), Vec::new(), Vec::new());
        let (mut unk, mut bos, mut eos) = (0u32, 1u32, 2u32);
        for (n, w, _, b) in &top {
            match (n, w) {
                (1, 2) => {
                    let (mut piece, mut score, mut kind) = (String::new(), 0f32, 1u64);
                    for (pn, pw, pv, pb) in fields(b).ok_or("bad piece")? {
                        match (pn, pw) {
                            (1, 2) => piece = String::from_utf8(pb.to_vec()).map_err(|_| "piece is not UTF-8")?,
                            (2, 5) => score = f32::from_le_bytes(pb.try_into().unwrap()),
                            (3, 0) => kind = pv,
                            _ => {}
                        }
                    }
                    pieces.push(piece);
                    scores.push(score);
                    kinds.push(kind);
                }
                (2, 2) => {
                    for (tn, tw, tv, _) in fields(b).ok_or("bad trainer spec")? {
                        match (tn, tw) {
                            (3, 0) if tv != 1 => return Err("only unigram SentencePiece models are supported".into()),
                            (40, 0) => unk = tv as u32,
                            (41, 0) => bos = tv as u32,
                            (42, 0) => eos = tv as u32,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        if pieces.is_empty() {
            return Err("SentencePiece model has no vocabulary".into());
        }
        let mut index = HashMap::new();
        let mut max_piece_chars = 1;
        let mut min_score = f32::MAX;
        for (i, p) in pieces.iter().enumerate() {
            // Only normal (1) and user-defined (4) pieces take part in segmentation.
            if matches!(kinds[i], 1 | 4) {
                index.insert(p.clone(), i as u32);
                max_piece_chars = max_piece_chars.max(p.chars().count());
                min_score = min_score.min(scores[i]);
            }
        }
        Ok(Spm { scores, index, max_piece_chars, unk, bos, eos, unk_score: min_score - 10.0 })
    }

    /// Best segmentation of one whitespace-free word (already prefixed with ▁).
    fn encode_word(&self, word: &[char], out: &mut Vec<(u32, String)>) {
        let n = word.len();
        // best[i] = (score, start of last piece, id) for the prefix of length i
        let mut best: Vec<(f32, usize, u32)> = vec![(f32::NEG_INFINITY, 0, self.unk); n + 1];
        best[0].0 = 0.0;
        let mut buf = String::new();
        for end in 1..=n {
            for start in end.saturating_sub(self.max_piece_chars)..end {
                if best[start].0 == f32::NEG_INFINITY {
                    continue;
                }
                buf.clear();
                buf.extend(&word[start..end]);
                let candidate = match self.index.get(buf.as_str()) {
                    Some(&id) => Some((best[start].0 + self.scores[id as usize], id)),
                    None if end - start == 1 => Some((best[start].0 + self.unk_score, self.unk)),
                    None => None,
                };
                if let Some((score, id)) = candidate {
                    if score > best[end].0 {
                        best[end] = (score, start, id);
                    }
                }
            }
        }
        let mut cuts = Vec::new();
        let mut end = n;
        while end > 0 {
            let (_, start, id) = best[end];
            cuts.push((id, word[start..end].iter().collect::<String>()));
            end = start;
        }
        out.extend(cuts.into_iter().rev());
    }

    /// Token ids and their surface text (without BOS/EOS).
    pub fn encode(&self, text: &str) -> Vec<(u32, String)> {
        let mut out = Vec::new();
        for word in text.split_whitespace() {
            let chars: Vec<char> = std::iter::once('\u{2581}').chain(word.chars()).collect();
            self.encode_word(&chars, &mut out);
        }
        out
    }
}
