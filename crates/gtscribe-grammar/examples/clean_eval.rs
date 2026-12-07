//! How [`gtscribe_grammar::unmeant`] agrees with a teacher's cleanup, on
//! lines from `clean_text --drop` (a comma after each word the teacher
//! left out): precision, recall and F1 of the words left out.
//!
//!   clean_eval drop.test.txt [more.txt ...]
use std::io::BufRead;

fn main() {
    let (mut tp, mut fp, mut fn_) = (0usize, 0usize, 0usize);
    for path in std::env::args().skip(1) {
        let file = std::fs::File::open(&path).expect("open");
        for line in std::io::BufReader::new(file).lines() {
            let line = line.expect("read");
            let tokens: Vec<&str> = line.split_whitespace().collect();
            let words: Vec<&str> = tokens
                .iter()
                .map(|t| t.trim_end_matches([',', '.']))
                .collect();
            let teacher: Vec<bool> = tokens.iter().map(|t| t.ends_with(',')).collect();
            let ends = vec![false; words.len()];
            for (t, r) in teacher.iter().zip(gtscribe_grammar::unmeant(&words, &ends)) {
                match (*t, r) {
                    (true, true) => tp += 1,
                    (false, true) => fp += 1,
                    (true, false) => fn_ += 1,
                    _ => {}
                }
            }
        }
    }
    let p = tp as f64 / (tp + fp).max(1) as f64;
    let r = tp as f64 / (tp + fn_).max(1) as f64;
    println!(
        "left out: precision {:.1} %, recall {:.1} %, F1 {:.1} % ({tp} agreed, {fp} only here, {fn_} only the teacher's)",
        100.0 * p,
        100.0 * r,
        200.0 * p * r / (p + r).max(1e-9)
    );
}
