//! Transcribe a file: WAV of any usual kind, or raw PCM (the README example).
//!
//!     cargo run --release -p gtscribe-core --example file -- in.wav

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = gtscribe_core::Audio::new(std::fs::File::open(std::env::args().nth(1).unwrap())?);
    let text = gtscribe_core::recognize(file, false, &Default::default(), |_| {})?.text;
    println!("{text}");
    Ok(())
}
