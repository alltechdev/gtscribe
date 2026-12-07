//! Live tests against Google. They send the bundled public JFK recording.
//! Run with: GTSCRIBE_LIVE=1 cargo test -p gtscribe-core --test live -- --nocapture --test-threads=1

use gtscribe_core::{recognize, Error, Options, StreamingSession};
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
    let path = std::env::var("GTSCRIBE_FIXTURE").unwrap_or_else(|_| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/public-jfk.pcm"
        )
        .into()
    });
    std::fs::read(path).unwrap()
}

fn opts() -> Options {
    Options {
        timeout: Some(Duration::from_secs(60)),
        ..Options::default()
    }
}

fn check_partials(partials: &[String]) {
    assert!(
        partials.len() > 5,
        "expected live partials, got {partials:?}"
    );
    assert_eq!(partials.last().map(String::as_str), Some(EXPECTED));
    assert!(
        partials.windows(2).all(|w| w[0] != w[1]),
        "duplicates not suppressed"
    );
}

#[test]
fn live_paced_file() {
    if !live() {
        return;
    }
    let mut partials = Vec::new();
    let t = Instant::now();
    let r = recognize(&pcm()[..], true, &opts(), |p| partials.push(p.to_owned())).unwrap();
    eprintln!(
        "paced: {:?} in {:?}, {} partials",
        r.channel,
        t.elapsed(),
        partials.len()
    );
    assert_eq!(r.text, EXPECTED);
    // Usually `/down`; with silence after the speech the service has been
    // seen to put the whole result on `/up` instead. Either is complete.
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
    let mut s =
        StreamingSession::start(opts(), move |p| p2.lock().unwrap().push(p.to_owned())).unwrap();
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

/// One real-time session cancelled half a second after its first partial.
/// `None` when the session delivered nothing until its very end (a session
/// that never streamed: the result then arrives complete, with its
/// partials, before the cancel is due), so there was nothing to cancel.
fn cancel_once() -> Option<()> {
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
    if r.is_ok() && cancelled_after < Duration::from_millis(450) {
        eprintln!("cancel: the session delivered nothing until it ended; trying again");
        return None;
    }
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    assert!(
        cancelled_after < Duration::from_millis(1500),
        "{cancelled_after:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        *late.lock().unwrap() <= 1,
        "callbacks continued after cancel"
    );
    Some(())
}

#[test]
fn live_cancel_mid_stream() {
    if !live() {
        return;
    }
    // Some sessions hold every result back to the end (seen on a CI
    // runner three times in a row); those prove nothing about cancelling.
    assert!(
        (0..6).any(|_| cancel_once().is_some()),
        "no session streamed partials in six tries"
    );
}

#[test]
fn live_deadline() {
    if !live() {
        return;
    }
    let o = Options {
        timeout: Some(Duration::from_secs(3)),
        ..Options::default()
    };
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

fn repeated(times: usize, gap_seconds: usize) -> (Vec<u8>, String) {
    let one = pcm();
    let mut audio = Vec::new();
    for i in 0..times {
        if i > 0 {
            audio.extend(std::iter::repeat_n(0u8, 32_000 * gap_seconds));
        }
        audio.extend_from_slice(&one);
    }
    (audio, vec![EXPECTED; times].join(" "))
}

#[test]
fn live_no_audio_at_all() {
    if !live() {
        return;
    }
    let r = recognize(&[][..], false, &opts(), |_| {});
    eprintln!("no audio: {r:?}");
    assert_eq!(r.unwrap().text, "");
}

#[test]
fn live_very_short_audio() {
    if !live() {
        return;
    }
    let audio = pcm();
    for ms in [20usize, 100, 300] {
        // A slice from inside the speech, so it is not just silence.
        let clip = &audio[64_000..64_000 + ms * 32];
        let r = recognize(clip, true, &opts(), |_| {});
        eprintln!("{ms} ms: {r:?}");
        assert!(r.is_ok(), "{ms} ms: {r:?}");
    }
}

#[test]
fn live_longer_than_30_and_60_seconds() {
    if !live() {
        return;
    }
    for times in [3usize, 6] {
        let (audio, expected) = repeated(times, 0);
        let o = Options {
            timeout: Some(Duration::from_secs(180)),
            ..Options::default()
        };
        let t = Instant::now();
        let mut partials = 0;
        let r = recognize(&audio[..], true, &o, |_| partials += 1).unwrap();
        eprintln!(
            "{} s of audio: {:?}, {partials} partials: {}",
            audio.len() / 32_000,
            t.elapsed(),
            r.text
        );
        // The recognizer may hear a word differently at a splice, so check
        // that the whole length came back, not every word.
        let (got, want) = (
            r.text.split_whitespace().count(),
            expected.split_whitespace().count(),
        );
        assert!(
            got.abs_diff(want) <= 2,
            "{got} words, expected about {want}"
        );
        assert!(r.text.starts_with(EXPECTED));
        assert!(r.text.ends_with("what you can do for your country"));
        assert!(t.elapsed() >= Duration::from_secs(audio.len() as u64 / 32_000));
    }
}

#[test]
fn live_long_silence_in_the_middle_of_speech() {
    if !live() {
        return;
    }
    let (audio, expected) = repeated(2, 8);
    let r = recognize(&audio[..], true, &opts(), |_| {}).unwrap();
    eprintln!("8 s gap: {:?}", r.text);
    assert_eq!(r.text, expected);
}

#[test]
fn live_many_sessions_back_to_back() {
    if !live() {
        return;
    }
    let audio = pcm();
    let o = Options {
        retries: 0,
        ..opts()
    };
    let mut dropped = 0;
    for i in 0..30 {
        match recognize(&audio[..], false, &o, |_| {}) {
            Ok(r) => assert_eq!(r.text, EXPECTED, "session {i}"),
            Err(e) => {
                eprintln!("session {i}: {e}");
                dropped += 1;
            }
        }
    }
    eprintln!("back to back without retry: {dropped} of 30 dropped");
    // With the default retry every one of them must succeed.
    for i in 0..30 {
        assert_eq!(
            recognize(&audio[..], false, &opts(), |_| {}).unwrap().text,
            EXPECTED,
            "retry session {i}"
        );
    }
}

/// Whether Google lets later sessions resume the TLS session (no
/// certificate verification). Reported, not required: it is the server's
/// choice, and a proxy in between can hide it.
#[test]
fn live_tls_resumption_between_sessions() {
    if !live() {
        return;
    }
    let audio = pcm();
    let mut seen = Vec::new();
    for i in 0..5 {
        let capture = std::sync::Arc::new(std::sync::Mutex::new(gtscribe_core::Capture::default()));
        let o = Options {
            capture: Some(capture.clone()),
            ..opts()
        };
        // A network hiccup on a CI runner is not what this test is about:
        // the session is tried again.
        let text = (0..3)
            .find_map(|_| match recognize(&audio[..], false, &o, |_| {}) {
                Ok(t) => Some(t.text),
                Err(e) => {
                    eprintln!("session {i}: {e}; again");
                    None
                }
            })
            .expect("a session in three tries");
        assert_eq!(text, EXPECTED, "session {i}");
        let c = capture.lock().unwrap();
        seen.push((c.down_tls_resumed, c.up_tls_resumed));
    }
    eprintln!("TLS resumed (down, up) per session: {seen:?}");
    assert!(
        seen.iter().all(|(d, u)| d.is_some() && u.is_some()),
        "every connection is TLS"
    );
}

/// Pre-connect takes the connection set-up out of the session. Reports how
/// long opening the pair takes (the time a session saves) and whole-session
/// times with and without it. Other live tests run at the same time and may
/// take the pre-opened pair, so only correctness is required.
#[test]
fn live_preconnect() {
    if !live() {
        return;
    }
    let audio = pcm();
    let (mut with, mut without, mut opening, mut used) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for i in 0..4 {
        let capture = std::sync::Arc::new(std::sync::Mutex::new(gtscribe_core::Capture::default()));
        let o = Options {
            capture: Some(capture.clone()),
            ..opts()
        };
        let start = Instant::now();
        assert_eq!(
            recognize(&audio[..], false, &o, |_| {}).unwrap().text,
            EXPECTED,
            "round {i} without"
        );
        without.push(start.elapsed().as_millis());
        let start = Instant::now();
        gtscribe_core::preconnect(&o).unwrap();
        opening.push(start.elapsed().as_millis());
        let start = Instant::now();
        assert_eq!(
            recognize(&audio[..], false, &o, |_| {}).unwrap().text,
            EXPECTED,
            "round {i} with"
        );
        with.push(start.elapsed().as_millis());
        let c = capture.lock().unwrap();
        used.push((c.down_preconnected, c.up_preconnected));
    }
    eprintln!("preconnect: opening the pair took {opening:?} ms; sessions without {without:?} ms, with {with:?} ms; pre-opened pair used (down, up): {used:?}");
}

#[test]
fn live_slow_uplink_half_real_time() {
    if !live() {
        return;
    }
    // Audio arrives at half speed, as on a congested connection.
    let audio = pcm();
    let mut s = StreamingSession::start(opts(), |_| {}).unwrap();
    let start = Instant::now();
    for (i, chunk) in audio.chunks(3200).enumerate() {
        let due = start + Duration::from_millis(200 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        s.write(chunk).unwrap();
    }
    let r = s.finish().unwrap();
    eprintln!("half speed: {:?} in {:?}", r.text, start.elapsed());
    assert_eq!(r.text, EXPECTED);
}

#[test]
fn live_one_big_write_then_finish() {
    if !live() {
        return;
    }
    let mut s = StreamingSession::start(opts(), |_| {}).unwrap();
    s.write(&pcm()).unwrap();
    assert_eq!(s.finish().unwrap().text, EXPECTED);
}

#[test]
fn live_end_of_speech_detection_stops_the_session() {
    if !live() {
        return;
    }
    // A microphone that keeps running after the speaker stops: the
    // recording, then silence for as long as the app keeps listening.
    let audio = pcm();
    let mut s = StreamingSession::start(opts(), |_| {}).unwrap();
    s.detect_end_of_speech(Duration::from_secs(2));
    let start = Instant::now();
    let silence = vec![0u8; 1600];
    let mut i = 0usize;
    while !s.speech_ended() {
        let due = start + Duration::from_millis(50 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let chunk = audio.chunks(1600).nth(i).unwrap_or(&silence);
        s.write(chunk).unwrap();
        i += 1;
        assert!(i < 20 * 40, "end of speech never detected");
    }
    let detected = start.elapsed();
    let r = s.finish().unwrap();
    eprintln!(
        "end of speech detected at {detected:?}, final at {:?}",
        start.elapsed()
    );
    assert_eq!(r.text, EXPECTED);
    // The recording is 11 s; detection needs 2 s of quiet after the speech.
    assert!(
        detected > Duration::from_secs(12) && detected < Duration::from_millis(13_500),
        "{detected:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(16));
}

#[test]
fn live_long_leading_silence_does_not_trigger_a_restart() {
    if !live() {
        return;
    }
    // Eight seconds of silence before the speech: /down must still answer in
    // time, so the session is not mistaken for a lost one.
    let mut audio = vec![0u8; 32_000 * 8];
    audio.extend(pcm());
    let capture = Arc::new(Mutex::new(gtscribe_core::Capture::default()));
    let o = Options {
        capture: Some(capture.clone()),
        ..opts()
    };
    let r = recognize(&audio[..], true, &o, |_| {}).unwrap();
    assert_eq!(r.text, EXPECTED);
    let c = capture.lock().unwrap();
    assert_eq!(
        c.attempts, 1,
        "a healthy session was restarted: {:?}",
        c.retried_after
    );
}

/// A CONNECT proxy on this machine whose tunnels can all be cut at once:
/// a network that goes away in the middle of a session. Where the
/// environment names a proxy, tunnels go on through that one.
struct CuttingProxy {
    url: String,
    tunnels: Arc<Mutex<Vec<std::net::TcpStream>>>,
    /// Tunnels opened before this many had been opened deliver nothing
    /// more to the client, though they stay open and take what it sends.
    muted_before: Arc<std::sync::atomic::AtomicUsize>,
    opened: Arc<std::sync::atomic::AtomicUsize>,
    /// No tunnel can be opened before this moment.
    away_until: Arc<Mutex<Option<Instant>>>,
}

impl CuttingProxy {
    fn start() -> Self {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        let outer = std::env::var("HTTPS_PROXY")
            .or_else(|_| std::env::var("https_proxy"))
            .ok()
            .filter(|u| !u.is_empty());
        // user:pass@ of the outer proxy, so that the client sends it and
        // the request can be passed on as it is.
        let (userinfo, outer_addr) = match &outer {
            Some(u) => {
                let rest = u.split("://").nth(1).unwrap_or(u).trim_end_matches('/');
                match rest.rsplit_once('@') {
                    Some((user, addr)) => (format!("{user}@"), Some(addr.to_owned())),
                    None => (String::new(), Some(rest.to_owned())),
                }
            }
            None => (String::new(), None),
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{userinfo}127.0.0.1:{}",
            listener.local_addr().unwrap().port()
        );
        let tunnels = Arc::new(Mutex::new(Vec::new()));
        let list = tunnels.clone();
        let muted_before = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let opened = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (muted, count) = (muted_before.clone(), opened.clone());
        let away_until = Arc::new(Mutex::new(None::<Instant>));
        let away = away_until.clone();
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let (list, outer_addr) = (list.clone(), outer_addr.clone());
                let muted = muted.clone();
                if away
                    .lock()
                    .unwrap()
                    .is_some_and(|until| Instant::now() < until)
                {
                    continue; // closed at once: no network
                }
                let number = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut client = client;
                    let mut head = Vec::new();
                    let mut byte = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") {
                        if client.read(&mut byte).unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(byte[0]);
                    }
                    let target = String::from_utf8_lossy(&head)
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .to_owned();
                    let Ok(mut server) =
                        TcpStream::connect(outer_addr.as_deref().unwrap_or(&target))
                    else {
                        return;
                    };
                    let ok = if outer_addr.is_some() {
                        server.write_all(&head).is_ok()
                    } else {
                        client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").is_ok()
                    };
                    if !ok {
                        return;
                    }
                    list.lock().unwrap().push(client.try_clone().unwrap());
                    list.lock().unwrap().push(server.try_clone().unwrap());
                    let (mut c2, mut s2) =
                        (client.try_clone().unwrap(), server.try_clone().unwrap());
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut c2, &mut s2);
                        let _ = s2.shutdown(std::net::Shutdown::Both);
                    });
                    let mut buf = [0u8; 16 * 1024];
                    loop {
                        match server.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(_) if number < muted.load(std::sync::atomic::Ordering::SeqCst) => {}
                            Ok(n) => {
                                if client.write_all(&buf[..n]).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    let _ = client.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        CuttingProxy {
            url,
            tunnels,
            muted_before,
            opened,
            away_until,
        }
    }

    /// Nothing more comes back through the tunnels opened so far; they
    /// stay open. Later ones work.
    fn mute(&self) -> usize {
        let n = self.opened.load(std::sync::atomic::Ordering::SeqCst);
        self.muted_before
            .store(n, std::sync::atomic::Ordering::SeqCst);
        n
    }

    /// Close every tunnel and let none be opened for this long.
    fn away_for(&self, time: Duration) -> usize {
        *self.away_until.lock().unwrap() = Some(Instant::now() + time);
        self.cut()
    }

    /// Close every tunnel open now; later ones work again.
    fn cut(&self) -> usize {
        let mut tunnels = self.tunnels.lock().unwrap();
        for t in tunnels.iter() {
            let _ = t.shutdown(std::net::Shutdown::Both);
        }
        let n = tunnels.len() / 2;
        tunnels.clear();
        n
    }
}

/// The network goes away five seconds into a live session and comes back
/// at once: the session goes on in a new upstream session, the caller's
/// writes and `finish` succeed, and the text has both halves.
#[test]
fn live_session_survives_a_cut_connection() {
    if !live() {
        return;
    }
    let proxy = CuttingProxy::start();
    let mut o = opts();
    o.proxy = gtscribe_core::Proxy::Url(proxy.url.clone());
    let partials = Arc::new(Mutex::new(Vec::<String>::new()));
    let p2 = partials.clone();
    let mut s = StreamingSession::start(o, move |p| p2.lock().unwrap().push(p.to_owned())).unwrap();
    let start = Instant::now();
    let mut shown_at_cut = String::new();
    for (i, chunk) in pcm().chunks(1600).enumerate() {
        let due = start + Duration::from_millis(50 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        // Cut at 5 s, or once results have begun if the service is slow
        // to start (up to 8 s).
        let shown = partials.lock().unwrap().last().cloned().unwrap_or_default();
        if shown_at_cut.is_empty() && i >= 100 && (!shown.is_empty() || i == 160) {
            shown_at_cut = shown;
            let cut = proxy.cut();
            eprintln!(
                "cut {cut} tunnels at {:.1} s; shown so far: {shown_at_cut:?}",
                i as f64 / 20.0
            );
            assert!(cut >= 2, "both connections went through the proxy");
        }
        s.write(chunk).unwrap();
    }
    let r = s.finish().unwrap();
    eprintln!("after the cut: {:?} in {:?}", r.text, start.elapsed());
    let text = r.text.to_lowercase();
    assert!(
        text.starts_with(&shown_at_cut.to_lowercase()),
        "what was shown stays"
    );
    assert!(text.ends_with("for your country"), "{text}");
    let expected: Vec<&str> = EXPECTED.split_whitespace().collect();
    let heard = text.split_whitespace().count();
    assert!(
        heard + 3 >= expected.len() && heard <= expected.len() + 3,
        "{heard} words: {text}"
    );
}

/// Five seconds into a live session nothing comes back any more, though
/// the connections stay open and take the audio (seen once in a 330 s run:
/// no result for 86 s, no error). After ten seconds without progress
/// while the speaker goes on, a new upstream session takes over from the
/// audio not covered; the text has what was said in between.
#[test]
fn live_session_survives_results_that_stop() {
    if !live() {
        return;
    }
    let proxy = CuttingProxy::start();
    let mut o = opts();
    o.proxy = gtscribe_core::Proxy::Url(proxy.url.clone());
    let partials = Arc::new(Mutex::new(Vec::<(f64, String)>::new()));
    let p2 = partials.clone();
    let start = Instant::now();
    let mut s = StreamingSession::start(o, move |p| {
        p2.lock()
            .unwrap()
            .push((start.elapsed().as_secs_f64(), p.to_owned()))
    })
    .unwrap();
    let twice = [pcm(), pcm()].concat();
    let begun = Instant::now();
    let mut muted_at = 0.0;
    for (i, chunk) in twice.chunks(1600).enumerate() {
        let due = begun + Duration::from_millis(50 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if i == 100 {
            eprintln!("muted {} tunnels at 5.0 s", proxy.mute());
            muted_at = start.elapsed().as_secs_f64();
        }
        s.write(chunk).unwrap();
    }
    let r = s.finish().unwrap();
    let partials = partials.lock().unwrap();
    // Progress is counted from the last result before the mute, or from the
    // start when none had come yet (the service is sometimes slow to start).
    let last = partials
        .iter()
        .map(|p| p.0)
        .filter(|&t| t <= muted_at)
        .fold(0.0, f64::max);
    let next = partials
        .iter()
        .map(|p| p.0)
        .find(|&t| t > muted_at)
        .unwrap_or(f64::INFINITY);
    eprintln!(
        "after results stopped: {:?} in {:?}; last result before the mute at {last:.1} s, next at {next:.1} s",
        r.text,
        begun.elapsed()
    );
    let text = r.text.to_lowercase();
    let heard = text.split_whitespace().count();
    assert!((40..=48).contains(&heard), "{heard} words: {text}");
    assert_eq!(text.matches("for your country").count(), 2, "{text}");
    assert!(
        next - last > 9.0,
        "taken over only after ten seconds without progress: {last:.1} s to {next:.1} s"
    );
    assert!(
        next - muted_at < 20.0,
        "the new session catches up soon after: muted at {muted_at:.1} s, next result at {next:.1} s"
    );
}

/// The network is gone for four seconds in the middle of a live session
/// (as while a phone changes networks): connections cut, none to be had.
/// The session keeps the audio, keeps trying, and goes on when the
/// network is back; the text has what was said meanwhile.
#[test]
fn live_session_survives_four_seconds_without_network() {
    if !live() {
        return;
    }
    let proxy = CuttingProxy::start();
    let mut o = opts();
    o.proxy = gtscribe_core::Proxy::Url(proxy.url.clone());
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    let twice = [pcm(), pcm()].concat();
    let begun = Instant::now();
    for (i, chunk) in twice.chunks(1600).enumerate() {
        let due = begun + Duration::from_millis(50 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if i == 100 {
            eprintln!(
                "network away for 4 s at 5.0 s ({} tunnels cut)",
                proxy.away_for(Duration::from_secs(4))
            );
        }
        s.write(chunk).unwrap();
    }
    let sessions = s.upstream_sessions();
    let r = s.finish().unwrap();
    eprintln!(
        "after 4 s without network: {sessions} upstream sessions, {:?} in {:?}",
        r.text,
        begun.elapsed()
    );
    let text = r.text.to_lowercase();
    let heard = text.split_whitespace().count();
    assert!((40..=48).contains(&heard), "{heard} words: {text}");
    assert_eq!(text.matches("for your country").count(), 2, "{text}");
    assert!(
        sessions >= 3,
        "at least one attempt failed while the network was away"
    );
}
