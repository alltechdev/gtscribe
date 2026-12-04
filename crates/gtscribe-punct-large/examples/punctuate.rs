//! usage: punctuate <model.onnx> <vocabulary.model> <text>...
use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let t = Instant::now();
    let model = gtscribe_punct_large::LargeModel::load(Path::new(&args[1]), Path::new(&args[2])).expect("load model");
    eprintln!("loaded in {:?}", t.elapsed());
    for text in &args[3..] {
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
