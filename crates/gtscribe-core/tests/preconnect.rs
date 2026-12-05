//! Pre-connect against a local fake server (plain HTTP on 127.0.0.1) that
//! counts the connections it accepts.

use gtscribe_core::wire::{frame, put_blob, put_integer};
use gtscribe_core::{preconnect, recognize, Capture, Endpoint, Options, Proxy};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn blob(n: u64, b: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    put_blob(&mut v, n, b);
    v
}

fn final_event(text: &str) -> Vec<u8> {
    let result = blob(3, &blob(3, &blob(1, text.as_bytes())));
    let mut message = blob(1_253_625, &blob(1, &result));
    put_integer(&mut message, 1, 1);
    frame(&message).unwrap()
}

fn read_chunked(r: &mut BufReader<TcpStream>) {
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let size = usize::from_str_radix(line.trim(), 16).unwrap_or(0);
        let mut data = vec![0u8; size + 2];
        if r.read_exact(&mut data).is_err() || size == 0 {
            return;
        }
    }
}

struct Server {
    opts: Options,
    accepted: Arc<AtomicUsize>,
}

/// `/down` stays silent, `/up` answers "hello". With `idle_close`, a
/// connection that sends no request within that time is closed, as servers
/// do with idle connections.
fn serve(idle_close: Option<Duration>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = accepted.clone();
    std::thread::spawn(move || {
        for sock in listener.incoming().flatten() {
            count.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                sock.set_read_timeout(idle_close).unwrap();
                let mut r = BufReader::new(sock.try_clone().unwrap());
                let mut first = String::new();
                if r.read_line(&mut first).unwrap_or(0) == 0 {
                    return;
                }
                sock.set_read_timeout(None).unwrap();
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let mut w = sock;
                if first.contains("/down") {
                    let mut sink = [0u8; 64];
                    while r.read(&mut sink).unwrap_or(0) > 0 {}
                    return;
                }
                read_chunked(&mut r);
                let b = final_event("hello");
                let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
                out.extend(format!("{:x}\r\n", b.len()).as_bytes());
                out.extend(&b);
                out.extend(b"\r\n0\r\n\r\n");
                let _ = w.write_all(&out);
            });
        }
    });
    let opts = Options {
        endpoint: Endpoint {
            host: "127.0.0.1".into(),
            port,
            tls: false,
            extra_roots: Vec::new(),
        },
        proxy: Proxy::Direct,
        retries: 0,
        read_timeout: Duration::from_secs(3),
        timeout: Some(Duration::from_secs(20)),
        ..Options::default()
    };
    Server { opts, accepted }
}

const PCM: [u8; 6400] = [0x55; 6400];

/// The number of connections the server has accepted, once it has stopped
/// changing. A connect completes in the kernel before the server thread
/// accepts it, so the count can lag behind for a moment.
fn accepted(s: &Server) -> usize {
    let mut last = s.accepted.load(Ordering::SeqCst);
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let now = s.accepted.load(Ordering::SeqCst);
        if now == last {
            return now;
        }
        last = now;
    }
}

fn run(opts: &Options) -> Capture {
    let capture = Arc::new(Mutex::new(Capture::default()));
    let opts = Options {
        capture: Some(capture.clone()),
        ..opts.clone()
    };
    let r = recognize(&PCM[..], false, &opts, |_| {}).unwrap();
    assert_eq!(r.text, "hello");
    let c = capture.lock().unwrap().clone();
    c
}

#[test]
fn session_after_preconnect_uses_the_open_connections() {
    let s = serve(None);
    preconnect(&s.opts).unwrap();
    assert_eq!(accepted(&s), 2);
    let c = run(&s.opts);
    assert!(c.down_preconnected && c.up_preconnected);
    assert_eq!(accepted(&s), 2, "no new connection was opened");
    // They are used once: the next session connects as usual.
    let c = run(&s.opts);
    assert!(!c.down_preconnected && !c.up_preconnected);
    assert_eq!(accepted(&s), 4);
}

#[test]
fn preconnect_keeps_at_most_two_connections() {
    let s = serve(None);
    preconnect(&s.opts).unwrap();
    preconnect(&s.opts).unwrap();
    assert_eq!(accepted(&s), 2);
}

#[test]
fn connections_the_server_closed_are_replaced() {
    let s = serve(Some(Duration::from_millis(100)));
    preconnect(&s.opts).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    // A new pre-connect replaces the closed pair instead of counting it.
    preconnect(&s.opts).unwrap();
    assert_eq!(accepted(&s), 4);
    std::thread::sleep(Duration::from_millis(500));
    // A session finds the pair closed and connects afresh.
    let c = run(&s.opts);
    assert!(!c.down_preconnected && !c.up_preconnected);
    assert_eq!(accepted(&s), 6);
}

#[test]
fn preconnect_to_another_server_is_not_used() {
    let (a, b) = (serve(None), serve(None));
    preconnect(&a.opts).unwrap();
    let c = run(&b.opts);
    assert!(!c.down_preconnected && !c.up_preconnected);
    assert_eq!(accepted(&a), 2);
}

#[test]
fn preconnect_failure_is_reported_and_harmless() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let opts = Options {
        endpoint: Endpoint {
            host: "127.0.0.1".into(),
            port,
            tls: false,
            extra_roots: Vec::new(),
        },
        proxy: Proxy::Direct,
        ..Options::default()
    };
    assert!(preconnect(&opts).is_err());
}
