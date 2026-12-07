//! usage: punctuate <model.onnx> <vocabulary.model> [--config config.yaml] [text]...
//!
//! With texts, punctuates each and reports timings. Without, punctuates
//! every line of standard input, one output line per input line (for
//! `gtscribe-punct`'s `eval --predictions`).
use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let t = Instant::now();
    let model = gtscribe_punct_large::LargeModel::load(Path::new(&args[1]), Path::new(&args[2]))
        .and_then(|m| match args.iter().position(|a| a == "--config") {
            Some(i) => m.with_config(Path::new(&args[i + 1])),
            None => Ok(m),
        }).expect("load model");
    eprintln!("loaded in {:?}", t.elapsed());
    let config_at = args.iter().position(|a| a == "--config");
    let texts: Vec<&String> = args[3..]
        .iter()
        .enumerate()
        .filter(|(i, _)| config_at.is_none_or(|c| i + 3 != c && i + 3 != c + 1))
        .map(|(_, a)| a)
        .collect();
    if texts.is_empty() {
        let (t, mut lines, mut out) = (Instant::now(), 0u32, std::io::stdout().lock());
        for line in std::io::stdin().lock().lines() {
            let line = line.expect("read stdin");
            let text = if line.trim().is_empty() { String::new() } else { model.punctuate(&line).expect("punctuate") };
            writeln!(out, "{text}").expect("write");
            lines += 1;
        }
        eprintln!("{lines} lines in {:?}", t.elapsed());
    }
    for text in texts {
        let t = Instant::now();
        let out = model.punctuate(text).expect("punctuate");
        let first = t.elapsed();
        let t = Instant::now();
        let again = model.punctuate(text).expect("punctuate");
        assert_eq!(out, again);
        assert_eq!(gtscribe_punct_large::letters(&out), gtscribe_punct_large::letters(text), "words changed");
        println!("{out}\n   (first call {first:?}, repeat {:?})", t.elapsed());
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    if let Some(line) = status.lines().find(|l| l.starts_with("VmHWM")) {
        eprintln!("peak memory: {}", line.split_whitespace().skip(1).collect::<Vec<_>>().join(" "));
    }
}
