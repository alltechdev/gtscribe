//! Punctuate each line of standard input.
//!
//!   echo "what time is it i think we should leave" | cargo run --release -p gtscribe-punct --example punctuate -- [model.bin]
//!
//! Without a model file the built-in model is used.

use std::io::BufRead;

fn main() {
    let model = match std::env::args().nth(1) {
        Some(path) => gtscribe_punct::Model::from_bytes(&std::fs::read(&path).expect("read model"))
            .expect("load model"),
        None => gtscribe_punct::english(),
    };
    for line in std::io::stdin().lock().lines() {
        println!("{}", model.punctuate(&line.expect("read stdin")));
    }
}
