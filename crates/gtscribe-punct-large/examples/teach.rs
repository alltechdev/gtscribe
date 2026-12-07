//! usage: teach <model.onnx> <vocabulary.model> [--config config.yaml] [--union] [--gpu] [--batch N] < punctuated.txt > taught.txt
//!
//! Training text for the small models with the large model as teacher:
//! each punctuated line keeps its own sentence ends and question marks and
//! takes its commas from the large model (`--union`: its own and the large
//! model's). Lines are written as lower-case words with their marks; a line
//! whose words the large model does not give back one for one is kept as it
//! was. `--gpu` (feature `gpu`) runs the model on an NVIDIA GPU, `--batch`
//! inputs at a time (64 by default).
use gtscribe_punct::{labelled_words, Mark};
use std::io::{BufRead, Write};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let union = args.iter().any(|a| a == "--union");
    let value = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].clone());
    let batch: usize = value("--batch").map_or(64, |b| b.parse().expect("--batch N"));
    let (onnx, vocabulary) = (Path::new(&args[1]), Path::new(&args[2]));
    let model = if args.iter().any(|a| a == "--gpu") {
        #[cfg(feature = "gpu")]
        let model = gtscribe_punct_large::LargeModel::load_gpu(onnx, vocabulary);
        #[cfg(not(feature = "gpu"))]
        let model = Err("built without the gpu feature".to_owned());
        model
    } else {
        gtscribe_punct_large::LargeModel::load(onnx, vocabulary)
    }
    .and_then(|m| match value("--config") {
        Some(c) => m.with_config(Path::new(&c)),
        None => Ok(m),
    })
    .expect("load model");
    let (mut out, mut kept, mut lines) = (std::io::stdout().lock(), 0u64, 0u64);
    // Bytes, not lines: a line that is not UTF-8 must not stop the run.
    let mut input = std::io::stdin().lock().split(b'\n');
    loop {
        let block: Vec<(Vec<String>, Vec<Mark>)> = input
            .by_ref()
            .take(8192)
            .map(|l| labelled_words(&String::from_utf8_lossy(&l.expect("read stdin"))))
            .filter(|(w, _)| !w.is_empty())
            .collect();
        if block.is_empty() {
            break;
        }
        let texts: Vec<String> = block.iter().map(|(w, _)| w.join(" ")).collect();
        // A block the model refuses is done line by line; a line it
        // refuses keeps its own marks.
        let taught = model.punctuate_all(&texts, batch).unwrap_or_else(|e| {
            eprintln!("block refused ({e}); line by line");
            texts.iter().map(|t| model.punctuate(t).unwrap_or_default()).collect()
        });
        for ((words, mut marks), taught) in block.into_iter().zip(taught) {
            lines += 1;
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
    }
    eprintln!("{lines} lines, {kept} kept as they were");
}
