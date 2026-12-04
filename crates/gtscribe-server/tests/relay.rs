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
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
    let mut reader = BufReader::new(s);
    let origin = origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default();
    write!(
        reader.get_mut(),
        "GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{origin}\r\n"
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
    if head.starts_with("HTTP/1.1 101") && head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=") {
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
    assert!(http(port, "GET /gtscribe.js HTTP/1.1\r\n\r\n").contains("root.Gtscribe = { start }"));
    assert!(http(port, "GET /nope HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404"));
    assert!(http(port, "POST / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 405"));
    assert!(http(port, "GET /ws HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400"));
    assert_eq!(http(port, "garbage\r\n\r\n").len(), http(port, "garbage\r\n\r\n").len());
}

#[test]
fn origin_allow_list() {
    let port = start(Config { allowed_origins: vec!["https://forum.example".into()], ..Config::default() });
    assert!(upgrade(port, Some("https://evil.example")).unwrap_err().starts_with("HTTP/1.1 403"));
    assert!(upgrade(port, None).unwrap_err().starts_with("HTTP/1.1 403"));
    let mut ok = upgrade(port, Some("https://forum.example")).unwrap();
    ws::write_text(&mut ok, "cancel", true).unwrap();
}

#[test]
fn session_limit_and_release() {
    let port = start(Config { max_sessions: 1, ..Config::default() });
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
            Err(_) if t.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("slot never released: {e}"),
        }
    }
}

fn live() -> bool {
    std::env::var("GTSCRIBE_LIVE").is_ok_and(|v| v == "1")
}

fn pcm() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/public-jfk.pcm")).unwrap()
}

fn run_session(port: u16, realtime: bool) -> (Vec<String>, String) {
    let mut c = upgrade(port, None).unwrap();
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
    assert_eq!(last, format!("{{\"type\":\"final\",\"text\":\"{EXPECTED}\"}}"));
    assert!(partials.len() > 5);
    assert!(partials.iter().all(|p| p.starts_with("{\"type\":\"partial\",\"text\":\"")));
}

#[test]
fn live_formatted_results_and_parallel_clients() {
    if !live() {
        return;
    }
    let port = start(Config { format: true, ..Config::default() });
    let clients: Vec<_> = (0..3).map(|_| std::thread::spawn(move || run_session(port, false))).collect();
    for c in clients {
        let (_, last) = c.join().unwrap();
        assert!(last.contains(&format!("\"raw_text\":\"{EXPECTED}\"")), "{last}");
        assert!(last.contains("\"text\":\"And so my fellow Americans"), "{last}");
    }
}

#[test]
fn live_client_disconnect_cancels_upstream() {
    if !live() {
        return;
    }
    let port = start(Config { max_sessions: 1, ..Config::default() });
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
            Err(_) if t.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("session not released after disconnect: {e}"),
        }
    }
}

#[test]
fn live_punctuated_final_result() {
    if !live() {
        return;
    }
    let port = start(Config { punctuate: true, ..Config::default() });
    let (partials, last) = run_session(port, false);
    eprintln!("punctuated: {last}");
    // Partials are capitalized only; the final result gains punctuation
    // and still carries the raw words.
    assert!(partials.iter().all(|p| !p.contains(". ") && p.contains("\"raw_text\":")));
    assert!(last.contains(&format!("\"raw_text\":\"{EXPECTED}\"")), "{last}");
    assert!(last.contains("for your country.\"}"), "{last}");
    assert!(last.contains("\"text\":\"And so my fellow Americans"), "{last}");
}

#[test]
fn live_auto_stop_finishes_without_being_asked() {
    if !live() {
        return;
    }
    // The page keeps sending (silence) after the speaker stops and never
    // sends "finish": the relay must deliver the final result by itself.
    let port = start(Config { auto_stop_seconds: 2.0, ..Config::default() });
    let mut c = upgrade(port, None).unwrap();
    let audio = pcm();
    let silence = vec![0u8; 1600];
    let start = Instant::now();
    let reader = {
        let mut clone = Client { reader: BufReader::new(c.reader.get_ref().try_clone().unwrap()) };
        std::thread::spawn(move || loop {
            match ws::read_message(&mut clone, false) {
                Ok(ws::Message::Text(t)) if t.contains("\"type\":\"final\"") => break Some((t, Instant::now())),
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
    assert_eq!(last, format!("{{\"type\":\"final\",\"text\":\"{EXPECTED}\"}}"));
    assert!(took > Duration::from_secs(12) && took < Duration::from_secs(15), "{took:?}");
}
