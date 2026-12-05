//! Format raw transcripts from standard input, one per line, as
//! `auto_format` does.
//!
//!   echo "what time is it i think we should leave now" | cargo run -p gtscribe-auto --example format
use std::io::{BufRead, Write};

fn main() {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in std::io::stdin().lock().lines() {
        let _ = writeln!(
            out,
            "{}",
            gtscribe_auto::auto_format(&line.expect("read standard input"))
        );
    }
}
