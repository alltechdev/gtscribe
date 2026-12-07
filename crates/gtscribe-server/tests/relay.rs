//! The relay end to end over real sockets, with a real WebSocket client.
//! Live parts need GTSCRIBE_LIVE=1 (they send the public JFK recording).

use gtscribe_server::{serve, ws, Config};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

const EXPECTED: &str =
    "and so my fellow Americans ask not what your country can do for you ask what you can do for your country";

fn start(config: Config) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || serve(listener, config));
    port
}

fn http(port: u16, request: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

#[derive(Debug)]
struct Client {
    reader: BufReader<TcpStream>,
}

impl Read for Client {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.reader.read(b)
    }
}
impl Write for Client {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.reader.get_mut().write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn upgrade(port: u16, origin: Option<&str>) -> Result<Client, String> {
    upgrade_at(port, "", origin)
}

/// Upgrade on `/ws` followed by `query` (empty, or `?locale=...`).
fn upgrade_at(port: u16, query: &str, origin: Option<&str>) -> Result<Client, String> {
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
    let mut reader = BufReader::new(s);
    let origin = origin
        .map(|o| format!("Origin: {o}\r\n"))
        .unwrap_or_default();
    write!(
        reader.get_mut(),
        "GET /ws{query} HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{origin}\r\n"
    )
    .unwrap();
    let mut head = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    if head.starts_with("HTTP/1.1 101")
        && head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
    {
        Ok(Client { reader })
    } else {
        Err(head)
    }
}

#[test]
fn pages_health_and_errors() {
    let port = start(Config::default());
    assert!(http(port, "GET /health HTTP/1.1\r\n\r\n").ends_with("ok\n"));
    let page = http(port, "GET / HTTP/1.1\r\n\r\n");
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("<title>gtscribe test page</title>"));
    assert!(http(port, "GET /gtscribe.js HTTP/1.1\r\n\r\n")
        .contains("root.Gtscribe = { start, transcribeFile }"));
    assert!(http(port, "GET /nope HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404"));
    assert!(http(port, "POST / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 405"));
    assert!(http(port, "GET /ws HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400"));
    assert_eq!(
        http(port, "garbage\r\n\r\n").len(),
        http(port, "garbage\r\n\r\n").len()
    );
}

#[test]
fn origin_allow_list() {
    let port = start(Config {
        allowed_origins: vec!["https://forum.example".into()],
        ..Config::default()
    });
    assert!(upgrade(port, Some("https://evil.example"))
        .unwrap_err()
        .starts_with("HTTP/1.1 403"));
    assert!(upgrade(port, None).unwrap_err().starts_with("HTTP/1.1 403"));
    let mut ok = upgrade(port, Some("https://forum.example")).unwrap();
    ws::write_text(&mut ok, "cancel", true).unwrap();
}

#[test]
fn session_limit_and_release() {
    let port = start(Config {
        max_sessions: 1,
        ..Config::default()
    });
    let mut first = upgrade(port, None).unwrap();
    assert!(upgrade(port, None).unwrap_err().starts_with("HTTP/1.1 503"));
    ws::write_text(&mut first, "cancel", true).unwrap();
    drop(first);
    let t = Instant::now();
    loop {
        match upgrade(port, None) {
            Ok(mut c) => {
                ws::write_text(&mut c, "cancel", true).unwrap();
                break;
            }
            Err(_) if t.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(e) => panic!("slot never released: {e}"),
        }
    }
}

fn live() -> bool {
    std::env::var("GTSCRIBE_LIVE").is_ok_and(|v| v == "1")
}

fn pcm() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/public-jfk.pcm"
    ))
    .unwrap()
}

fn run_session(port: u16, realtime: bool) -> (Vec<String>, String) {
    run_session_at(port, "", realtime)
}

fn run_session_at(port: u16, query: &str, realtime: bool) -> (Vec<String>, String) {
    let mut c = upgrade_at(port, query, None).unwrap();
    let start = Instant::now();
    for (i, chunk) in pcm().chunks(1600).enumerate() {
        if realtime {
            let due = start + Duration::from_millis(50 * i as u64);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        ws::write_frame(&mut c, 0x2, chunk, true).unwrap();
    }
    ws::write_text(&mut c, "finish", true).unwrap();
    let mut records = Vec::new();
    loop {
        match ws::read_message(&mut c, false).unwrap() {
            ws::Message::Text(t) => {
                let last = t.contains("\"type\":\"final\"") || t.contains("\"type\":\"error\"");
                records.push(t);
                if last {
                    break;
                }
            }
            ws::Message::Close => break,
            ws::Message::Binary(_) => panic!("unexpected binary"),
        }
    }
    let last = records.pop().unwrap();
    (records, last)
}

#[test]
fn live_browser_style_session_in_real_time() {
    if !live() {
        return;
    }
    let port = start(Config::default());
    let (partials, last) = run_session(port, true);
    eprintln!("{} partials, final: {last}", partials.len());
    // The service also gives its confidence, which follows the text.
    assert!(
        last.starts_with(&format!(
            "{{\"type\":\"final\",\"text\":\"{EXPECTED}\",\"confidence\":0."
        )),
        "{last}"
    );
    assert!(partials.len() > 5);
    // Each says how far into the audio it reaches, further every time.
    let reaches: Vec<f64> = partials
        .iter()
        .filter_map(|p| p.split("\"audio_seconds\":").nth(1))
        .filter_map(|rest| rest.trim_end_matches('}').parse().ok())
        .collect();
    assert_eq!(reaches.len(), partials.len(), "{partials:?}");
    assert!(
        reaches.windows(2).all(|w| w[0] <= w[1]) && reaches[reaches.len() - 1] > 9.0,
        "{reaches:?}"
    );
    assert!(partials
        .iter()
        .all(|p| p.starts_with("{\"type\":\"partial\",\"text\":\"")));
}

#[test]
fn live_formatted_results_and_parallel_clients() {
    if !live() {
        return;
    }
    let port = start(Config {
        format: true,
        ..Config::default()
    });
    let clients: Vec<_> = (0..3)
        .map(|_| std::thread::spawn(move || run_session(port, false)))
        .collect();
    for c in clients {
        let (_, last) = c.join().unwrap();
        assert!(
            last.contains(&format!("\"raw_text\":\"{EXPECTED}\"")),
            "{last}"
        );
        assert!(
            last.contains("\"text\":\"And so my fellow Americans"),
            "{last}"
        );
    }
}

#[test]
fn live_client_disconnect_cancels_upstream() {
    if !live() {
        return;
    }
    let port = start(Config {
        max_sessions: 1,
        ..Config::default()
    });
    let mut c = upgrade(port, None).unwrap();
    ws::write_frame(&mut c, 0x2, &pcm()[..64_000], true).unwrap();
    drop(c);
    // The slot must come back quickly, proving the upstream session ended.
    let t = Instant::now();
    loop {
        match upgrade(port, None) {
            Ok(mut c) => {
                ws::write_text(&mut c, "cancel", true).unwrap();
                break;
            }
            Err(_) if t.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(e) => panic!("session not released after disconnect: {e}"),
        }
    }
}

/// A session through the relay that outlasts one upstream session (here
/// made to continue after six seconds): the client sees one session, the
/// text of all of it, and positions that go on across the joins.
#[test]
fn live_relay_session_continues_in_new_upstream_sessions() {
    if !live() {
        return;
    }
    let mut config = Config {
        punctuate: true,
        ..Config::default()
    };
    config.upstream.continue_after = Some(Duration::from_secs(6));
    let port = start(config);
    let audio = [pcm(), pcm(), pcm()].concat();
    // A network hiccup on a CI runner ends the session with an error record
    // and the relay closes the socket; that is not what this test is about,
    // so the session is tried again.
    let session = || {
        let mut c = upgrade_at(port, "", None).unwrap();
        let start = Instant::now();
        for (i, chunk) in audio.chunks(1600).enumerate() {
            let due = start + Duration::from_millis(50 * i as u64);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            if ws::write_frame(&mut c, 0x2, chunk, true).is_err() {
                break;
            }
        }
        let _ = ws::write_text(&mut c, "finish", true);
        let mut records = Vec::new();
        while let Ok(m) = ws::read_message(&mut c, false) {
            match m {
                ws::Message::Text(t) => {
                    let last = t.contains("\"type\":\"final\"") || t.contains("\"type\":\"error\"");
                    records.push(t);
                    if last {
                        break;
                    }
                }
                ws::Message::Close => break,
                ws::Message::Binary(_) => panic!("unexpected binary"),
            }
        }
        records
    };
    let mut records = (0..3)
        .find_map(|i| {
            let r = session();
            match r.last() {
                Some(l) if l.starts_with("{\"type\":\"final\"") => Some(r),
                l => {
                    eprintln!("try {i}: {l:?}; again");
                    None
                }
            }
        })
        .expect("a session in three tries");
    let last = records.pop().unwrap();
    eprintln!("{} partials over 33 s, final: {last}", records.len());
    assert!(last.starts_with("{\"type\":\"final\""), "{last}");
    let raw = last
        .split("\"raw_text\":\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .unwrap();
    let words = raw.split_whitespace().count();
    assert!((62..=68).contains(&words), "{words} words: {raw}");
    assert_eq!(raw.matches("for your country").count(), 3, "{raw}");
    // Positions never go back, and reach the end of the 33 s: they count
    // from the session's beginning in every upstream session.
    let reaches: Vec<f64> = records
        .iter()
        .filter_map(|p| p.split("\"audio_seconds\":").nth(1))
        .filter_map(|rest| rest.trim_end_matches('}').parse().ok())
        .collect();
    assert!(
        reaches.windows(2).all(|w| w[0] <= w[1] + 0.01),
        "{reaches:?}"
    );
    assert!(reaches.last().is_some_and(|r| *r > 30.0), "{reaches:?}");
    // The count of settled words goes on as well.
    let settled: Vec<usize> = records
        .iter()
        .filter_map(|p| p.split("\"settled_words\":").nth(1))
        .filter_map(|rest| rest.split([',', '}']).next().and_then(|n| n.parse().ok()))
        .collect();
    assert!(settled.last().is_some_and(|n| *n > 55), "{settled:?}");
}

#[test]
fn live_punctuated_final_result() {
    if !live() {
        return;
    }
    let port = start(Config {
        punctuate: true,
        ..Config::default()
    });
    let (partials, last) = run_session(port, false);
    eprintln!("punctuated: {last}");
    // Partials and the final result are punctuated and still carry the
    // raw words.
    assert!(partials.iter().all(|p| p.contains("\"raw_text\":")));
    assert!(
        last.contains(&format!("\"raw_text\":\"{EXPECTED}\"")),
        "{last}"
    );
    assert!(
        last.contains("for your country.\",\"confidence\":0."),
        "{last}"
    );
    // Sent much faster than spoken, and still with the mark the pause
    // after "Americans" gives (1.16 s: a sentence end, or a comma if the
    // voice says so).
    assert!(
        last.contains("\"text\":\"And so my fellow Americans, ask not")
            || last.contains("\"text\":\"And so my fellow Americans. Ask not"),
        "{last}"
    );
}

#[test]
fn live_punctuation_uses_pauses_when_audio_arrives_as_spoken() {
    if !live() {
        return;
    }
    let port = start(Config {
        punctuate: true,
        ..Config::default()
    });
    let (_, last) = run_session(port, true);
    eprintln!("punctuated with pauses: {last}");
    // The speaker pauses after "Americans": a mark there, placed by where
    // the pause is in the audio.
    assert!(
        last.contains(&format!("\"raw_text\":\"{EXPECTED}\"")),
        "{last}"
    );
    assert!(
        last.contains("my fellow Americans, ask not")
            || last.contains("my fellow Americans. Ask not"),
        "{last}"
    );
    assert!(
        last.contains("for your country.\",\"confidence\":0."),
        "{last}"
    );
}

#[test]
fn live_auto_stop_finishes_without_being_asked() {
    if !live() {
        return;
    }
    // The page keeps sending (silence) after the speaker stops and never
    // sends "finish": the relay must deliver the final result by itself.
    let port = start(Config {
        auto_stop_seconds: 2.0,
        ..Config::default()
    });
    let mut c = upgrade(port, None).unwrap();
    let audio = pcm();
    let silence = vec![0u8; 1600];
    let start = Instant::now();
    let reader = {
        let mut clone = Client {
            reader: BufReader::new(c.reader.get_ref().try_clone().unwrap()),
        };
        std::thread::spawn(move || loop {
            match ws::read_message(&mut clone, false) {
                Ok(ws::Message::Text(t)) if t.contains("\"type\":\"final\"") => {
                    break Some((t, Instant::now()))
                }
                Ok(ws::Message::Text(_)) => {}
                _ => break None,
            }
        })
    };
    let mut i = 0usize;
    while !reader.is_finished() && start.elapsed() < Duration::from_secs(25) {
        let due = start + Duration::from_millis(50 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let chunk = audio.chunks(1600).nth(i).unwrap_or(&silence);
        if ws::write_frame(&mut c, 0x2, chunk, true).is_err() {
            break;
        }
        i += 1;
    }
    let (last, at) = reader.join().unwrap().expect("no final result arrived");
    let took = at.duration_since(start);
    eprintln!("auto-stop final after {took:?}: {last}");
    // The service also gives its confidence, which follows the text.
    assert!(
        last.starts_with(&format!(
            "{{\"type\":\"final\",\"text\":\"{EXPECTED}\",\"confidence\":0."
        )),
        "{last}"
    );
    assert!(
        took > Duration::from_secs(12) && took < Duration::from_secs(15),
        "{took:?}"
    );
}

fn blob(n: u64, b: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    gtscribe_core::wire::put_blob(&mut v, n, b);
    v
}

fn partial_event(text: &str) -> Vec<u8> {
    gtscribe_core::wire::frame(&blob(
        1_253_625,
        &blob(1, &blob(4, &blob(1, &blob(1, text.as_bytes())))),
    ))
    .unwrap()
}

fn final_event(text: &str) -> Vec<u8> {
    let mut message = blob(
        1_253_625,
        &blob(1, &blob(3, &blob(3, &blob(1, text.as_bytes())))),
    );
    gtscribe_core::wire::put_integer(&mut message, 1, 1);
    gtscribe_core::wire::frame(&message).unwrap()
}

/// A fake upstream that sends one partial on `/down` and then stalls: the
/// connection stays open and the final result never comes.
fn stalling_upstream(partial: &str) -> gtscribe_core::Options {
    scripted_upstream(partial_event(partial), false)
}

/// A fake upstream that answers `/down` with `body`, then completes the
/// response (`finish`) or holds it open.
fn scripted_upstream(event: Vec<u8>, finish: bool) -> gtscribe_core::Options {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for sock in listener.incoming().take(2).flatten() {
            let event = event.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(sock.try_clone().unwrap());
                let mut first = String::new();
                let _ = r.read_line(&mut first);
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let mut w = sock;
                if first.contains("/down?") {
                    let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
                    out.extend(format!("{:x}\r\n", event.len()).as_bytes());
                    out.extend(&event);
                    out.extend(b"\r\n");
                    if finish {
                        out.extend(b"0\r\n\r\n");
                    }
                    let _ = w.write_all(&out);
                    if finish {
                        return;
                    }
                }
                if finish {
                    // /up: read the chunked upload to its end, answer empty.
                    loop {
                        let mut size = String::new();
                        if r.read_line(&mut size).unwrap_or(0) == 0 {
                            return;
                        }
                        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
                        let mut data = vec![0u8; n + 2];
                        if r.read_exact(&mut data).is_err() || n == 0 {
                            break;
                        }
                    }
                    let _ = w.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                    return;
                }
                // Hold the connection open, never finishing the response.
                let mut sink = [0u8; 4096];
                while r.read(&mut sink).unwrap_or(0) > 0 {}
                std::thread::sleep(Duration::from_secs(10));
            });
        }
    });
    gtscribe_core::Options {
        endpoint: gtscribe_core::Endpoint {
            host: "127.0.0.1".into(),
            port,
            tls: false,
            extra_roots: Vec::new(),
        },
        proxy: gtscribe_core::Proxy::Direct,
        retries: 0,
        read_timeout: Duration::from_secs(1),
        ..gtscribe_core::Options::default()
    }
}

#[test]
fn stall_after_partials_reports_the_last_partial_with_the_error() {
    for (format, shown) in [(false, "hello there"), (true, "Hello there")] {
        let port = start(Config {
            upstream: stalling_upstream("hello there"),
            format,
            ..Config::default()
        });
        let mut c = upgrade(port, None).unwrap();
        ws::write_frame(&mut c, 0x2, &[0u8; 3200], true).unwrap();
        let started = Instant::now();
        let mut records = Vec::new();
        loop {
            match ws::read_message(&mut c, false).unwrap() {
                ws::Message::Text(t) => {
                    let last = t.contains("\"type\":\"partial\"");
                    records.push(t);
                    // Ask for the result once the partial is on screen.
                    if last {
                        ws::write_text(&mut c, "finish", true).unwrap();
                    }
                }
                ws::Message::Close => break,
                ws::Message::Binary(_) => panic!("unexpected binary"),
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "the stall must end in an error, not hang"
        );
        assert_eq!(records.len(), 2, "{records:?}");
        assert!(
            records[0].contains(&format!("\"text\":\"{shown}\"")),
            "{records:?}"
        );
        let error = &records[1];
        assert!(
            error.starts_with("{\"type\":\"error\",\"message\":"),
            "{error}"
        );
        assert!(
            error.ends_with(&format!(",\"partial\":\"{shown}\"}}")),
            "{error}"
        );
    }
}

#[test]
fn error_before_any_partial_has_no_partial_field() {
    // Nothing listens on this port: the session cannot start.
    let free = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let upstream = gtscribe_core::Options {
        endpoint: gtscribe_core::Endpoint {
            host: "127.0.0.1".into(),
            port: free,
            tls: false,
            extra_roots: Vec::new(),
        },
        proxy: gtscribe_core::Proxy::Direct,
        retries: 0,
        ..gtscribe_core::Options::default()
    };
    let port = start(Config {
        upstream,
        ..Config::default()
    });
    let mut c = upgrade(port, None).unwrap();
    ws::write_frame(&mut c, 0x2, &[0u8; 3200], true).unwrap();
    ws::write_text(&mut c, "finish", true).unwrap();
    let mut records = Vec::new();
    while let ws::Message::Text(t) = ws::read_message(&mut c, false).unwrap() {
        records.push(t);
    }
    assert_eq!(records.len(), 1, "{records:?}");
    assert!(
        records[0].starts_with("{\"type\":\"error\"") && !records[0].contains("partial"),
        "{records:?}"
    );
}

#[test]
fn punctuated_partials_settle_instead_of_flickering() {
    let words: Vec<&str> = "what time is it i think we should leave now"
        .split_whitespace()
        .collect();
    let mut events: Vec<u8> = (1..=words.len())
        .flat_map(|n| partial_event(&words[..n].join(" ")))
        .collect();
    events.extend(final_event(&words.join(" ")));
    let port = start(Config {
        upstream: scripted_upstream(events, true),
        punctuate: true,
        ..Config::default()
    });
    let mut c = upgrade(port, None).unwrap();
    ws::write_frame(&mut c, 0x2, &[0u8; 3200], true).unwrap();
    ws::write_text(&mut c, "finish", true).unwrap();
    let mut records = Vec::new();
    while let ws::Message::Text(t) = ws::read_message(&mut c, false).unwrap() {
        records.push(serde_json::from_str::<serde_json::Value>(&t).unwrap());
    }
    let (fin, partials) = records.split_last().unwrap();
    assert_eq!(fin["type"], "final");
    assert_eq!(fin["text"], "What time is it? I think we should leave now.");
    assert_eq!(partials.len(), words.len());
    for p in partials {
        let text = p["text"].as_str().unwrap();
        assert!(!text.ends_with(['.', '?', ',']), "{text}");
    }
    assert_eq!(
        partials.last().unwrap()["text"],
        "What time is it? I think we should leave now"
    );
    assert_eq!(partials.last().unwrap()["raw_text"], words.join(" "));
}

#[test]
fn final_record_carries_the_confidence_when_the_service_gives_one() {
    // A reading with a confidence (field 2, a 32-bit float).
    let mut reading = blob(1, b"hello there");
    gtscribe_core::wire::put_varint(&mut reading, (2 << 3) | 5);
    reading.extend_from_slice(&0.75f32.to_le_bytes());
    let mut message = blob(1_253_625, &blob(1, &blob(3, &blob(3, &reading))));
    gtscribe_core::wire::put_integer(&mut message, 1, 1);
    let event = gtscribe_core::wire::frame(&message).unwrap();
    for (punctuate, expected) in [
        (false, "{\"type\":\"final\",\"text\":\"hello there\",\"confidence\":0.750}"),
        (true, "{\"type\":\"final\",\"raw_text\":\"hello there\",\"text\":\"Hello there.\",\"confidence\":0.750}"),
    ] {
        let port = start(Config { upstream: scripted_upstream(event.clone(), true), punctuate, ..Config::default() });
        let mut c = upgrade(port, None).unwrap();
        ws::write_frame(&mut c, 0x2, &[0u8; 3200], true).unwrap();
        ws::write_text(&mut c, "finish", true).unwrap();
        let mut last = String::new();
        while let ws::Message::Text(t) = ws::read_message(&mut c, false).unwrap() {
            last = t;
        }
        assert_eq!(last, expected);
    }
}

#[test]
fn partial_records_say_how_many_words_are_settled() {
    // "and so" settled (0.9), " my fel" still open (0.01).
    let token = |text: &str, stability: f64| {
        let mut t = blob(1, text.as_bytes());
        gtscribe_core::wire::put_varint(&mut t, (2 << 3) | 1);
        t.extend_from_slice(&stability.to_le_bytes());
        blob(1, &t)
    };
    let mut block = token("and so", 0.9);
    block.extend(token(" my fel", 0.01));
    let event = gtscribe_core::wire::frame(&blob(1_253_625, &blob(1, &blob(4, &block)))).unwrap();
    for (format, expected) in [
        (false, "{\"type\":\"partial\",\"text\":\"and so my fel\",\"settled_words\":2}"),
        (true, "{\"type\":\"partial\",\"raw_text\":\"and so my fel\",\"text\":\"And so my fel\",\"settled_words\":2}"),
    ] {
        let port = start(Config { upstream: scripted_upstream(event.clone(), false), format, ..Config::default() });
        let mut c = upgrade(port, None).unwrap();
        ws::write_frame(&mut c, 0x2, &[0u8; 3200], true).unwrap();
        match ws::read_message(&mut c, false).unwrap() {
            ws::Message::Text(t) => assert_eq!(t, expected),
            _ => panic!("expected a partial record"),
        }
        ws::write_text(&mut c, "cancel", true).unwrap();
    }
}

fn upgrade_with(port: u16, query: &str) -> Result<Client, String> {
    upgrade_at(port, query, None)
}

#[test]
fn locale_per_session_and_text_options_for_english_only() {
    // The relay punctuates; a Spanish session gets capitals only.
    let event = final_event("hola que tal");
    let port = start(Config {
        upstream: scripted_upstream(event.clone(), true),
        punctuate: true,
        grammar: true,
        ..Config::default()
    });
    for (query, expected) in [
        (
            "?locale=es_ES",
            "{\"type\":\"final\",\"raw_text\":\"hola que tal\",\"text\":\"Hola que tal\"}",
        ),
        (
            "?x=1&locale=es-MX",
            "{\"type\":\"final\",\"raw_text\":\"hola que tal\",\"text\":\"Hola que tal\"}",
        ),
    ] {
        let port = if query.contains("MX") {
            start(Config {
                upstream: scripted_upstream(event.clone(), true),
                punctuate: true,
                grammar: true,
                ..Config::default()
            })
        } else {
            port
        };
        let mut c = upgrade_with(port, query).unwrap();
        ws::write_frame(&mut c, 0x2, &[0u8; 3200], true).unwrap();
        ws::write_text(&mut c, "finish", true).unwrap();
        let mut last = String::new();
        while let ws::Message::Text(t) = ws::read_message(&mut c, false).unwrap() {
            last = t;
        }
        assert_eq!(last, expected, "{query}");
    }
    // English, the default, is punctuated.
    let port = start(Config {
        upstream: scripted_upstream(final_event("hello there"), true),
        punctuate: true,
        ..Config::default()
    });
    let mut c = upgrade_with(port, "?locale=en_GB").unwrap();
    ws::write_frame(&mut c, 0x2, &[0u8; 3200], true).unwrap();
    ws::write_text(&mut c, "finish", true).unwrap();
    let mut last = String::new();
    while let ws::Message::Text(t) = ws::read_message(&mut c, false).unwrap() {
        last = t;
    }
    assert_eq!(
        last,
        "{\"type\":\"final\",\"raw_text\":\"hello there\",\"text\":\"Hello there.\"}"
    );
    // With a model for its language, a Spanish session is punctuated too,
    // with opening question marks and without the English steps. (The
    // English model stands in for a Spanish one here.)
    let spanish = gtscribe_auto::Language::from_model(
        include_bytes!("../../gtscribe-punct/model/en.bin"),
        "es",
    )
    .unwrap();
    let port = start(Config {
        upstream: scripted_upstream(final_event("what time is it"), true),
        punctuate: true,
        grammar: true,
        languages: [("es".to_owned(), std::sync::Arc::new(spanish))].into(),
        ..Config::default()
    });
    let mut c = upgrade_with(port, "?locale=es_ES").unwrap();
    ws::write_frame(&mut c, 0x2, &[0u8; 3200], true).unwrap();
    ws::write_text(&mut c, "finish", true).unwrap();
    let mut last = String::new();
    while let ws::Message::Text(t) = ws::read_message(&mut c, false).unwrap() {
        last = t;
    }
    assert_eq!(
        last,
        "{\"type\":\"final\",\"raw_text\":\"what time is it\",\"text\":\"\u{bf}What time is it?\"}"
    );
    // A locale that could not be one is refused before any session starts.
    for bad in [
        "?locale=../../etc",
        "?locale=en_US%0d%0aX",
        "?locale=toolonglanguage",
        "?locale=e",
        "?locale=en_GB_x_y",
    ] {
        let refusal = upgrade_with(port, bad).unwrap_err();
        assert!(refusal.starts_with("HTTP/1.1 400"), "{bad}: {refusal}");
    }
    assert!(upgrade_with(port, "?locale=").is_ok());
}

#[test]
fn live_locale_asked_by_the_client_reaches_the_service() {
    if !live() {
        return;
    }
    // The same English recording heard as Spanish comes back as other
    // words; heard as British English it stays (nearly) the same.
    let port = start(Config::default());
    let (_, spanish) = run_session_at(port, "?locale=es_ES", false);
    let (_, british) = run_session_at(port, "?locale=en-GB", false);
    eprintln!("es_ES: {spanish}\nen_GB: {british}");
    assert!(
        spanish.starts_with("{\"type\":\"final\"") && !spanish.contains("fellow Americans"),
        "{spanish}"
    );
    assert!(british.contains("my fellow Americans"), "{british}");
}

fn post(port: u16, path: &str, headers: &str, body: &[u8]) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    s.write_all(
        format!(
            "POST {path} HTTP/1.1\r\nHost: x\r\n{headers}Content-Length: {}\r\n\r\n",
            body.len()
        )
        .as_bytes(),
    )
    .unwrap();
    s.write_all(body).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

fn stereo_wav(pcm: &[u8]) -> Vec<u8> {
    let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&64_000u32.to_le_bytes());
    wav.extend_from_slice(&[4, 0, 16, 0]);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm.len() as u32 * 2).to_le_bytes());
    for sample in pcm.chunks_exact(2) {
        wav.extend_from_slice(sample);
        wav.extend_from_slice(sample);
    }
    wav
}

#[test]
fn post_a_recording_and_get_the_final_record() {
    // The scripted service answers one session, so each request gets its
    // own relay.
    let config = |punctuate| Config {
        upstream: scripted_upstream(final_event("hello there"), true),
        punctuate,
        ..Config::default()
    };
    // Raw PCM and a WAV file alike.
    for body in [vec![0u8; 6400], stereo_wav(&[0u8; 6400])] {
        let answer = post(start(config(false)), "/transcribe", "", &body);
        assert!(
            answer.starts_with("HTTP/1.1 200 OK\r\nContent-Type: application/json"),
            "{answer}"
        );
        assert!(
            answer.ends_with("\r\n\r\n{\"type\":\"final\",\"text\":\"hello there\"}\n"),
            "{answer}"
        );
    }
    // A WAV file with something after its audio is whole all the same.
    let mut tailed = stereo_wav(&[0u8; 6400]);
    tailed.extend_from_slice(b"LIST\x04\0\0\0info");
    assert!(post(start(config(false)), "/transcribe", "", &tailed).starts_with("HTTP/1.1 200"));
    // Punctuated when the relay is set up for it; another language is
    // capitalized only.
    let answer = post(start(config(true)), "/transcribe", "", &[0u8; 3200]);
    assert!(
        answer.ends_with(
            "{\"type\":\"final\",\"raw_text\":\"hello there\",\"text\":\"Hello there.\"}\n"
        ),
        "{answer}"
    );
    let answer = post(
        start(config(true)),
        "/transcribe?locale=es_ES",
        "",
        &[0u8; 3200],
    );
    assert!(
        answer.ends_with(
            "{\"type\":\"final\",\"raw_text\":\"hello there\",\"text\":\"Hello there\"}\n"
        ),
        "{answer}"
    );

    // What cannot be served says why, as JSON.
    let refused = |answer: String, status: &str, message: &str| {
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status}")),
            "{answer}"
        );
        assert!(
            answer.contains("{\"type\":\"error\",\"message\":\"") && answer.contains(message),
            "{answer}"
        );
    };
    let port = start(config(false));
    refused(
        post(port, "/transcribe?locale=../x", "", &[0u8; 320]),
        "400",
        "locale must look like en_GB",
    );
    refused(
        http(port, "POST /transcribe HTTP/1.1\r\nHost: x\r\n\r\n"),
        "411",
        "Content-Length",
    );
    // Other paths still take GET only.
    assert!(post(port, "/", "", b"x").starts_with("HTTP/1.1 405"));
    let mut adpcm = stereo_wav(&[0u8; 640]);
    adpcm[20] = 2;
    refused(
        post(start(config(false)), "/transcribe", "", &adpcm),
        "400",
        "unsupported WAV encoding",
    );
    refused(
        post(start(config(false)), "/transcribe", "", &[0u8; 321]),
        "400",
        "16-bit",
    );
    let small = start(Config {
        max_upload_bytes: 1000,
        ..config(false)
    });
    refused(
        post(small, "/transcribe", "", &[0u8; 1002]),
        "413",
        "larger than 1000 bytes",
    );
    let guarded = start(Config {
        allowed_origins: vec!["https://forum.example".into()],
        ..config(false)
    });
    refused(
        post(guarded, "/transcribe", "", &[0u8; 320]),
        "403",
        "origin not allowed",
    );
    refused(
        post(
            guarded,
            "/transcribe",
            "Origin: https://evil.example\r\n",
            &[0u8; 320],
        ),
        "403",
        "origin not allowed",
    );
    assert!(post(
        guarded,
        "/transcribe",
        "Origin: https://forum.example\r\n",
        &[0u8; 320]
    )
    .starts_with("HTTP/1.1 200"));
    // The service failing is a gateway error, with its reason.
    let down = start(Config {
        upstream: stalling_upstream("hello"),
        ..Config::default()
    });
    refused(post(down, "/transcribe", "", &[0u8; 3200]), "502", "");
}

#[test]
fn live_post_a_recording() {
    if !live() {
        return;
    }
    let pcm = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/public-jfk.pcm"
    ))
    .unwrap();
    let port = start(Config {
        punctuate: true,
        ..Config::default()
    });
    for body in [pcm.clone(), stereo_wav(&pcm)] {
        let started = std::time::Instant::now();
        let answer = post(port, "/transcribe", "", &body);
        eprintln!(
            "{:.1} s: {}",
            started.elapsed().as_secs_f64(),
            answer.lines().last().unwrap_or("")
        );
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(
            answer.contains(&format!("\"raw_text\":\"{EXPECTED}\"")),
            "{answer}"
        );
        assert!(
            (answer.contains("\"text\":\"And so my fellow Americans, ask not")
                || answer.contains("\"text\":\"And so my fellow Americans. Ask not"))
                && answer.contains("\"confidence\":0."),
            "{answer}"
        );
    }
}

/// A caller that announces more than it sends does not hold a session for
/// ever: the idle limit ends it, and half a recording is not answered as
/// if it were the whole.
#[test]
fn post_that_stops_sending() {
    let config = || Config {
        upstream: scripted_upstream(final_event("hello there"), true),
        idle_seconds: 1,
        ..Config::default()
    };
    // Stalls: the relay gives up after the idle limit.
    let port = start(config());
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(b"POST /transcribe HTTP/1.1\r\nHost: x\r\nContent-Length: 10000\r\n\r\n")
        .unwrap();
    s.write_all(&[0u8; 3200]).unwrap();
    let started = std::time::Instant::now();
    let mut answer = String::new();
    let _ = s.read_to_string(&mut answer);
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "{:?}",
        started.elapsed()
    );
    assert!(
        answer.starts_with("HTTP/1.1 502") && answer.contains("\"type\":\"error\""),
        "{answer}"
    );

    // Hangs up its sending side early: told so, not given a transcript.
    let port = start(config());
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(b"POST /transcribe HTTP/1.1\r\nHost: x\r\nContent-Length: 10000\r\n\r\n")
        .unwrap();
    s.write_all(&[0u8; 3200]).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answer = String::new();
    let _ = s.read_to_string(&mut answer);
    assert!(
        answer.starts_with("HTTP/1.1 400")
            && answer.contains("recording ended after 3200 of 10000 bytes"),
        "{answer}"
    );
}

/// A page on an allowed origin may post a recording with fetch(): the
/// browser's question beforehand is answered, and the answer may be read.
#[test]
fn post_from_a_page() {
    let config = || Config {
        upstream: scripted_upstream(final_event("hello there"), true),
        allowed_origins: vec!["https://forum.example".into()],
        ..Config::default()
    };
    let port = start(config());
    let ask = |origin: &str| {
        http(port, &format!("OPTIONS /transcribe HTTP/1.1\r\nHost: x\r\nOrigin: {origin}\r\nAccess-Control-Request-Method: POST\r\n\r\n"))
    };
    let yes = ask("https://forum.example");
    assert!(yes.starts_with("HTTP/1.1 204"), "{yes}");
    assert!(
        yes.contains("Access-Control-Allow-Origin: https://forum.example\r\n")
            && yes.contains("Access-Control-Allow-Methods: POST\r\n"),
        "{yes}"
    );
    let no = ask("https://evil.example");
    assert!(
        no.starts_with("HTTP/1.1 403") && !no.contains("Access-Control"),
        "{no}"
    );
    assert!(
        http(port, "OPTIONS /transcribe HTTP/1.1\r\nHost: x\r\n\r\n").starts_with("HTTP/1.1 403")
    );
    assert!(http(port, "OPTIONS / HTTP/1.1\r\nHost: x\r\n\r\n").starts_with("HTTP/1.1 405"));

    let answer = post(
        port,
        "/transcribe",
        "Origin: https://forum.example\r\n",
        &[0u8; 3200],
    );
    assert!(
        answer.starts_with("HTTP/1.1 200")
            && answer.contains("Access-Control-Allow-Origin: https://forum.example\r\n"),
        "{answer}"
    );
    assert!(
        answer.ends_with("{\"type\":\"final\",\"text\":\"hello there\"}\n"),
        "{answer}"
    );
    let refused = post(
        port,
        "/transcribe",
        "Origin: https://evil.example\r\n",
        &[0u8; 320],
    );
    assert!(
        refused.starts_with("HTTP/1.1 403") && !refused.contains("Access-Control"),
        "{refused}"
    );
    // No list: any page, and callers without an origin get no such header.
    let open = start(Config {
        upstream: scripted_upstream(final_event("hello there"), true),
        ..Config::default()
    });
    let answer = post(open, "/transcribe", "", &[0u8; 3200]);
    assert!(
        answer.starts_with("HTTP/1.1 200") && !answer.contains("Access-Control"),
        "{answer}"
    );
}

/// Upgrade on `/ws` with extra header lines (each ending in \r\n).
fn upgrade_with_headers(port: u16, headers: &str) -> Client {
    upgrade_to(port, "/ws", headers)
}

fn upgrade_to(port: u16, target: &str, headers: &str) -> Client {
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut reader = BufReader::new(s);
    write!(
        reader.get_mut(),
        "GET {target} HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{headers}\r\n"
    )
    .unwrap();
    let mut head = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    Client { reader }
}

/// The first record of a session, or None when the relay sends none
/// within `wait` (an admitted session that is waiting for audio).
fn first_record(c: &mut Client, wait: Duration) -> Option<String> {
    c.reader.get_ref().set_read_timeout(Some(wait)).unwrap();
    let got = match ws::read_message(c, false) {
        Ok(ws::Message::Text(t)) => Some(t),
        _ => None,
    };
    c.reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    got
}

/// Whether the relay took the session: its first record is the upstream's
/// partial, not a refusal.
fn admitted(c: &mut Client) -> bool {
    let record = first_record(c, Duration::from_secs(5)).unwrap_or_default();
    assert!(
        record.contains("\"type\":\"partial\"")
            || record.contains("from your address")
            || record.contains("limit reached"),
        "{record}"
    );
    record.contains("\"type\":\"partial\"")
}

/// A fake upstream for any number of sessions: each gets one partial and
/// is then held open.
fn holding_upstream() -> gtscribe_core::Options {
    holding_upstream_saying("hello")
}

fn holding_upstream_saying(text: &str) -> gtscribe_core::Options {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let event = partial_event(text);
    std::thread::spawn(move || {
        for sock in listener.incoming().flatten() {
            let event = event.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(sock.try_clone().unwrap());
                let mut first = String::new();
                let _ = r.read_line(&mut first);
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                if first.contains("/down?") {
                    let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
                    out.extend(format!("{:x}\r\n", event.len()).as_bytes());
                    out.extend(&event);
                    out.extend(b"\r\n");
                    let _ = (&sock).write_all(&out);
                }
                let mut sink = [0u8; 4096];
                while r.read(&mut sink).unwrap_or(0) > 0 {}
            });
        }
    });
    let mut upstream = stalling_upstream("unused");
    upstream.endpoint.port = port;
    upstream.read_timeout = Duration::from_secs(30);
    upstream
}

/// The relay with visitor limits, in front of `holding_upstream`.
fn visitor_config(per_visitor: usize, seconds_per_hour: u64, behind_proxy: bool) -> Config {
    let upstream = holding_upstream();
    Config {
        upstream,
        max_sessions_per_visitor: per_visitor,
        seconds_per_visitor_per_hour: seconds_per_hour,
        behind_proxy,
        ..Config::default()
    }
}

#[test]
fn one_visitor_may_hold_only_so_many_sessions_at_once() {
    let port = start(visitor_config(1, 0, false));
    let mut first = upgrade_with_headers(port, "");
    assert!(admitted(&mut first));
    // The second is told why, in words a page can show.
    let mut second = upgrade_with_headers(port, "");
    let refused = first_record(&mut second, Duration::from_secs(5)).unwrap();
    assert!(
        refused.starts_with("{\"type\":\"error\"")
            && refused.contains("too many sessions from your address"),
        "{refused}"
    );
    // Once the first ends, the visitor may start another.
    ws::write_text(&mut first, "cancel", true).unwrap();
    drop(first);
    let t = Instant::now();
    while !admitted(&mut upgrade_with_headers(port, "")) {
        assert!(t.elapsed() < Duration::from_secs(5), "slot never released");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_members_pass_skips_the_visitor_limits() {
    let secret = b"a secret of the forum and the relay";
    let mut config = visitor_config(1, 0, false);
    config.pass_secret = Some(secret.to_vec());
    config.blocked_members = vec![13];
    config.max_sessions_per_member = 3;
    let port = start(config);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let here: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    let pass = gtscribe_server::make_pass(secret, now + 600, 7, here);
    let mut first = upgrade_with_headers(port, "");
    assert!(admitted(&mut first));
    // Without a pass a second session is refused; a member's run up to the
    // member's own limit.
    let mut second = upgrade_with_headers(port, "");
    let refused = first_record(&mut second, Duration::from_secs(5)).unwrap();
    assert!(
        refused.contains("too many sessions from your address"),
        "{refused}"
    );
    let mut members: Vec<Client> = (0..3)
        .map(|_| upgrade_to(port, &format!("/ws?pass={pass}"), ""))
        .collect();
    for m in &mut members {
        assert!(admitted(m));
    }
    let mut fourth = upgrade_to(port, &format!("/ws?pass={pass}"), "");
    let refused = first_record(&mut fourth, Duration::from_secs(5)).unwrap();
    assert!(
        refused.contains("too many sessions for this account"),
        "{refused}"
    );
    let blocked = gtscribe_server::make_pass(secret, now + 600, 13, here);
    let mut s = upgrade_to(port, &format!("/ws?pass={blocked}"), "");
    let refused = first_record(&mut s, Duration::from_secs(5)).unwrap();
    assert!(refused.contains("turned off for this account"), "{refused}");
    // A pass made for another address, under another secret, expired or
    // altered counts for nothing: the visitor limits apply.
    let elsewhere =
        gtscribe_server::make_pass(secret, now + 600, 8, "203.0.113.9".parse().unwrap());
    let forged = gtscribe_server::make_pass(b"another secret, not the forum's", now + 600, 8, here);
    let expired = gtscribe_server::make_pass(secret, now - 1, 8, here);
    let altered = pass.replacen("_7_", "_8_", 1);
    for bad in [
        elsewhere,
        forged,
        expired,
        altered,
        format!("{}.00", now + 600),
    ] {
        let mut s = upgrade_to(port, &format!("/ws?pass={bad}"), "");
        let refused = first_record(&mut s, Duration::from_secs(5)).unwrap();
        assert!(
            refused.contains("too many sessions from your address"),
            "{bad}: {refused}"
        );
    }
    let v6: std::net::IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
    assert_eq!(gtscribe_server::pass_address(v6), "2001:db8:1:2::");
    let p6 = gtscribe_server::make_pass(secret, now + 600, 9, v6);
    assert!(p6.contains("_2001-db8-1-2--_"), "{p6}");
    let same_network: std::net::IpAddr = "2001:db8:1:2:bbbb::7".parse().unwrap();
    assert_eq!(
        gtscribe_server::pass_member(secret, &p6, now, same_network),
        Some(9)
    );
    assert_eq!(
        gtscribe_server::pass_member(
            secret,
            &gtscribe_server::make_pass(secret, now + 2 * 86400, 9, v6),
            now,
            v6
        ),
        None
    );
}

#[test]
fn one_visitor_has_so_many_seconds_an_hour() {
    let port = start(visitor_config(0, 2, false));
    let mut first = upgrade_with_headers(port, "");
    assert!(admitted(&mut first));
    std::thread::sleep(Duration::from_millis(2100));
    ws::write_text(&mut first, "cancel", true).unwrap();
    drop(first);
    std::thread::sleep(Duration::from_millis(300));
    let mut next = upgrade_with_headers(port, "");
    let refused = first_record(&mut next, Duration::from_secs(5)).unwrap();
    assert!(
        refused.contains("dictation limit reached (1 minutes an hour); try again in 60 minutes"),
        "{refused}"
    );
    // A whole recording posted by the same visitor is refused as well.
    let answer = post(port, "/transcribe", "", &[0u8; 3200]);
    assert!(answer.starts_with("HTTP/1.1 429"), "{answer}");
    assert!(answer.contains("dictation limit reached"), "{answer}");
}

#[test]
fn behind_a_proxy_visitors_are_told_apart_by_forwarded_address() {
    // Behind a proxy: two forwarded addresses are two visitors; the same
    // one twice is one visitor over its limit.
    let port = start(visitor_config(1, 0, true));
    let mut a = upgrade_with_headers(port, "X-Forwarded-For: 203.0.113.9, 198.51.100.1\r\n");
    assert!(admitted(&mut a));
    let mut b = upgrade_with_headers(port, "X-Forwarded-For: 198.51.100.2\r\n");
    assert!(admitted(&mut b));
    let mut again = upgrade_with_headers(port, "X-Forwarded-For: 198.51.100.1\r\n");
    assert!(!admitted(&mut again));
    // Not behind a proxy: the header is anyone's to write, so it is ignored.
    let port = start(visitor_config(1, 0, false));
    let mut a = upgrade_with_headers(port, "X-Forwarded-For: 198.51.100.1\r\n");
    assert!(admitted(&mut a));
    let mut b = upgrade_with_headers(port, "X-Forwarded-For: 198.51.100.2\r\n");
    assert!(!admitted(&mut b));
}

#[test]
fn each_session_may_choose_its_own_text_settings() {
    let port = start(Config {
        upstream: holding_upstream(),
        ..Config::default()
    });
    // The relay's own settings: the words as recognized.
    let partial = |query: &str| {
        let mut c = upgrade_at(port, query, None).unwrap();
        let r = first_record(&mut c, Duration::from_secs(5)).unwrap_or_default();
        let _ = ws::write_text(&mut c, "cancel", true);
        r
    };
    assert!(
        partial("").contains("\"text\":\"hello\""),
        "{}",
        partial("")
    );
    // Capitals asked for by the session.
    let capitals = partial("?format=1");
    assert!(capitals.contains("\"text\":\"Hello\""), "{capitals}");
    assert!(capitals.contains("\"raw_text\":\"hello\""), "{capitals}");
    assert!(
        partial("?locale=en_GB&format=on&auto_stop=2&steady_level=1")
            .contains("\"text\":\"Hello\"")
    );
    // Malformed settings are refused before the session starts.
    for bad in [
        "?punctuate=yes",
        "?auto_stop=99",
        "?auto_stop=0.1",
        "?grammar",
    ] {
        let refused = upgrade_at(port, bad, None).unwrap_err();
        assert!(refused.starts_with("HTTP/1.1 400"), "{bad}: {refused}");
    }
    let answer = post(port, "/transcribe?format=maybe", "", &[0u8; 320]);
    assert!(
        answer.starts_with("HTTP/1.1 400") && answer.contains("format must be 1 or 0"),
        "{answer}"
    );
}

#[test]
fn a_question_gets_its_mark_once_the_speaker_stops() {
    let port = start(Config {
        upstream: holding_upstream_saying("what time is it"),
        punctuate: true,
        ..Config::default()
    });
    let mut c = upgrade_at(port, "", None).unwrap();
    let first = first_record(&mut c, Duration::from_secs(5)).unwrap();
    assert!(first.contains("\"text\":\"What time is it\""), "{first}");
    // Two seconds of speech, then quiet: no finish is sent.
    let speech = &pcm()[..64_000];
    for chunk in speech
        .chunks(3200)
        .chain(std::iter::repeat_n(&[0u8; 3200][..], 15))
    {
        ws::write_frame(&mut c, 0x2, chunk, true).unwrap();
    }
    let rest = first_record(&mut c, Duration::from_secs(5)).unwrap_or_default();
    assert!(rest.contains("\"text\":\"What time is it?\""), "{rest}");
    assert!(rest.contains("\"raw_text\":\"what time is it\""), "{rest}");
    ws::write_text(&mut c, "cancel", true).unwrap();
}
