//! How often `fix_capitals` changes correctly written text (every change is
//! a mistake there), and which words it changes.
//!
//!   cargo run --release -p gtscribe-auto --example capitals -- corpus/*.test.txt
use std::collections::HashMap;

fn main() {
    let (mut words, mut changed) = (0usize, 0usize);
    let mut by_word: HashMap<(String, String), usize> = HashMap::new();
    for path in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&path).expect("read text");
        for line in text.lines() {
            let fixed = gtscribe_auto::fix_capitals(line);
            if std::env::var("SHOW").is_ok_and(|w| {
                line.split_whitespace()
                    .zip(fixed.split_whitespace())
                    .any(|(a, b)| a != b && a == w)
            }) {
                println!("{line}");
            }
            for (a, b) in line.split_whitespace().zip(fixed.split_whitespace()) {
                words += 1;
                if a != b {
                    changed += 1;
                    *by_word.entry((a.to_owned(), b.to_owned())).or_default() += 1;
                }
            }
        }
    }
    println!(
        "{words} words, {changed} changed ({:.3} %)",
        100.0 * changed as f64 / words.max(1) as f64
    );
    let mut top: Vec<_> = by_word.into_iter().collect();
    top.sort_by_key(|t| std::cmp::Reverse(t.1));
    for ((a, b), n) in top.into_iter().take(40) {
        println!("{n:6}  {a} -> {b}");
    }
}
