//! Live tests against Google. They send the bundled public JFK recording.
//! Run with: GTSCRIBE_LIVE=1 cargo test -p gtscribe-core --test live -- --nocapture --test-threads=1

use gtscribe_core::{recognize, Channel, Error, Options, StreamingSession};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const EXPECTED: &str =
    "and so my fellow Americans ask not what your country can do for you ask what you can do for your country";

fn live() -> bool {
    let on = std::env::var("GTSCRIBE_LIVE").is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped: set GTSCRIBE_LIVE=1 to send audio to Google");
    }
    on
}

fn pcm() -> Vec<u8> {
    let path = std::env::var("GTSCRIBE_FIXTURE")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/public-jfk.pcm").into());
    std::fs::read(path).unwrap()
}

fn opts() -> Options {
    Options { timeout: Some(Duration::from_secs(60)), ..Options::default() }
}

fn check_partials(partials: &[String]) {
    assert!(partials.len() > 5, "expected live partials, got {partials:?}");
    assert_eq!(partials.last().map(String::as_str), Some(EXPECTED));
    assert!(partials.windows(2).all(|w| w[0] != w[1]), "duplicates not suppressed");
}

#[test]
fn live_paced_file() {
    if !live() {
        return;
    }
    let mut partials = Vec::new();
    let t = Instant::now();
    let r = recognize(&pcm()[..], true, &opts(), |p| partials.push(p.to_owned())).unwrap();
    eprintln!("paced: {:?} in {:?}, {} partials", r.channel, t.elapsed(), partials.len());
    assert_eq!(r.text, EXPECTED);
    assert_eq!(r.channel, Channel::Down);
    assert!(t.elapsed() >= Duration::from_secs(10));
    check_partials(&partials);
}

#[test]
fn live_unpaced_file() {
    if !live() {
        return;
    }
    let t = Instant::now();
    let r = recognize(&pcm()[..], false, &opts(), |_| {}).unwrap();
    eprintln!("unpaced: {:?} in {:?}", r.channel, t.elapsed());
    assert_eq!(r.text, EXPECTED);
}

#[test]
fn live_streaming_session_realtime() {
    if !live() {
        return;
    }
    let partials = Arc::new(Mutex::new(Vec::new()));
    let p2 = partials.clone();
    let mut s = StreamingSession::start(opts(), move |p| p2.lock().unwrap().push(p.to_owned())).unwrap();
    let start = Instant::now();
    // Simulate a microphone: 50 ms buffers delivered in real time.
    for (i, chunk) in pcm().chunks(1600).enumerate() {
        let due = start + Duration::from_millis(50 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        s.write(chunk).unwrap();
    }
    let r = s.finish().unwrap();
    eprintln!("session: {:?} in {:?}", r.channel, start.elapsed());
    assert_eq!(r.text, EXPECTED);
    check_partials(&partials.lock().unwrap());
}

#[test]
fn live_cancel_mid_stream() {
    if !live() {
        return;
    }
    let o = opts();
    let token = o.cancel.clone();
    let got_partial = Arc::new(Mutex::new(None::<Instant>));
    let g2 = got_partial.clone();
    let late = Arc::new(Mutex::new(0u32));
    let l2 = late.clone();
    let t2 = token.clone();
    let r = recognize(&pcm()[..], true, &o, move |_| {
        if t2.is_cancelled() {
            *l2.lock().unwrap() += 1;
        }
        // Cancel from inside the first few partials' timeframe.
        let mut g = g2.lock().unwrap();
        if g.is_none() {
            *g = Some(Instant::now());
            let t3 = t2.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                t3.cancel();
            });
        }
    });
    let cancelled_after = got_partial.lock().unwrap().unwrap().elapsed();
    eprintln!("cancel: returned {:?} after first partial", cancelled_after);
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert!(cancelled_after < Duration::from_millis(1500), "{cancelled_after:?}");
    std::thread::sleep(Duration::from_millis(500));
    assert!(*late.lock().unwrap() <= 1, "callbacks continued after cancel");
}

#[test]
fn live_deadline() {
    if !live() {
        return;
    }
    let o = Options { timeout: Some(Duration::from_secs(3)), ..Options::default() };
    let t = Instant::now();
    let r = recognize(&pcm()[..], true, &o, |_| {});
    eprintln!("deadline: {:?} after {:?}", r.as_ref().err(), t.elapsed());
    assert!(matches!(r, Err(Error::Timeout(_))), "{r:?}");
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn live_silence_completes_with_empty_text() {
    if !live() {
        return;
    }
    let silence = vec![0u8; 32_000 * 2];
    let r = recognize(&silence[..], true, &opts(), |_| {}).unwrap();
    eprintln!("silence: {r:?}");
    assert_eq!(r.text, "");
}
