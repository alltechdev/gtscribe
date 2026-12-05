//! Combine two models trained on different text into one of the same size:
//! each classifier's logit becomes `a * first + (1 - a) * second`.
//!
//!   cargo run --release -p gtscribe-punct --example merge -- first.bin second.bin A out.bin [--wbits 8]
//!
//! Both models use the same hashed features, so the combination is again a
//! linear model and needs no retraining. Tables of different sizes are
//! folded to the smaller size first (a feature lands in bucket `f mod n`).

use gtscribe_punct::{Model, TableSpec, TABLES};

fn load(path: &str) -> Vec<(Vec<f32>, f32)> {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    Model::from_bytes(&data)
        .unwrap_or_else(|e| panic!("{path}: {e}"))
        .logit_tables()
}

fn fold(w: &[f32], n: usize) -> Vec<f32> {
    let mut out = vec![0.0; n];
    for (i, x) in w.iter().enumerate() {
        out[i % n] += x;
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("usage: merge first.bin second.bin A out.bin [--wbits 8|4]");
        std::process::exit(2);
    }
    let a: f32 = args[3].parse().expect("A between 0 and 1");
    let wbits = args
        .iter()
        .position(|x| x == "--wbits")
        .and_then(|i| args.get(i + 1))
        .map_or(8, |v| v.parse().expect("--wbits"));
    let (first, second) = (load(&args[1]), load(&args[2]));
    let merged: Vec<(Vec<f32>, f32)> = first
        .iter()
        .zip(&second)
        .map(|((w1, t1), (w2, t2))| {
            let n = w1.len().min(w2.len());
            let (w1, w2) = (fold(w1, n), fold(w2, n));
            (
                w1.iter()
                    .zip(&w2)
                    .map(|(x, y)| a * x + (1.0 - a) * y)
                    .collect(),
                a * t1 + (1.0 - a) * t2,
            )
        })
        .collect();
    let specs: [TableSpec; TABLES] = std::array::from_fn(|t| TableSpec {
        weights: &merged[t].0,
        threshold: merged[t].1,
        weight_bits: wbits,
    });
    let bytes = Model::quantize(specs);
    Model::from_bytes(&bytes).expect("merged model loads");
    std::fs::write(&args[4], &bytes).expect("write model");
    println!("{}: {} bytes", args[4], bytes.len());
}
