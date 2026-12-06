//! Throwaway: print the pauses the detector finds in PCM files.
fn main() {
    for path in std::env::args().skip(1) {
        let pcm = std::fs::read(&path).unwrap();
        let mut d = gtscribe_core::PauseDetector::new();
        let p: Vec<String> = d.push(&pcm).iter().map(|p| format!("{:.2}@{:.2}", p.length.as_secs_f32(), p.start.as_secs_f32())).collect();
        println!("{}\t{}\t{}", path.rsplit('/').next().unwrap(), p.len(), p.join(" "));
    }
}
