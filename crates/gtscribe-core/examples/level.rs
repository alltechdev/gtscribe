//! Apply `gtscribe_core::Leveler` to raw PCM files, as a session would to
//! the audio it is given: to hear what it does, or to measure it.
//!
//!   cargo run --release -p gtscribe-core --example level -- [--allowed DB] [--window SECONDS] in.pcm out.pcm [in2.pcm out2.pcm ...]
//!
//! Audio is fed in pieces of 100 ms, as a microphone delivers it.

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // For measurements: `--allowed DB` (how far speech may fall below the
    // loudest before it is raised) and `--window SECONDS` (of speech, over
    // which its level now is taken).
    let mut value = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        let v: f32 = args.get(at + 1)?.parse().ok()?;
        args.drain(at..at + 2);
        Some(v)
    };
    let allowed = value("--allowed");
    let window = value("--window");
    if args.is_empty() || args.len() % 2 != 0 {
        eprintln!("usage: level [--allowed DB] [--window SECONDS] <in.pcm> <out.pcm> [more pairs]");
        std::process::exit(2);
    }
    for pair in args.chunks(2) {
        let pcm = std::fs::read(&pair[0]).expect("read PCM");
        let mut leveler = match (allowed, window) {
            (None, None) => gtscribe_core::Leveler::new(),
            (db, seconds) => gtscribe_core::Leveler::with(
                10f32.powf(-db.unwrap_or(6.0) / 20.0),
                (seconds.unwrap_or(0.8) / 0.02).round() as usize,
            ),
        };
        let mut out = Vec::with_capacity(pcm.len());
        for piece in pcm.chunks(3200) {
            out.extend(leveler.process(piece));
        }
        std::fs::write(&pair[1], out).expect("write PCM");
    }
}
