//! Capitals of recognized speech after formatting, against punctuated
//! references: stray capitals (a word written with a capital inside a
//! sentence that the reference writes small) and lost ones (the reference
//! capitalizes a word inside a sentence that the text writes small).
//!
//!   capitals_live <results.jsonl> <manifest.tsv> [capitals model]
//!
//! The results are `gtscribe bench` output (one JSON line per clip with
//! "id" and "text"); the manifest's third column is the reference.
use std::collections::{HashMap, HashSet};

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let refs: HashMap<String, String> = std::fs::read_to_string(&args[1])
        .expect("read manifest")
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 3).then(|| (f[0].to_owned(), f[2].to_owned()))
        })
        .collect();
    let language = args.get(2).map(|p| {
        let names = gtscribe_punct::Model::from_bytes(&std::fs::read(p).expect("read model"))
            .expect("a model");
        gtscribe_auto::Language::english_with_names(names)
    });
    let (mut total, mut stray, mut lost) = (0usize, 0usize, 0usize);
    for line in std::fs::read_to_string(&args[0])
        .expect("read results")
        .lines()
    {
        let (Some(id), Some(text)) = (field(line, "id"), field(line, "text")) else {
            continue;
        };
        let Some(reference) = refs.get(&id) else {
            continue;
        };
        let formatted = match &language {
            Some(l) => gtscribe_auto::auto_format_in(&text, &[], l),
            None => gtscribe_auto::auto_format(&text),
        };
        let ref_words = words(reference);
        let small: HashSet<&str> = ref_words
            .iter()
            .copied()
            .filter(|w| w.chars().all(|c| !c.is_uppercase()))
            .collect();
        let big: HashSet<&str> = ref_words
            .iter()
            .skip(1)
            .copied()
            .filter(|w| w.chars().next().is_some_and(char::is_uppercase))
            .collect();
        let tokens: Vec<&str> = formatted.split_whitespace().collect();
        for (i, token) in tokens.iter().enumerate() {
            total += 1;
            if i == 0 || tokens[i - 1].ends_with(['.', '?', '!']) {
                continue;
            }
            let core: String = token
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '\'')
                .collect();
            let mut chars = core.chars();
            let Some(first) = chars.next() else { continue };
            let lower = core.to_lowercase();
            if first.is_uppercase()
                && chars.all(|c| !c.is_uppercase())
                && small.contains(lower.as_str())
                && core != "I"
                && !core.starts_with("I'")
            {
                stray += 1;
            }
            let capitalized: String = first.to_uppercase().chain(core.chars().skip(1)).collect();
            if core == lower
                && big.contains(capitalized.as_str())
                && !small.contains(lower.as_str())
            {
                lost += 1;
            }
        }
    }
    println!(
        "{total} words: stray capitals {stray} ({:.2} %), lost capitals {lost} ({:.2} %)",
        100.0 * stray as f64 / total.max(1) as f64,
        100.0 * lost as f64 / total.max(1) as f64
    );
}

/// A string field at the top level of a JSON line.
fn field(line: &str, name: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    v.get(name)?.as_str().map(str::to_owned)
}
