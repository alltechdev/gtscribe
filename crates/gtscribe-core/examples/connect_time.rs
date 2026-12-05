//! How long connection set-up takes: both connections of a session opened
//! by `preconnect`, timed, then used up by an empty session so the next
//! round opens new ones. The first round has full TLS handshakes, later
//! rounds resume the TLS session.
//!
//!     cargo run --release -p gtscribe-core --example connect_time -- 20

use std::time::Instant;

fn main() {
    let rounds: usize = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(10);
    let options = gtscribe_core::Options::default();
    let mut resumed = Vec::new();
    for round in 0..rounds {
        let started = Instant::now();
        if let Err(e) = gtscribe_core::preconnect(&options) {
            eprintln!("round {round}: {e}");
            continue;
        }
        let took = started.elapsed().as_secs_f64();
        if round == 0 {
            println!("full handshakes: {took:.3} s");
        } else {
            resumed.push(took);
        }
        if let Err(e) = gtscribe_core::recognize(std::io::empty(), false, &options, |_| {}) {
            eprintln!("round {round}: session: {e}");
        }
    }
    resumed.sort_by(f64::total_cmp);
    if let (Some(first), Some(last)) = (resumed.first(), resumed.last()) {
        println!(
            "resumed ({}): fastest {first:.3} s, median {:.3} s, slowest {last:.3} s",
            resumed.len(),
            resumed[resumed.len() / 2]
        );
    }
}
