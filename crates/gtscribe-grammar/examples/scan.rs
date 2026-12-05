//! Read text lines on stdin, print every change `correct` makes, and a
//! summary on stderr. Used to measure false changes on known-good text.
//!   cargo run --release -p gtscribe-grammar --example scan < lines.txt

use std::collections::BTreeMap;
use std::io::BufRead;

fn main() {
    let (mut lines, mut changed, mut words) = (0usize, 0usize, 0usize);
    let mut rules: BTreeMap<String, usize> = BTreeMap::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("utf-8 input");
        lines += 1;
        words += line.split_whitespace().count();
        let (out, applied) = gtscribe_grammar::correct(&line);
        if out != line {
            changed += 1;
            for s in &applied {
                *rules.entry(s.rule.clone()).or_default() += 1;
                let from = line[..s.start]
                    .rfind(' ')
                    .map_or(0, |p| line[..p].rfind(' ').map_or(0, |q| q + 1));
                let to = line[s.end..].find(' ').map_or(line.len(), |p| {
                    let p = s.end + p + 1;
                    line[p..].find(' ').map_or(line.len(), |q| p + q)
                });
                println!(
                    "{}\t{} -> {}\t...{}...",
                    s.rule,
                    s.original,
                    s.replacements[0],
                    &line[from..to]
                );
            }
        }
    }
    eprintln!("{lines} lines, {words} words, {changed} lines changed");
    for (rule, n) in rules {
        eprintln!("  {rule}: {n}");
    }
}
