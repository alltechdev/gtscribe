//! Throwaway: replay a bench result's partials with the audio's pauses.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let pcm = std::fs::read(&a[1]).unwrap();
    let line = std::fs::read_to_string(&a[2]).unwrap();
    let line = line.lines().find(|l| l.contains(&a[3])).unwrap().to_owned();
    let mut live = gtscribe_auto::LivePunctuator::new();
    let mut detector = gtscribe_core::PauseDetector::new();
    for p in detector.push(&pcm) {
        eprintln!("pause {:.2} s ending {:.2}", p.length.as_secs_f32(), (p.start + p.length).as_secs_f64());
        live.pause_at(p.length.as_secs_f32(), (p.start + p.length).as_secs_f64());
    }
    // partial_times: [[t, "text", reach], ...]
    let at = line.find("\"partial_times\": [[").unwrap();
    let mut rest = &line[at + 18..];
    let mut last = String::new();
    while let Some(q) = rest.find(", \"") {
        let after = &rest[q + 3..];
        let end = after.find("\", ").unwrap();
        let text = &after[..end];
        let tail = &after[end + 3..];
        let stop = tail.find(']').unwrap();
        let reach: f64 = tail[..stop].parse().unwrap();
        let shown = live.partial_at(text, reach);
        if a.len() > 4 { eprintln!("{reach:.2} {shown}"); }
        last = text.to_owned();
        rest = &tail[stop..];
        if !rest.starts_with("], [") { break; }
    }
    println!("{}", live.finish(&last));
}
