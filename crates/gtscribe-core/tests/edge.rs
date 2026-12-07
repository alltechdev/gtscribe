//! Edge cases on real sockets: HTTP quirks, TLS, proxies, session lifecycle.

use gtscribe_core::wire::{blobs, fields, frame, put_blob, put_integer, END_FRAME};
use gtscribe_core::{
    recognize, CancelToken, Channel, Endpoint, Error, Options, Proxy, StreamingSession,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn blob(n: u64, b: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    put_blob(&mut v, n, b);
    v
}

fn fin(text: &str) -> Vec<u8> {
    let mut m = blob(
        1_253_625,
        &blob(1, &blob(3, &blob(3, &blob(1, text.as_bytes())))),
    );
    put_integer(&mut m, 1, 1);
    frame(&m).unwrap()
}

#[derive(Clone)]
enum Act {
    Reply(u16, Vec<u8>),
    /// Exact bytes to send after the request has been read.
    Raw(Vec<u8>),
    /// Read forever, never answer.
    Hang,
    /// Stop reading after the request head, never answer.
    Stall,
    /// Answer with this status before reading the body, then keep reading.
    Early(u16),
    /// Close the connection right after the request head while the counter
    /// is above zero (decrementing it), otherwise behave as the inner action.
    Flaky(Arc<std::sync::atomic::AtomicUsize>, Box<Act>),
    /// Read this many bytes of the request body, then close the connection
    /// (a connection lost partway through the upload).
    CutAfter(usize),
    /// Behave as the first action while the counter is above zero
    /// (decrementing it), then as the second.
    First(Arc<std::sync::atomic::AtomicUsize>, Box<Act>, Box<Act>),
    /// After the request has been read, send each piece after waiting the
    /// given number of milliseconds.
    Timed(Vec<(u64, Vec<u8>)>),
}

#[derive(Default)]
struct Log {
    order: Vec<String>,
    pairs: Vec<String>,
    ups: Vec<Vec<u8>>,
    closed: usize,
}

fn chunked_body<R: BufRead>(r: &mut R) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return body;
        }
        let Ok(size) = usize::from_str_radix(line.trim(), 16) else {
            return body;
        };
        let mut data = vec![0u8; size + 2];
        if r.read_exact(&mut data).is_err() || size == 0 {
            return body;
        }
        body.extend_from_slice(&data[..size]);
    }
}

/// Take one from a counter unless it is at zero.
fn take_one(left: &std::sync::atomic::AtomicUsize) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    let mut now = left.load(SeqCst);
    while now > 0 {
        match left.compare_exchange(now, now - 1, SeqCst, SeqCst) {
            Ok(_) => return true,
            Err(seen) => now = seen,
        }
    }
    false
}

fn handle<S: Read + Write>(
    stream: S,
    up: Act,
    down: Act,
    log: Arc<Mutex<Log>>,
    head_read: std::sync::mpsc::Sender<()>,
) {
    let mut r = BufReader::new(stream);
    let mut first = String::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if first.is_empty() {
            first = line;
        }
    }
    if first.is_empty() {
        return;
    }
    let is_up = first.contains("/up?");
    {
        let mut l = log.lock().unwrap();
        l.order.push(if is_up { "up" } else { "down" }.into());
        l.pairs.push(
            first
                .split("pair=")
                .nth(1)
                .unwrap_or("")
                .split(' ')
                .next()
                .unwrap_or("")
                .into(),
        );
    }
    let _ = head_read.send(());
    let drain = |r: &mut BufReader<S>| {
        let mut sink = [0u8; 4096];
        while r.read(&mut sink).unwrap_or(0) > 0 {}
    };
    let mut act = if is_up { up } else { down };
    if let Act::First(left, first, then) = act {
        act = if take_one(&left) { *first } else { *then };
    }
    if let Act::Flaky(left, then) = act {
        if take_one(&left) {
            return; // dropping the stream closes the connection
        }
        act = *then;
    }
    match act {
        Act::CutAfter(n) => {
            let mut left = n;
            let mut buf = [0u8; 4096];
            while left > 0 {
                match r.read(&mut buf[..left.min(4096)]) {
                    Ok(0) | Err(_) => break,
                    Ok(k) => left -= k,
                }
            }
            // Dropping the stream with the rest of the upload unread resets it.
        }
        Act::Stall => loop {
            std::thread::sleep(Duration::from_secs(3600));
        },
        Act::Hang => {
            drain(&mut r);
            log.lock().unwrap().closed += 1;
        }
        Act::Early(status) => {
            let _ = r
                .get_mut()
                .write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\n\r\n").as_bytes());
            drain(&mut r);
        }
        act => {
            if is_up {
                let body = chunked_body(&mut r);
                log.lock().unwrap().ups.push(body);
            }
            if let Act::Timed(pieces) = act {
                let w = r.get_mut();
                for (wait, bytes) in pieces {
                    std::thread::sleep(Duration::from_millis(wait));
                    if w.write_all(&bytes).and_then(|()| w.flush()).is_err() {
                        break;
                    }
                }
                return;
            }
            let bytes = match act {
                Act::Raw(b) => b,
                Act::Reply(status, body) => {
                    let mut out = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    )
                    .into_bytes();
                    out.extend(body);
                    out
                }
                _ => unreachable!(),
            };
            let w = r.get_mut();
            let _ = w.write_all(&bytes);
            let _ = w.flush();
        }
    }
}

fn tls_server_config(
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> (Arc<rustls::ServerConfig>, Vec<u8>) {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let cert = ck.cert.der().to_vec();
    let key = rustls::pki_types::PrivateKeyDer::try_from(ck.key_pair.serialize_der()).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone().into()], key)
        .unwrap();
    (Arc::new(cfg), cert)
}

fn spawn(up: Act, down: Act, tls: Option<Arc<rustls::ServerConfig>>) -> (u16, Arc<Mutex<Log>>) {
    spawn_on(TcpListener::bind("127.0.0.1:0").unwrap(), up, down, tls)
}

fn spawn_on(
    listener: TcpListener,
    up: Act,
    down: Act,
    tls: Option<Arc<rustls::ServerConfig>>,
) -> (u16, Arc<Mutex<Log>>) {
    let port = listener.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Log::default()));
    let log2 = log.clone();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(sock) = sock else { return };
            let (up, down, log, tls) = (up.clone(), down.clone(), log2.clone(), tls.clone());
            let (tx, _rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || match tls {
                Some(cfg) => {
                    let conn = rustls::ServerConnection::new(cfg).unwrap();
                    handle(rustls::StreamOwned::new(conn, sock), up, down, log, tx)
                }
                None => handle(sock, up, down, log, tx),
            });
        }
    });
    (port, log)
}

fn plain(port: u16) -> Options {
    Options {
        endpoint: Endpoint {
            host: "127.0.0.1".into(),
            port,
            tls: false,
            extra_roots: Vec::new(),
        },
        proxy: Proxy::Direct,
        retries: 0,
        trailing_silence: Duration::ZERO,
        ..Options::default()
    }
}

fn serve(up: Act, down: Act) -> (Options, Arc<Mutex<Log>>) {
    let (port, log) = spawn(up, down, None);
    (plain(port), log)
}

const PCM: &[u8] = &[1, 0, 2, 0];
fn empty() -> Act {
    Act::Reply(200, Vec::new())
}
fn hello() -> Act {
    Act::Reply(200, fin("hello"))
}

// ------------------------------------------------------------------ HTTP

#[test]
fn body_delimited_by_connection_close() {
    let mut raw = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    raw.extend(fin("closed"));
    let (o, _) = serve(empty(), Act::Raw(raw));
    assert_eq!(recognize(PCM, false, &o, |_| {}).unwrap().text, "closed");
}

#[test]
fn interim_100_continue_and_lowercase_headers() {
    let body = fin("continued");
    let mut raw = format!(
        "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend(body);
    let (o, _) = serve(empty(), Act::Raw(raw));
    assert_eq!(recognize(PCM, false, &o, |_| {}).unwrap().text, "continued");
}

#[test]
fn lowercase_chunked_with_chunk_extensions_and_trailers() {
    let body = fin("extended");
    let (a, b) = body.split_at(5);
    let mut raw = b"HTTP/1.1 200 OK\r\ntransfer-encoding: Chunked\r\n\r\n".to_vec();
    raw.extend(format!("{:X};name=value\r\n", a.len()).bytes());
    raw.extend(a);
    raw.extend(format!("\r\n{:x}\r\n", b.len()).bytes());
    raw.extend(b);
    raw.extend(b"\r\n0\r\nTrailer: x\r\n\r\n");
    let (o, _) = serve(empty(), Act::Raw(raw));
    assert_eq!(recognize(PCM, false, &o, |_| {}).unwrap().text, "extended");
}

#[test]
fn garbage_instead_of_http() {
    for raw in [
        &b"garbage\r\n\r\n"[..],
        b"\x00\x01\x02\xff\r\n\r\n",
        b"HTTP/1.1 abc OK\r\n\r\n",
        b"",
    ] {
        let (o, _) = serve(empty(), Act::Raw(raw.to_vec()));
        let e = recognize(PCM, false, &o, |_| {}).unwrap_err();
        assert!(matches!(e, Error::Protocol(_)), "{raw:?}: {e:?}");
        let (o, _) = serve(Act::Raw(raw.to_vec()), hello());
        let e = recognize(PCM, false, &o, |_| {}).unwrap_err();
        assert!(matches!(e, Error::Protocol(_)), "up {raw:?}: {e:?}");
    }
}

#[test]
fn bad_chunk_size_is_an_error() {
    let raw =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nabc\r\n0\r\n\r\n".to_vec();
    let (o, _) = serve(empty(), Act::Raw(raw));
    assert!(recognize(PCM, false, &o, |_| {}).is_err());
}

#[test]
fn server_answers_early_while_audio_uploads() {
    let (o, _) = serve(Act::Early(403), hello());
    let pcm = vec![0u8; 320_000];
    let e = recognize(&pcm[..], false, &o, |_| {}).unwrap_err();
    assert!(
        matches!(
            e,
            Error::Http {
                route: "up",
                status: 403
            }
        ),
        "{e:?}"
    );
}

#[test]
fn dns_failure() {
    let mut o = plain(9);
    o.endpoint.host = "no-such-host.invalid".into();
    let t = Instant::now();
    let e = recognize(PCM, false, &o, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Io(_)), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(12));
}

#[test]
fn failed_connect_is_retried_after_a_pause() {
    // Nothing listens on the port at first (connection refused), as while a
    // phone changes networks; the server comes up 300 ms later.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        spawn_on(
            TcpListener::bind(("127.0.0.1", port)).unwrap(),
            empty(),
            hello(),
            None,
        );
    });
    let capture = Arc::new(Mutex::new(gtscribe_core::Capture::default()));
    let o = Options {
        retries: 2,
        capture: Some(capture.clone()),
        ..plain(port)
    };
    let start = Instant::now();
    assert_eq!(recognize(PCM, false, &o, |_| {}).unwrap().text, "hello");
    let c = capture.lock().unwrap();
    // Audio time starts with the session that delivered the result.
    assert!(c.audio_started.unwrap() >= start + Duration::from_millis(300));
    // Windows does not refuse a connection to a closed local port at once:
    // it tries again for about two seconds, so its first attempt connects
    // once the server is up. That a failed connect is retried is checked on
    // every platform by the client's unit tests.
    if cfg!(windows) && c.attempts == 1 {
        return;
    }
    assert_eq!(c.attempts, 2);
    assert!(
        c.retried_after[0].starts_with("network: ")
            && c.retried_after[0].contains("cannot connect"),
        "{:?}",
        c.retried_after
    );
}

#[test]
fn pair_and_request_ids_are_fresh_v4() {
    let (o, log) = serve(empty(), hello());
    for _ in 0..3 {
        recognize(PCM, false, &o, |_| {}).unwrap();
    }
    let log = log.lock().unwrap();
    assert_eq!(log.order.iter().filter(|r| *r == "down").count(), 3);
    assert_eq!(log.order.iter().filter(|r| *r == "up").count(), 3);
    let mut ids = Vec::new();
    for up in log.ups.iter() {
        // Every pair appears exactly twice: once per connection.
        let header = &up[14..14 + 225];
        let _ = header;
        let pair = log
            .pairs
            .iter()
            .find(|p| log.pairs.iter().filter(|q| q == p).count() == 2 && !ids.contains(*p))
            .unwrap();
        assert_eq!(pair.len(), 32);
        assert!(pair.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(&pair[12..13], "4");
        assert!(matches!(&pair[16..17], "8" | "9" | "a" | "b"));
        let header = &up[14..14 + 225];
        let id = blobs(
            &fields(blobs(&fields(header).unwrap(), 27_423_252)[0]).unwrap(),
            1,
        )[0];
        let id = std::str::from_utf8(id).unwrap().to_owned();
        assert_eq!(id.len(), 36);
        assert_eq!(id.matches('-').count(), 4);
        assert_eq!(&id[14..15], "4");
        assert_ne!(&id.replace('-', ""), pair);
        ids.push(id);
        ids.push(pair.clone());
    }
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len());
}

struct OneByte<'a>(&'a [u8]);
impl Read for OneByte<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.0.is_empty() || buf.is_empty() {
            return Ok(0);
        }
        buf[0] = self.0[0];
        self.0 = &self.0[1..];
        Ok(1)
    }
}

fn upload_pcm(body: &[u8]) -> Vec<u8> {
    let mut off = 14 + 225;
    let mut pcm = Vec::new();
    while off < body.len() - 8 {
        let len = u32::from_be_bytes(body[off..off + 4].try_into().unwrap()) as usize;
        let outer = fields(&body[off + 4..off + 4 + len]).unwrap();
        pcm.extend_from_slice(blobs(&fields(blobs(&outer, 293_101)[0]).unwrap(), 1)[0]);
        off += 4 + len;
    }
    assert_eq!(&body[off..], &END_FRAME);
    pcm
}

#[test]
fn one_byte_reader_conserves_pcm() {
    let data: Vec<u8> = (0..5000usize).map(|i| (i % 251) as u8).collect();
    let (o, log) = serve(empty(), hello());
    recognize(OneByte(&data), false, &o, |_| {}).unwrap();
    assert_eq!(upload_pcm(&log.lock().unwrap().ups[0]), data);
    let odd = &data[..4999];
    assert!(matches!(
        recognize(OneByte(odd), false, &o, |_| {}),
        Err(Error::Protocol(_))
    ));
}

#[test]
fn results_on_both_channels_are_never_merged() {
    let (o, _) = serve(
        Act::Reply(200, fin("from up")),
        Act::Reply(200, fin("from down")),
    );
    let mut partials = Vec::new();
    let r = recognize(PCM, false, &o, |t| partials.push(t.to_owned())).unwrap();
    assert_eq!((r.channel, r.text.as_str()), (Channel::Up, "from up"));
}

// ------------------------------------------------------------------- TLS

fn tls_opts(port: u16, host: &str, roots: Vec<Vec<u8>>) -> Options {
    Options {
        endpoint: Endpoint {
            host: host.into(),
            port,
            tls: true,
            extra_roots: roots,
        },
        proxy: Proxy::Direct,
        retries: 0,
        trailing_silence: Duration::ZERO,
        ..Options::default()
    }
}

#[test]
fn full_session_over_tls13_and_tls12() {
    for versions in [
        &[&rustls::version::TLS13][..],
        &[&rustls::version::TLS12][..],
    ] {
        let (cfg, cert) = tls_server_config(versions);
        let (port, log) = spawn(empty(), hello(), Some(cfg));
        let data: Vec<u8> = (0..20_000usize).map(|i| (i % 249) as u8).collect();
        let r = recognize(
            &data[..],
            false,
            &tls_opts(port, "localhost", vec![cert]),
            |_| {},
        )
        .unwrap();
        assert_eq!(r.text, "hello");
        assert_eq!(upload_pcm(&log.lock().unwrap().ups[0]), data);
    }
}

#[test]
fn later_sessions_resume_the_tls_session() {
    for versions in [
        &[&rustls::version::TLS13][..],
        &[&rustls::version::TLS12][..],
    ] {
        let (cfg, cert) = tls_server_config(versions);
        let (port, _) = spawn(empty(), hello(), Some(cfg));
        let mut seen = Vec::new();
        for _ in 0..3 {
            let capture = Arc::new(Mutex::new(gtscribe_core::Capture::default()));
            let opts = Options {
                capture: Some(capture.clone()),
                ..tls_opts(port, "localhost", vec![cert.clone()])
            };
            assert_eq!(recognize(PCM, false, &opts, |_| {}).unwrap().text, "hello");
            let c = capture.lock().unwrap();
            seen.push((c.down_tls_resumed, c.up_tls_resumed));
        }
        // The first session's two connections start together, before any
        // session exists to resume; if one happens to finish its handshake
        // before the other begins, that other may already resume (seen on
        // Windows). Every later connection resumes.
        assert!(
            seen[0] != (Some(true), Some(true)) && seen[0].0.is_some() && seen[0].1.is_some(),
            "{versions:?}: {:?}",
            seen[0]
        );
        assert_eq!(seen[1..], [(Some(true), Some(true)); 2], "{versions:?}");
    }
}

#[test]
fn preconnected_tls_connections_are_used() {
    // A TLS 1.3 server sends session tickets after the handshake; they are
    // waiting on the pre-opened connections and must not make them look used.
    for versions in [
        &[&rustls::version::TLS13][..],
        &[&rustls::version::TLS12][..],
    ] {
        let (cfg, cert) = tls_server_config(versions);
        let (port, _) = spawn(empty(), hello(), Some(cfg));
        let capture = Arc::new(Mutex::new(gtscribe_core::Capture::default()));
        let opts = Options {
            capture: Some(capture.clone()),
            ..tls_opts(port, "localhost", vec![cert.clone()])
        };
        gtscribe_core::preconnect(&opts).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(recognize(PCM, false, &opts, |_| {}).unwrap().text, "hello");
        let c = capture.lock().unwrap();
        assert!(c.down_preconnected && c.up_preconnected, "{versions:?}");
    }
}

#[test]
fn untrusted_certificate_rejected() {
    let (cfg, _) = tls_server_config(rustls::ALL_VERSIONS);
    let (port, log) = spawn(empty(), hello(), Some(cfg));
    let e = recognize(PCM, false, &tls_opts(port, "localhost", vec![]), |_| {}).unwrap_err();
    assert!(matches!(e, Error::Tls(_)), "{e:?}");
    assert!(
        log.lock().unwrap().ups.is_empty(),
        "no audio may be sent to an untrusted server"
    );
}

#[test]
fn wrong_hostname_certificate_rejected() {
    let (cfg, cert) = tls_server_config(rustls::ALL_VERSIONS);
    let (port, log) = spawn(empty(), hello(), Some(cfg));
    let e = recognize(PCM, false, &tls_opts(port, "127.0.0.1", vec![cert]), |_| {}).unwrap_err();
    assert!(matches!(e, Error::Tls(_)), "{e:?}");
    assert!(log.lock().unwrap().ups.is_empty());
}

#[test]
fn plaintext_server_on_tls_endpoint_fails_cleanly() {
    let (port, _) = spawn(empty(), hello(), None);
    let e = recognize(PCM, false, &tls_opts(port, "localhost", vec![]), |_| {}).unwrap_err();
    assert!(
        matches!(e, Error::Tls(_) | Error::Io(_) | Error::Protocol(_)),
        "{e:?}"
    );
}

// ----------------------------------------------------------------- proxy

/// A CONNECT proxy that records the request and answers with `reply`
/// (`None` = never answer).
fn fake_proxy(reply: Option<&'static str>) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { return };
            let seen = seen2.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(sock.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                seen.lock().unwrap().push(head);
                match reply {
                    Some(text) => {
                        let _ = sock.write_all(text.as_bytes());
                    }
                    None => {
                        let mut sink = [0u8; 64];
                        while r.read(&mut sink).unwrap_or(0) > 0 {}
                    }
                }
            });
        }
    });
    (port, seen)
}

#[test]
fn proxy_refusal_is_a_clear_error() {
    for (reply, code) in [
        ("HTTP/1.1 403 Forbidden\r\n\r\n", "403"),
        ("HTTP/1.1 407 Proxy Authentication Required\r\n\r\n", "407"),
    ] {
        let (port, seen) = fake_proxy(Some(reply));
        let mut o = tls_opts(443, "www.google.com", vec![]);
        o.proxy = Proxy::Url(format!("http://127.0.0.1:{port}"));
        let e = recognize(PCM, false, &o, |_| {}).unwrap_err();
        assert!(matches!(&e, Error::Proxy(m) if m.contains(code)), "{e:?}");
        let seen = seen.lock().unwrap();
        assert!(
            seen[0]
                .starts_with("CONNECT www.google.com:443 HTTP/1.1\r\nHost: www.google.com:443\r\n"),
            "{seen:?}"
        );
        assert!(!seen[0].contains("Proxy-Authorization"));
    }
}

#[test]
fn proxy_basic_auth_header() {
    let (port, seen) = fake_proxy(Some("HTTP/1.1 403 Forbidden\r\n\r\n"));
    let mut o = tls_opts(443, "www.google.com", vec![]);
    o.proxy = Proxy::Url(format!("http://user:p@ss:word@127.0.0.1:{port}/"));
    assert!(matches!(
        recognize(PCM, false, &o, |_| {}),
        Err(Error::Proxy(_))
    ));
    // base64("user:p@ss:word")
    assert!(seen.lock().unwrap()[0].contains("Proxy-Authorization: Basic dXNlcjpwQHNzOndvcmQ=\r\n"));
}

#[test]
fn malformed_proxy_urls_rejected() {
    for url in [
        "socks5://127.0.0.1:1080",
        "https://127.0.0.1:8080",
        "127.0.0.1:8080",
        "http://",
        "http://host:notaport",
    ] {
        let mut o = tls_opts(443, "www.google.com", vec![]);
        o.proxy = Proxy::Url(url.into());
        let e = recognize(PCM, false, &o, |_| {}).unwrap_err();
        assert!(matches!(e, Error::Proxy(_)), "{url}: {e:?}");
    }
}

#[test]
fn silent_proxy_times_out() {
    let (port, _) = fake_proxy(None);
    let mut o = tls_opts(443, "www.google.com", vec![]);
    o.proxy = Proxy::Url(format!("http://127.0.0.1:{port}"));
    o.read_timeout = Duration::from_millis(300);
    let t = Instant::now();
    let e = recognize(PCM, false, &o, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(3));
}

#[test]
fn proxy_from_env_is_used_and_direct_ignores_it() {
    let (pport, seen) = fake_proxy(Some("HTTP/1.1 403 Forbidden\r\n\r\n"));
    let (cfg, cert) = tls_server_config(rustls::ALL_VERSIONS);
    let (port, _) = spawn(empty(), hello(), Some(cfg));
    // Only this test touches the variable; every other test passes an explicit proxy mode.
    std::env::set_var("HTTPS_PROXY", format!("http://127.0.0.1:{pport}"));
    let mut o = tls_opts(port, "localhost", vec![cert]);
    o.proxy = Proxy::Direct;
    assert_eq!(recognize(PCM, false, &o, |_| {}).unwrap().text, "hello");
    assert!(
        seen.lock().unwrap().is_empty(),
        "Direct must not touch the proxy"
    );
    o.proxy = Proxy::FromEnv;
    assert!(matches!(
        recognize(PCM, false, &o, |_| {}),
        Err(Error::Proxy(_))
    ));
    // Both connections are opened in parallel, so one or two CONNECTs arrive.
    let seen = seen.lock().unwrap();
    assert!((1..=2).contains(&seen.len()), "{seen:?}");
    assert!(seen
        .iter()
        .all(|c| c.starts_with(&format!("CONNECT localhost:{port} "))));
}

// ---------------------------------------------- cancel, deadline, callbacks

#[test]
fn zero_timeout_rejected() {
    let (mut o, log) = serve(empty(), hello());
    o.timeout = Some(Duration::ZERO);
    assert!(matches!(
        recognize(PCM, false, &o, |_| {}),
        Err(Error::Protocol(_))
    ));
    assert!(log.lock().unwrap().order.is_empty());
}

#[test]
fn cancel_during_paced_wait() {
    let (mut o, _) = serve(empty(), hello());
    o.cancel = CancelToken::new();
    let token = o.cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        token.cancel();
    });
    let pcm = vec![0u8; 32_000 * 10];
    let t = Instant::now();
    assert!(recognize(&pcm[..], true, &o, |_| {})
        .unwrap_err()
        .is_cancelled());
    assert!(
        t.elapsed() < Duration::from_millis(1500),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn panicking_callback_aborts_cleanly() {
    let (o, _) = serve(empty(), hello());
    let t = Instant::now();
    let e = recognize(PCM, false, &o, |_| panic!("callback bug")).unwrap_err();
    assert!(matches!(e, Error::Callback), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(3));
    // The same on the /up result path.
    let (o, _) = serve(hello(), Act::Hang);
    let e = recognize(PCM, false, &o, |_| panic!("callback bug")).unwrap_err();
    assert!(matches!(e, Error::Callback), "{e:?}");
    // And the library still works afterwards.
    let (o, _) = serve(empty(), hello());
    assert_eq!(recognize(PCM, false, &o, |_| {}).unwrap().text, "hello");
}

#[cfg(target_os = "linux")]
fn thread_count() -> usize {
    std::fs::read_dir("/proc/self/task").unwrap().count()
}
#[cfg(target_os = "linux")]
fn fd_count() -> usize {
    std::fs::read_dir("/proc/self/fd").unwrap().count()
}

#[cfg(target_os = "linux")]
#[test]
fn no_threads_or_sockets_leak_after_many_sessions() {
    // Own process state is shared with other tests in this binary, so use
    // generous bounds: 300 sessions would leak 600+ of each if anything leaked.
    let (o, _) = serve(empty(), hello());
    let (ho, _) = serve(Act::Hang, Act::Hang);
    recognize(PCM, false, &o, |_| {}).unwrap();
    let (t0, f0) = (thread_count(), fd_count());
    for i in 0..300 {
        match i % 3 {
            0 => {
                recognize(PCM, false, &o, |_| {}).unwrap();
            }
            1 => {
                let mut h = ho.clone();
                h.timeout = Some(Duration::from_millis(30));
                assert!(recognize(PCM, false, &h, |_| {}).is_err());
            }
            _ => {
                let mut s = StreamingSession::start(o.clone(), |_| {}).unwrap();
                s.write(PCM).unwrap();
                s.finish().unwrap();
            }
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    let (t1, f1) = (thread_count(), fd_count());
    assert!(t1 < t0 + 60, "threads {t0} -> {t1}");
    assert!(f1 < f0 + 60, "fds {f0} -> {f1}");
}

// ------------------------------------------------------ streaming session

#[test]
fn queue_full_backpressure_and_cancel_of_blocked_write() {
    let (mut o, _) = serve(Act::Stall, Act::Hang);
    o.read_timeout = Duration::from_secs(60);
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    let big = vec![0u8; 1 << 20];
    let mut full = false;
    for _ in 0..400 {
        if !s.try_write(&big).unwrap() {
            full = true;
            break;
        }
    }
    assert!(full, "queue never reported full");
    // A blocking write waits (back-pressure) until the session is cancelled.
    let token = s.cancel_token();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        token.cancel();
    });
    let t = Instant::now();
    // The worker may still take an item or two; keep writing until blocked.
    let e = (0..200)
        .find_map(|_| s.write(&big).err())
        .expect("write never blocked until cancel");
    assert!(e.is_cancelled(), "{e:?}");
    assert!(
        t.elapsed() >= Duration::from_millis(250) && t.elapsed() < Duration::from_secs(3),
        "{:?}",
        t.elapsed()
    );
    // After the end, further writes keep failing and finish reports it too.
    assert!(s.write(PCM).is_err());
    assert!(s.try_write(PCM).is_err());
    assert!(s.finish().is_err());
}

#[test]
fn finish_returns_promptly_on_cancel_while_the_session_thread_is_stuck() {
    // The session thread is held in the partial callback, where closing the
    // sockets cannot reach it (as a socket call that ignores shutdown would
    // hold it on some systems): finish still returns soon after the cancel.
    let partial = frame(&blob(
        1_253_625,
        &blob(1, &blob(4, &blob(1, &blob(1, b"hel")))),
    ))
    .unwrap();
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        partial.len()
    )
    .into_bytes();
    raw.extend(partial);
    raw.extend(b"\r\n");
    let (mut o, _) = serve(Act::Hang, Act::Raw(raw));
    o.read_timeout = Duration::from_secs(60);
    let (entered_tx, entered) = std::sync::mpsc::channel();
    let mut s = StreamingSession::start(o, move |_| {
        let _ = entered_tx.send(());
        std::thread::sleep(Duration::from_secs(5));
    })
    .unwrap();
    s.write(PCM).unwrap();
    entered
        .recv_timeout(Duration::from_secs(5))
        .expect("partial delivered");
    let token = s.cancel_token();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        token.cancel();
    });
    let t = Instant::now();
    let e = s.finish().unwrap_err();
    assert!(e.is_cancelled(), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
}

#[test]
fn finish_returns_promptly_at_the_deadline_while_the_session_thread_is_stuck() {
    let partial = frame(&blob(
        1_253_625,
        &blob(1, &blob(4, &blob(1, &blob(1, b"hel")))),
    ))
    .unwrap();
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        partial.len()
    )
    .into_bytes();
    raw.extend(partial);
    raw.extend(b"\r\n");
    let (mut o, _) = serve(Act::Hang, Act::Raw(raw));
    o.read_timeout = Duration::from_secs(60);
    o.timeout = Some(Duration::from_millis(800));
    let mut s = StreamingSession::start(o, |_| std::thread::sleep(Duration::from_secs(5))).unwrap();
    s.write(PCM).unwrap();
    let t = Instant::now();
    let e = s.finish().unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
}

#[test]
fn dropped_session_is_cancelled_and_closes_connections() {
    let (o, log) = serve(Act::Hang, Act::Hang);
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    s.write(PCM).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(log.lock().unwrap().closed, 0);
    drop(s);
    let t = Instant::now();
    while log.lock().unwrap().closed < 2 {
        assert!(
            t.elapsed() < Duration::from_secs(3),
            "connections not closed after drop"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn finish_with_no_audio() {
    let (o, log) = serve(empty(), hello());
    let s = StreamingSession::start(o, |_| {}).unwrap();
    assert_eq!(s.finish().unwrap().text, "hello");
    let log = log.lock().unwrap();
    assert_eq!(log.ups[0].len(), 14 + 225 + 8);
    assert!(upload_pcm(&log.ups[0]).is_empty());
}

#[test]
fn empty_writes_are_ignored() {
    let (o, log) = serve(empty(), hello());
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    s.write(&[]).unwrap();
    assert!(s.try_write(&[]).unwrap());
    s.write(&[7]).unwrap();
    s.write(&[]).unwrap();
    s.write(&[8]).unwrap();
    s.finish().unwrap();
    assert_eq!(upload_pcm(&log.lock().unwrap().ups[0]), [7, 8]);
}

// ------------------------------------------------------------------ retry

fn flaky(drops: usize, then: Act) -> (Act, Arc<std::sync::atomic::AtomicUsize>) {
    let counter = Arc::new(std::sync::atomic::AtomicUsize::new(drops));
    (Act::Flaky(counter.clone(), Box::new(then)), counter)
}

/// Sessions the server saw start. Every attempt sends its /down request;
/// an attempt that fails early may close /up before sending anything on it.
/// The server records requests on its own threads, so wait for the expected
/// count and then a little longer to catch any extra attempt.
fn attempts(log: &Arc<Mutex<Log>>, expected: usize) -> usize {
    let count = || {
        log.lock()
            .unwrap()
            .order
            .iter()
            .filter(|r| *r == "down")
            .count()
    };
    let t = Instant::now();
    while count() < expected && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(150));
    count()
}

fn sample(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 37 % 251) as u8).collect()
}

#[test]
fn dropped_startup_is_retried_with_a_fresh_pair_and_full_audio() {
    for drops in [1, 2] {
        let (up, _) = flaky(drops, empty());
        let (down, _) = flaky(drops, hello());
        let (mut o, log) = serve(up, down);
        o.retries = 2;
        let data = sample(10_000);
        let mut partials = Vec::new();
        let r = recognize(&data[..], false, &o, |t| partials.push(t.to_owned())).unwrap();
        assert_eq!(r.text, "hello");
        assert_eq!(partials, ["hello"]);
        assert_eq!(attempts(&log, drops + 1), drops + 1);
        let log = log.lock().unwrap();
        let unique: std::collections::HashSet<_> = log.pairs.iter().collect();
        assert_eq!(unique.len(), drops + 1, "each attempt needs its own pair");
        assert_eq!(log.ups.len(), 1);
        assert_eq!(
            upload_pcm(&log.ups[0]),
            data,
            "replayed audio must be complete and not duplicated"
        );
    }
}

#[test]
fn connection_lost_partway_through_a_real_time_upload_is_recovered() {
    // The first session's /up is cut after about a second of audio, before
    // any result; /down stays silent. The session starts again, replays
    // everything written so far, and the rest follows on the new pair.
    let first = |a: Act, b: Act| {
        Act::First(
            Arc::new(std::sync::atomic::AtomicUsize::new(1)),
            Box::new(a),
            Box::new(b),
        )
    };
    let (mut o, log) = serve(
        first(Act::CutAfter(40_000), empty()),
        first(Act::Hang, hello()),
    );
    o.retries = 2;
    o.read_timeout = Duration::from_secs(10);
    let capture = Arc::new(Mutex::new(gtscribe_core::Capture::default()));
    o.capture = Some(capture.clone());
    let data = sample(32_000 * 4);
    let mut partials = Vec::new();
    let mut s = StreamingSession::start(o, move |t| partials.push(t.to_owned())).unwrap();
    for chunk in data.chunks(3_200) {
        s.write(chunk).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    let r = s.finish().unwrap();
    assert_eq!(r.text, "hello");
    assert_eq!(attempts(&log, 2), 2);
    let log = log.lock().unwrap();
    assert_eq!(
        log.ups.len(),
        1,
        "only the second session's upload completes"
    );
    assert_eq!(
        upload_pcm(&log.ups[0]),
        data,
        "every sample reaches the new session, once"
    );
    let c = capture.lock().unwrap();
    assert_eq!(c.attempts, 2);
    assert_eq!(c.retried_after.len(), 1, "{:?}", c.retried_after);
    assert!(
        c.retried_after[0].starts_with("network: "),
        "{:?}",
        c.retried_after
    );
}

#[test]
fn retries_can_be_disabled_and_are_bounded() {
    let (up, _) = flaky(1, empty());
    let (down, _) = flaky(1, hello());
    let (o, log) = serve(up, down); // retries: 0
    assert!(recognize(PCM, false, &o, |_| {}).is_err());
    assert_eq!(attempts(&log, 1), 1);

    let (up, _) = flaky(100, empty());
    let (down, _) = flaky(100, hello());
    let (mut o, log) = serve(up, down);
    o.retries = 2;
    let e = recognize(PCM, false, &o, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Protocol(_) | Error::Io(_)), "{e:?}");
    assert_eq!(attempts(&log, 3), 3, "exactly three attempts");
}

#[test]
fn no_retry_once_a_partial_was_delivered() {
    // /down delivers a partial and then the connection dies.
    let partial = frame(&blob(
        1_253_625,
        &blob(1, &blob(4, &blob(1, &blob(1, b"hel")))),
    ))
    .unwrap();
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        partial.len()
    )
    .into_bytes();
    raw.extend(partial);
    raw.extend(b"\r\n");
    let (mut o, log) = serve(empty(), Act::Raw(raw));
    o.retries = 5;
    let mut partials = Vec::new();
    assert!(recognize(PCM, false, &o, |t| partials.push(t.to_owned())).is_err());
    assert_eq!(partials, ["hel"]);
    assert_eq!(attempts(&log, 1), 1, "a retry here could duplicate text");
}

#[test]
fn no_retry_for_http_errors_bad_audio_or_cancel() {
    let (mut o, log) = serve(Act::Reply(403, vec![]), Act::Reply(403, vec![]));
    o.retries = 5;
    assert!(matches!(
        recognize(PCM, false, &o, |_| {}),
        Err(Error::Http { .. })
    ));
    assert_eq!(attempts(&log, 1), 1);

    let (up, _) = flaky(100, empty());
    let (down, _) = flaky(100, hello());
    let (mut o, log) = serve(up, down);
    o.retries = 5;
    assert!(matches!(
        recognize(&[1u8, 2, 3][..], false, &o, |_| {}),
        Err(Error::Protocol(_))
    ));
    assert!(attempts(&log, 1) <= 1, "odd PCM must not be retried");

    // Endless drops with a deadline: the deadline is what gets reported.
    let (up, _) = flaky(usize::MAX, empty());
    let (down, _) = flaky(usize::MAX, hello());
    let (mut o, _) = serve(up, down);
    o.retries = u32::MAX;
    o.timeout = Some(Duration::from_millis(700));
    let t = Instant::now();
    let e = recognize(PCM, false, &o, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(3));
}

#[test]
fn streaming_session_replays_audio_after_a_dropped_start() {
    let (up, counter) = flaky(1, empty());
    let (down, _) = flaky(1, hello());
    let (mut o, log) = serve(up, down);
    o.retries = 2;
    let data = sample(64_001 * 2);
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    for (i, piece) in data.chunks(1601).enumerate() {
        s.write(piece).unwrap();
        if i % 10 == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(s.finish().unwrap().text, "hello");
    assert_eq!(counter.load(std::sync::atomic::Ordering::SeqCst), 0);
    let log = log.lock().unwrap();
    assert_eq!(upload_pcm(log.ups.last().unwrap()), data);
}

#[test]
fn paced_retry_resumes_pacing_after_the_replayed_audio() {
    // One second of audio; the first attempt is dropped at once.
    let (up, _) = flaky(1, empty());
    let (down, _) = flaky(1, hello());
    let (mut o, log) = serve(up, down);
    o.retries = 1;
    let data = sample(32_000);
    let t = Instant::now();
    recognize(&data[..], true, &o, |_| {}).unwrap();
    assert!(
        t.elapsed() < Duration::from_millis(2600),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(upload_pcm(&log.lock().unwrap().ups[0]), data);
}

// ------------------------------------------- a real-time session that is lost

fn first(n: usize, first: Act, then: Act) -> Act {
    Act::First(
        Arc::new(std::sync::atomic::AtomicUsize::new(n)),
        Box::new(first),
        Box::new(then),
    )
}

#[test]
fn silent_down_restarts_a_real_time_session_early() {
    // /down never answers on the first session. Without detection the whole
    // recording would be sent before anyone noticed.
    let (mut o, log) = serve(empty(), first(1, Act::Hang, hello()));
    o.retries = 1;
    o.down_ready_timeout = Duration::from_millis(300);
    let data = sample(32_000 * 3);
    let t = Instant::now();
    let r = recognize(&data[..], true, &o, |_| {}).unwrap();
    let took = t.elapsed();
    assert_eq!(r.text, "hello");
    // Three seconds of audio in real time, plus well under a second lost.
    assert!(
        took >= Duration::from_millis(2900) && took < Duration::from_millis(4200),
        "{took:?}"
    );
    assert_eq!(attempts(&log, 2), 2);
    let log = log.lock().unwrap();
    assert_eq!(
        upload_pcm(log.ups.last().unwrap()),
        data,
        "every sample must reach the second session"
    );
}

#[test]
fn silent_down_is_tolerated_within_the_limit_and_after_results() {
    // /down that simply answers late (here: only once the upload is done)
    // must not trigger a restart while within the limit.
    let (mut o, log) = serve(empty(), hello());
    o.retries = 3;
    o.down_ready_timeout = Duration::from_secs(5);
    assert_eq!(
        recognize(&sample(32_000)[..], true, &o, |_| {})
            .unwrap()
            .text,
        "hello"
    );
    assert_eq!(attempts(&log, 1), 1);
}

#[test]
fn dropped_down_restarts_at_once_but_an_http_error_on_down_does_not() {
    // Dropped: the session cannot succeed, so start over immediately.
    let (down, _) = flaky(1, hello());
    let (mut o, log) = serve(empty(), down);
    o.retries = 1;
    let data = sample(32_000 * 2);
    let t = Instant::now();
    assert_eq!(
        recognize(&data[..], true, &o, |_| {}).unwrap().text,
        "hello"
    );
    assert!(
        t.elapsed() < Duration::from_millis(3200),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(attempts(&log, 2), 2);

    // HTTP error on /down: the result can still arrive on /up, so carry on.
    let (mut o, log) = serve(hello(), Act::Reply(404, vec![]));
    o.retries = 3;
    let r = recognize(&sample(32_000)[..], true, &o, |_| {}).unwrap();
    assert_eq!((r.channel, r.text.as_str()), (Channel::Up, "hello"));
    assert_eq!(attempts(&log, 1), 1);
}

#[test]
fn server_error_at_the_end_is_recovered_by_replaying_the_audio() {
    // The first session swallows all the audio and then fails with 500.
    let (mut o, log) = serve(
        first(1, Act::Reply(500, vec![]), empty()),
        first(1, Act::Hang, hello()),
    );
    o.retries = 1;
    let data = sample(20_000);
    let mut partials = Vec::new();
    let r = recognize(&data[..], false, &o, |t| partials.push(t.to_owned())).unwrap();
    assert_eq!(r.text, "hello");
    assert_eq!(partials, ["hello"]);
    assert_eq!(attempts(&log, 2), 2);
    assert_eq!(upload_pcm(log.lock().unwrap().ups.last().unwrap()), data);

    // With retries off, or for a 4xx, the error is reported as before.
    let (o, _) = serve(Act::Reply(500, vec![]), Act::Hang);
    assert!(matches!(
        recognize(PCM, false, &o, |_| {}),
        Err(Error::Http {
            route: "up",
            status: 500
        })
    ));
    let (mut o, log) = serve(Act::Reply(400, vec![]), Act::Hang);
    o.retries = 3;
    assert!(matches!(
        recognize(PCM, false, &o, |_| {}),
        Err(Error::Http {
            route: "up",
            status: 400
        })
    ));
    assert_eq!(attempts(&log, 1), 1);
}

#[test]
fn trailing_silence_follows_the_last_audio() {
    let silence = vec![0u8; 16_000];
    for len in [5000usize, 3200, 2] {
        let (mut o, log) = serve(empty(), hello());
        o.trailing_silence = Duration::from_millis(500);
        let data = sample(len);
        recognize(&data[..], false, &o, |_| {}).unwrap();
        let sent = upload_pcm(&log.lock().unwrap().ups[0]);
        let audio = len / 2 * 2;
        assert_eq!(sent.len(), audio + silence.len());
        assert_eq!(&sent[..audio], &data[..audio]);
        assert_eq!(&sent[audio..], &silence[..]);
    }
    // A session, by default: half a second.
    let (mut o, log) = serve(empty(), hello());
    o.trailing_silence = Options::default().trailing_silence;
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    s.write(&[7, 8]).unwrap();
    s.finish().unwrap();
    let sent = upload_pcm(&log.lock().unwrap().ups[0]);
    assert_eq!((sent.len(), &sent[..2]), (2 + 16_000, &[7u8, 8][..]));
    assert!(sent[2..].iter().all(|&b| b == 0));
}

#[test]
fn no_trailing_silence_without_audio() {
    let (mut o, log) = serve(empty(), hello());
    o.trailing_silence = Duration::from_secs(1);
    recognize(&[][..], false, &o, |_| {}).unwrap();
    assert!(upload_pcm(&log.lock().unwrap().ups[0]).is_empty());
}

#[test]
fn trailing_silence_is_replayed_once_after_a_dropped_start() {
    let (up, _) = flaky(1, empty());
    let (down, _) = flaky(1, hello());
    let (mut o, log) = serve(up, down);
    o.retries = 2;
    o.trailing_silence = Duration::from_millis(250);
    let data = sample(10_000);
    assert_eq!(
        recognize(&data[..], false, &o, |_| {}).unwrap().text,
        "hello"
    );
    assert_eq!(attempts(&log, 2), 2);
    let log = log.lock().unwrap();
    let sent = upload_pcm(&log.ups[0]);
    assert_eq!(sent.len(), data.len() + 8000);
    assert_eq!(&sent[..data.len()], &data[..]);
    assert!(sent[data.len()..].iter().all(|&b| b == 0));
}

fn chunk(data: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    out
}

/// /down sends a partial every 100 ms for `partials` rounds and then the
/// final result; /up answers `up_after` ms after the upload.
fn slow_service(partials: usize, up_after: u64) -> (Options, Arc<Mutex<Log>>) {
    let mut down = vec![(
        0,
        b"HTTP/1.1 200 X\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
    )];
    for i in 0..partials {
        let text = format!("word{i}");
        let partial = frame(&blob(
            1_253_625,
            &blob(1, &blob(4, &blob(1, &blob(1, text.as_bytes())))),
        ))
        .unwrap();
        down.push((100, chunk(&partial)));
    }
    let mut last = chunk(&fin("done"));
    last.extend_from_slice(b"0\r\n\r\n");
    down.push((100, last));
    let up = Act::Timed(vec![(
        up_after,
        b"HTTP/1.1 200 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
    )]);
    let (mut o, log) = serve(up, Act::Timed(down));
    o.read_timeout = Duration::from_millis(300);
    (o, log)
}

#[test]
fn answer_on_up_may_take_longer_than_the_read_timeout_while_results_arrive() {
    // A long recording sent faster than it was spoken: the service is still
    // working through it, and says so on /down, long after the upload ended.
    let (o, _log) = slow_service(12, 1300);
    let mut partials = 0;
    let r = recognize(&sample(3200)[..], false, &o, |_| partials += 1).unwrap();
    assert_eq!((r.text.as_str(), partials), ("done", 13));
}

#[test]
fn silence_on_both_connections_still_times_out() {
    // Results stop after 200 ms and /up never answers in time: the read
    // timeout applies again once /down has been quiet for that long.
    let (o, _log) = slow_service(1, 5000);
    let started = Instant::now();
    let mut o = o;
    o.completion_timeout = Duration::from_millis(300);
    let r = recognize(&sample(3200)[..], false, &o, |_| {});
    // The final result did arrive on /down; what matters is that the wait
    // on /up ended by itself well before its answer.
    assert!(
        started.elapsed() < Duration::from_millis(2500),
        "{:?}",
        started.elapsed()
    );
    match r {
        Ok(t) => assert_eq!(t.text, "done"),
        Err(e) => assert!(matches!(e, Error::Timeout(_)), "{e:?}"),
    }
}

#[test]
fn profile_trailing_silence_wins_over_the_option() {
    let (mut o, log) = serve(empty(), hello());
    o.trailing_silence = Duration::from_secs(2);
    o.profile = gtscribe_core::wire::Profile::parse("trailing_silence = 0.25").unwrap();
    recognize(&sample(3200)[..], false, &o, |_| {}).unwrap();
    assert_eq!(upload_pcm(&log.lock().unwrap().ups[0]).len(), 3200 + 8000);
    let (mut o, log) = serve(empty(), hello());
    o.trailing_silence = Duration::from_secs(2);
    o.profile = gtscribe_core::wire::Profile::parse("trailing_silence = 0").unwrap();
    recognize(&sample(3200)[..], false, &o, |_| {}).unwrap();
    assert_eq!(upload_pcm(&log.lock().unwrap().ups[0]).len(), 3200);
}

#[test]
fn trailing_silence_is_not_paced() {
    // Half a second of audio at speaking speed, then three seconds of
    // silence: the silence goes out at once.
    let (mut o, log) = serve(empty(), hello());
    o.trailing_silence = Duration::from_secs(3);
    let started = Instant::now();
    recognize(&sample(16_000)[..], true, &o, |_| {}).unwrap();
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(350) && took < Duration::from_millis(2000),
        "{took:?}"
    );
    assert_eq!(
        upload_pcm(&log.lock().unwrap().ups[0]).len(),
        16_000 + 96_000
    );
}

/// A WAV file given to `recognize` through `Audio` reaches the service as
/// the same upload, byte for byte after the request id, as its samples
/// given raw: same audio, same chunks.
#[test]
fn wav_through_audio_uploads_like_raw_pcm() {
    let pcm = sample(40_000);
    let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(&[2, 0, 16, 0]);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(&pcm);

    let (o, log) = serve(empty(), hello());
    assert_eq!(
        recognize(&pcm[..], false, &o, |_| {}).unwrap().text,
        "hello"
    );
    let raw_upload = upload_pcm(&log.lock().unwrap().ups[0]);
    let (o, log) = serve(empty(), hello());
    assert_eq!(
        recognize(gtscribe_core::Audio::new(&wav[..]), false, &o, |_| {})
            .unwrap()
            .text,
        "hello"
    );
    let wav_upload = upload_pcm(&log.lock().unwrap().ups[0]);
    assert_eq!(raw_upload, pcm);
    assert_eq!(wav_upload, raw_upload);

    // A WAV that cannot be read fails before anything is recognized, with
    // the reason.
    wav[20] = 2;
    let (o, _) = serve(empty(), hello());
    let error = recognize(gtscribe_core::Audio::new(&wav[..]), false, &o, |_| {}).unwrap_err();
    assert!(
        error.to_string().contains("unsupported WAV encoding"),
        "{error}"
    );
}

/// Speech-like audio: a tone, loud enough to count as speech.
fn loud(samples: usize) -> Vec<u8> {
    (0..samples)
        .flat_map(|i| (if (i / 20) % 2 == 0 { 8000i16 } else { -8000 }).to_le_bytes())
        .collect()
}

/// The service ends a session five minutes after it began. A live session
/// that has run long enough goes on in a new upstream session at the next
/// pause; the caller sees one session, one growing text, one result.
#[test]
fn long_live_session_continues_in_a_new_upstream_session() {
    let (mut o, log) = serve(empty(), hello());
    o.continue_after = Some(Duration::from_millis(300));
    o.trailing_silence = Duration::ZERO;
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_by_callback = seen.clone();
    let mut s = StreamingSession::start(o.clone(), move |t| {
        seen_by_callback.lock().unwrap().push(t.to_owned())
    })
    .unwrap();
    // Speech, a pause, speech: too early to continue.
    s.write(&loud(4800)).unwrap();
    s.write(&vec![0u8; 25_600]).unwrap();
    s.write(&loud(4800)).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    // Old enough now, but in mid-speech: it goes on in the same session.
    s.write(&loud(4800)).unwrap();
    assert_eq!(log.lock().unwrap().ups.len(), 0, "no session has ended yet");
    // The next pause is where it continues.
    s.write(&vec![0u8; 25_600]).unwrap();
    let second = loud(3200);
    s.write(&second).unwrap();
    s.write(&loud(1600)).unwrap();
    assert_eq!(s.upstream_sessions(), 2);
    let result = s.finish().unwrap();
    assert_eq!(result.text, "hello hello");
    let log = log.lock().unwrap();
    assert_eq!(log.ups.len(), 2, "two upstream sessions");
    // Logged as each upload ends, so not necessarily in order: the first
    // part is the longer one.
    let (mut first, mut last) = (upload_pcm(&log.ups[0]), upload_pcm(&log.ups[1]));
    if first.len() < last.len() {
        std::mem::swap(&mut first, &mut last);
    }
    // Every byte of audio went to exactly one of them, in order: the first
    // up to and including the pause, the second from where speech resumed.
    assert_eq!(first.len(), (4800 * 3 + 12_800 * 2) * 2);
    // (after the half second of silence every later session begins with).
    assert_eq!(last.len(), 16_000 + 4800 * 2);
    assert!(last[..16_000].iter().all(|b| *b == 0));
    assert!(last[16_000..16_000 + second.len()] == second[..]);
    // What the caller was shown never lost the first part's words.
    let seen = seen.lock().unwrap();
    assert!(seen.iter().any(|t| t == "hello"), "{seen:?}");
    assert_eq!(
        seen.last().map(String::as_str),
        Some("hello hello"),
        "{seen:?}"
    );
    let first_double = seen.iter().position(|t| t == "hello hello").unwrap();
    assert!(
        seen[first_double..].iter().all(|t| t.starts_with("hello")),
        "{seen:?}"
    );
    // A result of the first part that comes in after the second has begun
    // stays in its place: nothing is ever shown twice.
    assert!(
        seen.iter().all(|t| t.split_whitespace().count() <= 2),
        "{seen:?}"
    );
}

/// Without a pause the session still continues, 45 s after it was due; with
/// continuation off it never does.
#[test]
fn continuation_can_be_turned_off() {
    let (mut o, log) = serve(empty(), hello());
    o.continue_after = None;
    o.trailing_silence = Duration::ZERO;
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    s.write(&loud(4800)).unwrap();
    std::thread::sleep(Duration::from_millis(350));
    s.write(&vec![0u8; 12_800]).unwrap();
    s.write(&loud(4800)).unwrap();
    assert_eq!(s.upstream_sessions(), 1);
    assert_eq!(s.finish().unwrap().text, "hello");
    assert_eq!(log.lock().unwrap().ups.len(), 1);
}

/// The count of settled words and the audio position cover the whole
/// session, not only its latest part; segments keep their place in time.
#[test]
fn continued_session_counts_from_its_beginning() {
    let (mut o, _) = serve(empty(), hello());
    o.continue_after = Some(Duration::from_millis(200));
    o.trailing_silence = Duration::ZERO;
    let reach = Arc::new(std::sync::atomic::AtomicU64::new(0));
    o.audio_micros = Some(reach.clone());
    let positions = Arc::new(Mutex::new(Vec::<(String, u64)>::new()));
    let (p, r) = (positions.clone(), reach.clone());
    let mut s = StreamingSession::start(o, move |t| {
        p.lock()
            .unwrap()
            .push((t.to_owned(), r.load(std::sync::atomic::Ordering::SeqCst)))
    })
    .unwrap();
    s.write(&loud(8000)).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    s.write(&vec![0u8; 25_600]).unwrap();
    s.write(&loud(8000)).unwrap();
    let result = s.finish().unwrap();
    assert_eq!(result.text, "hello hello");
    let positions = positions.lock().unwrap();
    // A result of the second part is at least a second into the audio
    // (0.5 s of speech and 0.8 s of pause went to the first).
    let (_, at) = positions
        .iter()
        .find(|(t, _)| t == "hello hello")
        .unwrap_or_else(|| panic!("no result of the second part: {positions:?}"));
    assert!(*at >= 1_000_000, "{positions:?}");
}

// ------------------------- a live session whose upstream session is lost

/// `/down` delivers "hel", reaching 0.1 s into the audio, and then dies.
fn partial_then_lost() -> Act {
    partial_at_then_lost(100_000)
}

fn partial_at_then_lost(micros: u64) -> Act {
    let mut draft = blob(1, &blob(1, b"hel"));
    put_integer(&mut draft, 3, micros);
    let partial = frame(&blob(1_253_625, &blob(1, &blob(4, &draft)))).unwrap();
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        partial.len()
    )
    .into_bytes();
    raw.extend(partial);
    raw.extend(b"\r\n");
    Act::Raw(raw)
}

/// Results had begun when the connection was lost: what was shown stays,
/// and a new upstream session takes over from the audio that no result had
/// covered yet. The caller's writes and `finish` succeed.
#[test]
fn live_session_goes_on_after_its_upstream_session_is_lost() {
    let (mut o, log) = serve(empty(), first(1, partial_then_lost(), hello()));
    o.retries = 1;
    o.trailing_silence = Duration::ZERO;
    let reach = Arc::new(std::sync::atomic::AtomicU64::new(0));
    o.audio_micros = Some(reach.clone());
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let by_callback = seen.clone();
    let data = sample(20_000);
    let mut s = StreamingSession::start(o, move |t| by_callback.lock().unwrap().push(t.to_owned()))
        .unwrap();
    s.write(&data[..16_000]).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    // The upstream session is gone by now; this write starts the next.
    s.write(&data[16_000..]).unwrap();
    let result = s.finish().unwrap();
    assert_eq!(result.text, "hel hello");
    assert_eq!(*seen.lock().unwrap(), ["hel", "hel hello"]);
    // The first 0.1 s (3200 bytes) had been covered by "hel"; the new
    // session was given everything after it, once.
    let log = log.lock().unwrap();
    let replayed = upload_pcm(log.ups.last().unwrap());
    assert_eq!(replayed.len(), 16_000 + data.len() - 3200);
    assert!(replayed[..16_000].iter().all(|b| *b == 0));
    assert!(replayed[16_000..] == data[3200..]);
    // Positions go on from where the lost session's results had come.
    assert!(reach.load(std::sync::atomic::Ordering::SeqCst) >= 100_000);
}

/// With `try_write` the piece that meets the ended session is not taken:
/// the caller offers it again and the new session gets everything once.
#[test]
fn try_write_after_a_lost_upstream_session_asks_for_the_piece_again() {
    let (mut o, log) = serve(empty(), first(1, partial_then_lost(), hello()));
    o.retries = 1;
    o.trailing_silence = Duration::ZERO;
    let data = sample(20_000);
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    assert!(s.try_write(&data[..16_000]).unwrap());
    std::thread::sleep(Duration::from_millis(400));
    // The loss is noticed with this piece or the next; one that is not
    // taken is offered again.
    let mut refused = 0;
    for piece in data[16_000..].chunks(2_000) {
        while !s.try_write(piece).unwrap() {
            refused += 1;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(refused, 1);
    assert_eq!(s.finish().unwrap().text, "hel hello");
    let replayed = upload_pcm(log.lock().unwrap().ups.last().unwrap());
    assert_eq!(replayed.len(), 16_000 + data.len() - 3200);
    assert!(replayed[16_000..] == data[3200..]);
}

/// The same when the loss is only noticed at `finish`.
#[test]
fn live_session_lost_before_finish_is_finished_by_a_new_one() {
    let (mut o, log) = serve(empty(), first(1, partial_then_lost(), hello()));
    o.retries = 1;
    o.trailing_silence = Duration::ZERO;
    let data = sample(16_000);
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    s.write(&data).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(s.finish().unwrap().text, "hel hello");
    let replayed = upload_pcm(log.lock().unwrap().ups.last().unwrap());
    assert_eq!(replayed.len(), 16_000 + data.len() - 3200);
    assert!(replayed[..16_000].iter().all(|b| *b == 0));
    assert!(replayed[16_000..] == data[3200..]);
}

/// A session that keeps being lost ends with the error as soon as one of
/// them is lost before any result; and with retries or continuation off
/// nothing is started again at all.
#[test]
fn lost_live_session_is_an_error_when_it_cannot_go_on() {
    for (retries, continued, downs) in [(0, true, 1), (2, false, 1)] {
        let (mut o, log) = serve(empty(), partial_then_lost());
        o.retries = retries;
        if !continued {
            o.continue_after = None;
        }
        o.trailing_silence = Duration::ZERO;
        let mut s = StreamingSession::start(o, |_| {}).unwrap();
        s.write(&sample(16_000)).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let error = s.finish().unwrap_err().to_string();
        // The error is that of the connection that failed.
        assert!(
            error.contains("/down") && error.contains("EOF before completion"),
            "{error}"
        );
        assert_eq!(attempts(&log, downs), downs);
    }
    // Always lost, each time after a result: every new one shows "hel"
    // once more; the session ends when the caller stops.
    // (0.7 s into what each was sent, which for the later ones begins
    // with half a second of silence).
    let (mut o, _) = serve(empty(), first(3, partial_at_then_lost(700_000), hello()));
    o.retries = 1;
    o.trailing_silence = Duration::ZERO;
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    for _ in 0..4 {
        s.write(&sample(16_000)).unwrap();
        std::thread::sleep(Duration::from_millis(400));
    }
    assert_eq!(s.finish().unwrap().text, "hel hel hel hello");
}

// ------------------------------------------------- silence before the audio

/// Leading silence goes out before the first audio, once, and no position
/// or time counts it.
#[test]
fn leading_silence_goes_in_front_and_is_not_counted() {
    // A committed segment from 0.30 s to 0.90 s of what the service was
    // sent, then the end.
    let mut segment = blob(3, &blob(1, b"hello"));
    put_integer(&mut segment, 1, 300_000);
    put_integer(&mut segment, 2, 900_000);
    let mut m = blob(1_253_625, &blob(1, &blob(3, &segment)));
    put_integer(&mut m, 1, 1);
    let (mut o, log) = serve(empty(), Act::Reply(200, frame(&m).unwrap()));
    o.leading_silence = Duration::from_millis(250);
    let reach = Arc::new(std::sync::atomic::AtomicU64::new(0));
    o.audio_micros = Some(reach.clone());
    let data = sample(6_000);
    let result = recognize(&data[..], false, &o, |_| {}).unwrap();
    assert_eq!(result.text, "hello");
    let sent = upload_pcm(&log.lock().unwrap().ups[0]);
    assert_eq!(sent.len(), 8000 + data.len());
    assert!(sent[..8000].iter().all(|b| *b == 0));
    assert!(sent[8000..] == data[..]);
    assert_eq!(result.segments[0].start, Some(Duration::from_millis(50)));
    assert_eq!(result.segments[0].end, Some(Duration::from_millis(650)));
    assert_eq!(reach.load(std::sync::atomic::Ordering::SeqCst), 650_000);
    // No audio, no silence either.
    let (mut o, log) = serve(empty(), hello());
    o.leading_silence = Duration::from_millis(250);
    recognize(&[][..], false, &o, |_| {}).unwrap();
    assert!(upload_pcm(&log.lock().unwrap().ups[0]).is_empty());
}

// ------------------------------- a live session whose results stop coming

/// The connections stay open and take the audio, but after "hel" no
/// result comes any more while the speaker goes on: a new upstream session
/// takes over from the audio not covered, and the stalled one is left.
#[test]
fn live_session_whose_results_stop_is_taken_over() {
    let Act::Raw(partial) = partial_then_lost() else {
        unreachable!()
    };
    // The same partial result, and then silence with the connection open.
    let stalled = Act::Timed(vec![(0, partial), (4_000, Vec::new())]);
    let (mut o, log) = serve(empty(), first(1, stalled, hello()));
    o.retries = 1;
    o.trailing_silence = Duration::ZERO;
    o.stalled_after = Some(Duration::from_millis(400));
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let by_callback = seen.clone();
    let mut s = StreamingSession::start(o.clone(), move |t| {
        by_callback.lock().unwrap().push(t.to_owned())
    })
    .unwrap();
    let data = loud(16_000);
    let start = Instant::now();
    for (i, piece) in data.chunks(3200).enumerate() {
        std::thread::sleep(
            (start + Duration::from_millis(100 * i as u64))
                .saturating_duration_since(Instant::now()),
        );
        s.write(piece).unwrap();
    }
    let text = s.finish().unwrap().text;
    assert_eq!(
        text,
        "hel hello",
        "{:?} {:?}",
        seen.lock().unwrap(),
        log.lock().unwrap().order
    );
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "the stalled one is not waited for"
    );
    let mut shown = seen.lock().unwrap().clone();
    shown.dedup();
    assert_eq!(shown, ["hel", "hel hello"]);
    let log = log.lock().unwrap();
    // The session that finished it (a second replacement may have come in
    // between: this service gives its results no positions) got everything
    // after the 0.1 s that "hel" covered.
    let replayed = log
        .ups
        .iter()
        .map(|u| upload_pcm(u))
        .filter(|u| u.len() > 16_000 && u[..16_000].iter().all(|b| *b == 0))
        .max_by_key(|u| u.len());
    let replayed = replayed.expect("an upload that begins with the silence of a later session");
    assert_eq!(replayed.len(), 16_000 + data.len() - 3200);
    assert!(replayed[16_000..] == data[3200..]);

    // Quiet audio is no reason: nothing is expected to come of it.
    let Act::Raw(partial) = partial_then_lost() else {
        unreachable!()
    };
    let last = fin("hello");
    let mut end = format!("{:x}\r\n", last.len()).into_bytes();
    end.extend(last);
    end.extend(b"\r\n0\r\n\r\n");
    let (mut o, log) = serve(empty(), Act::Timed(vec![(0, partial), (1_500, end)]));
    o.retries = 1;
    o.stalled_after = Some(Duration::from_millis(400));
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    s.write(&loud(1600)).unwrap();
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(100));
        s.write(&vec![0u8; 3200]).unwrap();
    }
    assert_eq!(s.finish().unwrap().text, "hello");
    assert_eq!(attempts(&log, 1), 1);
}

/// `finish` on a session that has stalled does not wait for it either.
#[test]
fn finish_does_not_wait_for_a_stalled_upstream_session() {
    let Act::Raw(partial) = partial_then_lost() else {
        unreachable!()
    };
    let stalled = Act::Timed(vec![(0, partial), (4_000, Vec::new())]);
    let (mut o, _) = serve(empty(), first(1, stalled, hello()));
    o.retries = 1;
    o.stalled_after = Some(Duration::from_millis(400));
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    let start = Instant::now();
    for _ in 0..5 {
        s.write(&loud(1600)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(s.finish().unwrap().text, "hel hello");
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
}

/// Segment times of a continued session: each part's are moved to its
/// place, and those of an earlier part stay within its stretch of audio
/// (the service counts the silence sent after the last audio as well).
#[test]
fn segments_of_a_continued_session_keep_their_order() {
    // Every upstream session answers with one segment from 0.6 s to 5 s of
    // what it was sent.
    let mut segment = blob(3, &blob(1, b"hello"));
    put_integer(&mut segment, 1, 600_000);
    put_integer(&mut segment, 2, 5_000_000);
    let mut m = blob(1_253_625, &blob(1, &blob(3, &segment)));
    put_integer(&mut m, 1, 1);
    let (mut o, _) = serve(empty(), Act::Reply(200, frame(&m).unwrap()));
    o.continue_after = Some(Duration::from_millis(200));
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    s.write(&loud(8000)).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    s.write(&vec![0u8; 25_600]).unwrap();
    s.write(&loud(8000)).unwrap();
    assert_eq!(s.upstream_sessions(), 2);
    let result = s.finish().unwrap();
    let times: Vec<(u128, u128)> = result
        .segments
        .iter()
        .map(|s| (s.start.unwrap().as_millis(), s.end.unwrap().as_millis()))
        .collect();
    // The first part had 1.3 s of audio (0.5 s of speech, 0.8 s of pause):
    // its segment ends there. The second begins at 1.3 s; its times do not
    // count the half second of silence it was sent first.
    assert_eq!(times, [(600, 1300), (1400, 5800)]);
}

// ------------------------------------- no network for a moment, mid-session

/// After the connections are lost, the next upstream sessions cannot be
/// had either (each is dropped at once, twice over); the one after that
/// works. The session keeps trying, keeps the audio written meanwhile, and
/// the working one gets all of it.
#[test]
fn live_session_waits_out_a_moment_without_network() {
    let drops = Arc::new(std::sync::atomic::AtomicUsize::new(4));
    let back = Act::Flaky(drops.clone(), Box::new(hello()));
    let (mut o, log) = serve(empty(), first(1, partial_then_lost(), back));
    o.retries = 1;
    let data = sample(64_000);
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    let start = Instant::now();
    for (i, piece) in data.chunks(1600).enumerate() {
        std::thread::sleep(
            (start + Duration::from_millis(50 * i as u64))
                .saturating_duration_since(Instant::now()),
        );
        s.write(piece).unwrap();
    }
    let sessions = s.upstream_sessions();
    assert_eq!(s.finish().unwrap().text, "hel hello");
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(sessions >= 3, "{sessions} upstream sessions");
    let log = log.lock().unwrap();
    // (Uploads of the sessions that were dropped are empty or cut short.)
    let replayed = log
        .ups
        .iter()
        .filter(|u| u.len() > 16_000 && u.ends_with(&END_FRAME))
        .map(|u| upload_pcm(u))
        .max_by_key(|u| u.len())
        .unwrap();
    assert_eq!(replayed.len(), 16_000 + data.len() - 3200);
    assert!(replayed[16_000..] == data[3200..]);
}

/// The network goes away before the first result (a phone that changes
/// networks as dictation begins): the session waits it out as well, and
/// the upstream session that works gets all the audio.
#[test]
fn live_session_waits_out_a_moment_without_network_before_any_result() {
    let drops = Arc::new(std::sync::atomic::AtomicUsize::new(4));
    let (mut o, _) = serve(empty(), Act::Flaky(drops.clone(), Box::new(hello())));
    o.retries = 1;
    let data = sample(64_000);
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    let start = Instant::now();
    for (i, piece) in data.chunks(1600).enumerate() {
        std::thread::sleep(
            (start + Duration::from_millis(50 * i as u64))
                .saturating_duration_since(Instant::now()),
        );
        s.write(piece).unwrap();
    }
    assert_eq!(s.finish().unwrap().text, "hello");
    assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// It does not try for ever: after `reconnect_for` the error is returned.
#[test]
fn live_session_gives_up_when_the_network_stays_away() {
    for patience in [Duration::ZERO, Duration::from_millis(300)] {
        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(10_000));
        let gone = Act::Flaky(drops, Box::new(hello()));
        let (mut o, _) = serve(empty(), first(1, partial_then_lost(), gone));
        o.retries = 1;
        o.reconnect_for = patience;
        let mut s = StreamingSession::start(o, |_| {}).unwrap();
        let start = Instant::now();
        let mut failed = None;
        for i in 0..60 {
            std::thread::sleep(
                (start + Duration::from_millis(50 * i)).saturating_duration_since(Instant::now()),
            );
            if let Err(e) = s.write(&sample(1600)) {
                failed = Some(e);
                break;
            }
        }
        let error = match failed {
            Some(e) => e,
            None => s.finish().unwrap_err(),
        };
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "{patience:?}: {:?}",
            start.elapsed()
        );
        eprintln!("{patience:?}: {error} after {:?}", start.elapsed());
    }
}

/// A service whose results carry no positions is not taken for stalled as
/// long as results keep coming: it is their arrival that counts.
#[test]
fn results_without_positions_still_count_as_progress() {
    let chunk = |payload: Vec<u8>| -> Vec<u8> {
        let mut out = format!("{:x}\r\n", payload.len()).into_bytes();
        out.extend(payload);
        out.extend(b"\r\n");
        out
    };
    let partial = |text: &str| {
        frame(&blob(
            1_253_625,
            &blob(1, &blob(4, &blob(1, &blob(1, text.as_bytes())))),
        ))
        .unwrap()
    };
    let mut pieces = vec![(
        0u64,
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
    )];
    for text in [
        "one",
        "one two",
        "one two three",
        "one two three four",
        "one two three four five",
    ] {
        pieces.push((250, chunk(partial(text))));
    }
    let mut end = chunk(fin("one two three four five"));
    end.extend(b"0\r\n\r\n");
    pieces.push((250, end));
    let (mut o, log) = serve(empty(), Act::Timed(pieces));
    o.retries = 1;
    o.stalled_after = Some(Duration::from_millis(400));
    let mut s = StreamingSession::start(o, |_| {}).unwrap();
    let start = Instant::now();
    for i in 0..14 {
        std::thread::sleep(
            (start + Duration::from_millis(100 * i)).saturating_duration_since(Instant::now()),
        );
        s.write(&loud(1600)).unwrap();
    }
    assert_eq!(s.upstream_sessions(), 1);
    assert_eq!(s.finish().unwrap().text, "one two three four five");
    assert_eq!(attempts(&log, 1), 1);
}
