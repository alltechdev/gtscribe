//! usage: teach <model.onnx> <vocabulary.model> [--config config.yaml] [--union] < punctuated.txt > taught.txt
//!
//! Training text for the small models with the large model as teacher:
//! each punctuated line keeps its own sentence ends and question marks and
//! takes its commas from the large model (`--union`: its own and the large
//! model's). Lines are written as lower-case words with their marks; a line
//! whose words the large model does not give back one for one is kept as it
//! was.
use gtscribe_punct::{labelled_words, Mark};
use std::io::{BufRead, Write};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let union = args.iter().any(|a| a == "--union");
    let model = gtscribe_punct_large::LargeModel::load(Path::new(&args[1]), Path::new(&args[2]))
        .and_then(|m| match args.iter().position(|a| a == "--config") {
            Some(i) => m.with_config(Path::new(&args[i + 1])),
            None => Ok(m),
        })
        .expect("load model");
    let (mut out, mut kept, mut lines) = (std::io::stdout().lock(), 0u64, 0u64);
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("read stdin");
        let (words, mut marks) = labelled_words(&line);
        if words.is_empty() {
            continue;
        }
        lines += 1;
        let taught = model.punctuate(&words.join(" ")).expect("punctuate");
        let (again, theirs) = labelled_words(&taught);
        if again != words {
            kept += 1;
        } else {
            for (m, t) in marks.iter_mut().zip(&theirs) {
                if !matches!(m, Mark::Period | Mark::Question) && (*t == Mark::Comma || !union) {
                    *m = if *t == Mark::Comma { Mark::Comma } else { Mark::None };
                }
            }
        }
        let text: Vec<String> = words
            .iter()
            .zip(&marks)
            .map(|(w, m)| match m {
                Mark::None => w.clone(),
                Mark::Comma => format!("{w},"),
                Mark::Period => format!("{w}."),
                Mark::Question => format!("{w}?"),
            })
            .collect();
        writeln!(out, "{}", text.join(" ")).expect("write");
    }
    eprintln!("{lines} lines, {kept} kept as they were");
}
