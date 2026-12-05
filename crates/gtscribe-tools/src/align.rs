//! Line up two word sequences the way Python's `difflib.SequenceMatcher`
//! (without junk) does: longest common run first, then the same on each
//! side of it. The scores in docs/text-quality.md were first measured with
//! difflib, so the same pairing keeps them comparable.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tag {
    Equal,
    Replace,
    Delete,
    Insert,
}

/// (tag, a range, b range), covering both sequences in order.
pub type Op = (Tag, usize, usize, usize, usize);

fn longest(
    a: &[String],
    b2j: &HashMap<&str, Vec<usize>>,
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0);
    let mut j2len: HashMap<usize, usize> = HashMap::new();
    for (i, word) in a.iter().enumerate().take(ahi).skip(alo) {
        let mut new: HashMap<usize, usize> = HashMap::new();
        if let Some(js) = b2j.get(word.as_str()) {
            for &j in js {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let k = if j == 0 {
                    1
                } else {
                    j2len.get(&(j - 1)).copied().unwrap_or(0) + 1
                };
                new.insert(j, k);
                if k > bestsize {
                    (besti, bestj, bestsize) = (i + 1 - k, j + 1 - k, k);
                }
            }
        }
        j2len = new;
    }
    (besti, bestj, bestsize)
}

/// Matching runs (start in a, start in b, length), in order.
pub fn matching_blocks(a: &[String], b: &[String]) -> Vec<(usize, usize, usize)> {
    let mut b2j: HashMap<&str, Vec<usize>> = HashMap::new();
    for (j, w) in b.iter().enumerate() {
        b2j.entry(w.as_str()).or_default().push(j);
    }
    let mut queue = vec![(0, a.len(), 0, b.len())];
    let mut blocks = Vec::new();
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = longest(a, &b2j, alo, ahi, blo, bhi);
        if k > 0 {
            blocks.push((i, j, k));
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    blocks.sort_unstable();
    let mut merged: Vec<(usize, usize, usize)> = Vec::new();
    for (i, j, k) in blocks {
        match merged.last_mut() {
            Some((pi, pj, pk)) if *pi + *pk == i && *pj + *pk == j => *pk += k,
            _ => merged.push((i, j, k)),
        }
    }
    merged
}

pub fn opcodes(a: &[String], b: &[String]) -> Vec<Op> {
    let mut blocks = matching_blocks(a, b);
    blocks.push((a.len(), b.len(), 0));
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    for (ai, bj, size) in blocks {
        let tag = match (i < ai, j < bj) {
            (true, true) => Some(Tag::Replace),
            (true, false) => Some(Tag::Delete),
            (false, true) => Some(Tag::Insert),
            (false, false) => None,
        };
        if let Some(tag) = tag {
            out.push((tag, i, ai, j, bj));
        }
        (i, j) = (ai + size, bj + size);
        if size > 0 {
            out.push((Tag::Equal, ai, i, bj, j));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{opcodes, Tag};

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn same_opcodes_as_difflib() {
        // difflib.SequenceMatcher(a=..., b=..., autojunk=False).get_opcodes()
        let ops = opcodes(
            &words("the quick brown fox jumps"),
            &words("a quick brown dog jumps high"),
        );
        assert_eq!(
            ops,
            vec![
                (Tag::Replace, 0, 1, 0, 1),
                (Tag::Equal, 1, 3, 1, 3),
                (Tag::Replace, 3, 4, 3, 4),
                (Tag::Equal, 4, 5, 4, 5),
                (Tag::Insert, 5, 5, 5, 6),
            ]
        );
        let ops = opcodes(&words("a b c d"), &words("b c"));
        assert_eq!(
            ops,
            vec![
                (Tag::Delete, 0, 1, 0, 0),
                (Tag::Equal, 1, 3, 0, 2),
                (Tag::Delete, 3, 4, 2, 2)
            ]
        );
        assert_eq!(opcodes(&words(""), &words("")), vec![]);
        assert_eq!(
            opcodes(&words("x"), &words("")),
            vec![(Tag::Delete, 0, 1, 0, 0)]
        );
    }
}
