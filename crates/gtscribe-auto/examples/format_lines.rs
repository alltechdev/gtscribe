//! Format lines of recognized text as the library would: one line in, one
//! line out. For measuring on text that was recognized earlier.
//!
//!   cargo run --release -p gtscribe-auto --example format_lines -- [language-file locale] < raw.txt
//!
//! Without arguments: English.

use std::io::{BufRead, Write};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let language = match args.as_slice() {
        [] => None,
        [file, locale] => {
            let bytes = std::fs::read(file).expect("read the language file");
            Some(gtscribe_auto::Language::from_model(&bytes, locale).expect("a language file"))
        }
        _ => {
            eprintln!("usage: format_lines [language-file locale] < raw.txt");
            std::process::exit(2);
        }
    };
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("text");
        let text = match &language {
            Some(language) => gtscribe_auto::auto_format_in(&line, &[], language),
            None => gtscribe_auto::auto_format(&line),
        };
        writeln!(out, "{text}").expect("write");
    }
}
