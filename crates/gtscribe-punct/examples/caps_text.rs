//! Training text for a capitals model, from punctuated text with its own
//! capitals: one line per sentence, its words lower-cased, and a comma
//! after a word where the next word is written with a capital inside the
//! sentence ("met grace, in paris." for "Met Grace in Paris."). Trained
//! with `nn` like a punctuation model, its "comma" says that the next word
//! is a name. A sentence's first word and "I" say nothing and are left out
//! of the question.
//!
//!   caps_text < punctuated.txt > capitals.txt
use gtscribe_punct::{is_word_char, labelled_words, Mark};
use std::io::{BufRead, Write};

fn main() {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("read stdin");
        let (words, marks) = labelled_words(&line);
        // The capital of each word as written.
        let caps: Vec<bool> = line
            .split_whitespace()
            .filter_map(|t| t.trim_matches(|c: char| !is_word_char(c)).chars().next())
            .map(char::is_uppercase)
            .collect();
        if caps.len() != words.len() {
            continue;
        }
        let mut sentence: Vec<String> = Vec::new();
        for i in 0..words.len() {
            let next_capital = i + 1 < words.len()
                && caps[i + 1]
                && words[i + 1] != "i"
                && !words[i + 1].starts_with("i'")
                && !matches!(marks[i], Mark::Period | Mark::Question);
            sentence.push(if next_capital {
                format!("{},", words[i])
            } else {
                words[i].clone()
            });
            if matches!(marks[i], Mark::Period | Mark::Question) || i + 1 == words.len() {
                if sentence.len() > 1 {
                    writeln!(out, "{}.", sentence.join(" ")).expect("write");
                }
                sentence.clear();
            }
        }
    }
}
