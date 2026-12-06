//! Transport tests against a local fake server (plain HTTP on 127.0.0.1).
//! Real sockets, real threads; no Google traffic.

use gtscribe_core::wire::{frame, put_blob, put_integer, END_FRAME, PREAMBLE};
use gtscribe_core::{
    recognize, CancelToken, Channel, Endpoint, Error, Options, Proxy, StreamingSession,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn blob(n: u64, b: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    put_blob(&mut v, n, b);
    v
}

fn event(fin: Option<&str>, partial: Option<&str>, status: Option<u64>) -> Vec<u8> {
    let mut result = Vec::new();
    if let Some(f) = fin {
        result.extend(blob(3, &blob(3, &blob(1, f.as_bytes()))));
    }
    if let Some(p) = partial {
        result.extend(blob(4, &blob(1, &blob(1, p.as_bytes()))));
    }
    let mut message = if result.is_empty() {
        Vec::new()
    } else {
        blob(1_253_625, &blob(1, &result))
    };
    if let Some(s) = status {
        put_integer(&mut message, 1, s);
    }
    frame(&message).unwrap()
}

#[derive(Clone)]
struct Reply {
    status: u16,
    body: Vec<u8>,
    chunked: bool,
    /// Never answer; hold the connection open.
    hang: bool,
    /// Say nothing for this long after the first piece of the body.
    pause: Duration,
}

impl Reply {
    fn ok(body: Vec<u8>) -> Self {
        Reply {
            status: 200,
            body,
            chunked: true,
            hang: false,
            pause: Duration::ZERO,
        }
    }
    fn status(status: u16) -> Self {
        Reply {
            status,
            body: Vec::new(),
            chunked: false,
            hang: false,
            pause: Duration::ZERO,
        }
    }
    fn hang() -> Self {
        Reply {
            status: 200,
            body: Vec::new(),
            chunked: false,
            hang: true,
            pause: Duration::ZERO,
        }
    }
}

#[derive(Default)]
struct Seen {
    /// (route, pair, headers, body)
    requests: Vec<(String, String, String, Vec<u8>)>,
}

fn read_chunked(r: &mut BufReader<TcpStream>) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return body;
        }
        let size = usize::from_str_radix(line.trim(), 16).unwrap();
        let mut data = vec![0u8; size + 2];
        if r.read_exact(&mut data).is_err() {
            return body;
        }
        if size == 0 {
            return body;
        }
        body.extend_from_slice(&data[..size]);
    }
}

fn serve(up: Reply, down: Reply) -> (Options, Arc<Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let seen2 = seen.clone();
    std::thread::spawn(move || {
        for sock in listener.incoming().take(2) {
            let Ok(sock) = sock else { return };
            let (up, down, seen) = (up.clone(), down.clone(), seen2.clone());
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
                let first = head.lines().next().unwrap_or("").to_owned();
                let is_up = first.contains("/m/voice-search/up?");
                let pair = first
                    .split("pair=")
                    .nth(1)
                    .unwrap_or("")
                    .split(' ')
                    .next()
                    .unwrap_or("")
                    .to_owned();
                let body = if is_up {
                    read_chunked(&mut r)
                } else {
                    Vec::new()
                };
                seen.lock().unwrap().requests.push((
                    if is_up { "up" } else { "down" }.into(),
                    pair,
                    head,
                    body,
                ));
                let reply = if is_up { up } else { down };
                let mut w = sock;
                if reply.hang {
                    let mut sink = [0u8; 64];
                    while r.read(&mut sink).unwrap_or(0) > 0 {}
                    return;
                }
                let mut out = format!("HTTP/1.1 {} X\r\n", reply.status).into_bytes();
                if reply.chunked {
                    out.extend(b"Transfer-Encoding: chunked\r\n\r\n");
                    // Split awkwardly to exercise chunk reassembly.
                    for (k, piece) in reply.body.chunks(7).enumerate() {
                        out.extend(format!("{:x}\r\n", piece.len()).as_bytes());
                        out.extend(piece);
                        out.extend(b"\r\n");
                        if k == 0 && !reply.pause.is_zero() {
                            let _ = w.write_all(&out);
                            out.clear();
                            std::thread::sleep(reply.pause);
                        }
                    }
                    out.extend(b"0\r\n\r\n");
                } else {
                    out.extend(format!("Content-Length: {}\r\n\r\n", reply.body.len()).as_bytes());
                    out.extend(&reply.body);
                }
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
        trailing_silence: std::time::Duration::ZERO,
        ..Options::default()
    };
    (opts, seen)
}

fn hello() -> Vec<u8> {
    event(Some("hello"), None, Some(1))
}

const PCM: &[u8] = &[1, 0, 2, 0, 3, 0];

fn run(up: Reply, down: Reply) -> gtscribe_core::Result<(Channel, String)> {
    let (opts, seen) = serve(up, down);
    let r = recognize(PCM, false, &opts, |_| {})?;
    // The server threads record requests on their own schedule.
    let waited = Instant::now();
    while seen.lock().unwrap().requests.len() < 2 && waited.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.requests.len(), 2);
    let down = seen.requests.iter().find(|r| r.0 == "down").unwrap();
    let up = seen.requests.iter().find(|r| r.0 == "up").unwrap();
    assert_eq!(down.1, up.1, "pair must match");
    assert_eq!(down.1.len(), 32);
    assert!(down
        .1
        .bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    assert!(down.2.contains("Content-Length: 0\r\n"));
    assert!(up.2.contains("Transfer-Encoding: chunked\r\n"));
    for h in [&down.2, &up.2] {
        assert!(h.contains("Content-Type: application/octet-stream\r\n"));
        assert!(h.contains("Cache-Control: no-cache, no-store\r\n"));
    }
    assert!(up.3.starts_with(&PREAMBLE));
    assert!(up.3.ends_with(&END_FRAME));
    assert_eq!(&up.3[10..14], &[0, 0, 0, 0xe1]);
    Ok((r.channel, r.text))
}

#[test]
fn download_route() {
    assert_eq!(
        run(Reply::ok(vec![]), Reply::ok(hello())).unwrap(),
        (Channel::Down, "hello".into())
    );
}

#[test]
fn download_route_with_content_length_bodies() {
    let mut down = Reply::ok(hello());
    down.chunked = false;
    let mut up = Reply::ok(vec![]);
    up.chunked = false;
    assert_eq!(run(up, down).unwrap(), (Channel::Down, "hello".into()));
}

#[test]
fn upload_route_even_when_download_failed() {
    let up = Reply::ok(event(Some("upload"), None, Some(1)));
    assert_eq!(
        run(up, Reply::status(504)).unwrap(),
        (Channel::Up, "upload".into())
    );
}

#[test]
fn upload_route_wins_while_download_hangs() {
    let up = Reply::ok(event(Some("upload"), None, Some(1)));
    assert_eq!(
        run(up, Reply::hang()).unwrap(),
        (Channel::Up, "upload".into())
    );
}

#[test]
fn download_failure_when_upload_empty() {
    let e = run(Reply::ok(vec![]), Reply::status(504)).unwrap_err();
    assert!(
        matches!(
            e,
            Error::Http {
                route: "down",
                status: 504
            }
        ),
        "{e:?}"
    );
}

#[test]
fn upload_http_errors_and_redirect_rejected() {
    for status in [403, 302, 500] {
        let e = run(Reply::status(status), Reply::ok(hello())).unwrap_err();
        assert!(
            matches!(e, Error::Http { route: "up", status: s } if s == status),
            "{e:?}"
        );
    }
}

#[test]
fn malformed_upload_response_is_not_replaced_by_download() {
    let e = run(Reply::ok(b"broken".to_vec()), Reply::ok(hello())).unwrap_err();
    assert!(matches!(e, Error::Protocol(_)), "{e:?}");
}

#[test]
fn incomplete_download_response() {
    let e = run(
        Reply::ok(vec![]),
        Reply::ok(event(None, Some("not final"), None)),
    )
    .unwrap_err();
    assert!(matches!(e, Error::Protocol(_)), "{e:?}");
}

#[test]
fn rejected_status_on_download() {
    let e = run(Reply::ok(vec![]), Reply::ok(event(None, None, Some(2)))).unwrap_err();
    assert!(matches!(e, Error::Protocol(_)), "{e:?}");
}

#[test]
fn connection_refused_is_startup_failure() {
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
        retries: 0,
        trailing_silence: std::time::Duration::ZERO,
        ..Options::default()
    };
    let e = recognize(PCM, false, &opts, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Io(_) | Error::Timeout(_)), "{e:?}");
}

#[test]
fn odd_pcm_rejected() {
    let (opts, _) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    let e = recognize(&[0u8, 1, 2][..], false, &opts, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Protocol(_)), "{e:?}");
}

#[test]
fn partials_deduplicated_and_ordered() {
    let mut body = event(None, Some("hel"), None);
    body.extend(event(None, Some("hel"), None));
    body.extend(event(None, Some("hello"), None));
    body.extend(event(Some("hello"), None, None));
    body.extend(event(Some("world"), None, Some(1)));
    let (opts, _) = serve(Reply::ok(vec![]), Reply::ok(body));
    let mut seen = Vec::new();
    let r = recognize(PCM, false, &opts, |t| seen.push(t.to_owned())).unwrap();
    assert_eq!(r.text, "hello world");
    assert_eq!(seen, ["hel", "hello", "hello world"]);
}

#[test]
fn cancel_interrupts_blocked_network_reads() {
    for (up, down) in [
        (Reply::hang(), Reply::hang()),
        (Reply::ok(vec![]), Reply::hang()),
    ] {
        let (mut opts, _) = serve(up, down);
        opts.cancel = CancelToken::new();
        let token = opts.cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            token.cancel();
        });
        let t = Instant::now();
        let e = recognize(PCM, false, &opts, |_| {}).unwrap_err();
        assert!(e.is_cancelled(), "{e:?}");
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    }
}

#[test]
fn cancelled_before_start() {
    let (opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    opts.cancel.cancel();
    assert!(recognize(PCM, false, &opts, |_| {})
        .unwrap_err()
        .is_cancelled());
    assert!(seen.lock().unwrap().requests.is_empty());
}

#[test]
fn deadline_interrupts_blocked_network_reads() {
    let (mut opts, _) = serve(Reply::hang(), Reply::hang());
    opts.timeout = Some(Duration::from_millis(400));
    let t = Instant::now();
    let e = recognize(PCM, false, &opts, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
}

#[test]
fn deadline_interrupts_paced_upload() {
    let (mut opts, _) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    opts.timeout = Some(Duration::from_millis(400));
    let pcm = vec![0u8; 32_000 * 5];
    let t = Instant::now();
    let e = recognize(&pcm[..], true, &opts, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
}

#[test]
fn read_timeout_when_server_is_silent() {
    let (mut opts, _) = serve(Reply::hang(), Reply::hang());
    opts.read_timeout = Duration::from_millis(300);
    let e = recognize(PCM, false, &opts, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
}

#[test]
fn a_quiet_down_channel_is_no_error_while_audio_is_being_sent() {
    // Seen live: the service says nothing on /down through 25 s of silence
    // (and through speech it makes nothing of) and then goes on.
    let quiet = Reply {
        pause: Duration::from_millis(1200),
        ..Reply::ok(hello())
    };
    let (mut opts, _) = serve(Reply::ok(vec![]), quiet.clone());
    opts.read_timeout = Duration::from_millis(300);
    let pcm = vec![0u8; 64_000]; // two seconds
    let t = recognize(&pcm[..], true, &opts, |_| {}).unwrap();
    assert_eq!(t.text, "hello");
    // Once all the audio is sent, results are due within the read timeout.
    let (mut opts, _) = serve(Reply::hang(), quiet);
    opts.read_timeout = Duration::from_millis(300);
    let begun = Instant::now();
    let e = recognize(PCM, false, &opts, |_| {}).unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
    assert!(
        begun.elapsed() < Duration::from_millis(1100),
        "{:?}",
        begun.elapsed()
    );
}

#[test]
fn paced_upload_takes_audio_duration() {
    let (opts, _) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    let pcm = vec![0u8; 32_000]; // one second
    let t = Instant::now();
    recognize(&pcm[..], true, &opts, |_| {}).unwrap();
    let took = t.elapsed();
    assert!(
        took >= Duration::from_millis(950) && took < Duration::from_millis(2500),
        "{took:?}"
    );
}

fn decode_upload_pcm(body: &[u8]) -> Vec<u8> {
    use gtscribe_core::wire::{blobs, fields};
    let mut off = 10;
    let mut pcm = Vec::new();
    let mut index = 0;
    while off < body.len() {
        let len = u32::from_be_bytes(body[off..off + 4].try_into().unwrap()) as usize;
        let payload = &body[off + 4..off + 4 + len];
        off += 4 + len;
        if index > 0 && off < body.len() {
            let outer = fields(payload).unwrap();
            let inner = blobs(&outer, 293_101)[0];
            let chunk = blobs(&fields(inner).unwrap(), 1)[0];
            assert!(!chunk.is_empty() && chunk.len() % 2 == 0 && chunk.len() <= 3200);
            pcm.extend_from_slice(chunk);
        }
        index += 1;
    }
    assert_eq!(off, body.len());
    pcm
}

#[test]
fn pcm_conserved_for_reader_of_any_size() {
    for size in [0usize, 2, 100, 3198, 3200, 3202, 70_000] {
        let data: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
        let (opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
        recognize(&data[..], false, &opts, |_| {}).unwrap();
        let seen = seen.lock().unwrap();
        let up = seen.requests.iter().find(|r| r.0 == "up").unwrap();
        assert_eq!(decode_upload_pcm(&up.3), data, "size {size}");
    }
    let data: Vec<u8> = (0..70_000usize).map(|i| (i * 7 % 253) as u8).collect();
    assert_eq!(
        decode_upload_pcm(
            &gtscribe_core::build_request(&data[..], "00000000-0000-0000-0000-000000000000")
                .unwrap()
        ),
        data
    );
}

#[test]
fn streaming_session_conserves_pcm_across_odd_writes() {
    let data: Vec<u8> = (0..50_001usize * 2).map(|i| (i * 13 % 241) as u8).collect();
    let (opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    let partials = Arc::new(Mutex::new(Vec::new()));
    let p2 = partials.clone();
    let mut s =
        StreamingSession::start(opts, move |t| p2.lock().unwrap().push(t.to_owned())).unwrap();
    // Odd-sized writes that split samples across calls.
    for piece in data.chunks(777) {
        s.write(piece).unwrap();
    }
    let r = s.finish().unwrap();
    assert_eq!((r.channel, r.text.as_str()), (Channel::Down, "hello"));
    assert_eq!(*partials.lock().unwrap(), ["hello"]);
    let seen = seen.lock().unwrap();
    let up = seen.requests.iter().find(|r| r.0 == "up").unwrap();
    assert_eq!(decode_upload_pcm(&up.3), data);
}

/// Loud speech, then speech 26 dB below it: a tone stands in for both.
fn loud_then_quiet() -> Vec<u8> {
    let tone = |amplitude: f32, samples: usize| {
        (0..samples).flat_map(move |i| ((amplitude * (i as f32 * 0.2).sin()) as i16).to_le_bytes())
    };
    tone(12000.0, 24000).chain(tone(600.0, 40000)).collect()
}

#[test]
fn steady_level_raises_what_falls_far_below_the_loudest() {
    let data = loud_then_quiet();
    let levelled = gtscribe_core::Leveler::new().process(&data);
    assert_ne!(levelled, data);
    assert_eq!(levelled[..48000], data[..48000]);

    // Off unless asked for: the audio goes out as it came.
    let (opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    recognize(&data[..], false, &opts, |_| {}).unwrap();
    let up = |seen: &Arc<Mutex<Seen>>| {
        let seen = seen.lock().unwrap();
        decode_upload_pcm(&seen.requests.iter().find(|r| r.0 == "up").unwrap().3)
    };
    assert_eq!(up(&seen), data);

    // One recording, by the option and by the profile.
    let (mut opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    opts.steady_level = true;
    recognize(&data[..], false, &opts, |_| {}).unwrap();
    assert_eq!(up(&seen), levelled);
    let (mut opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    opts.profile.steady_level = Some(true);
    recognize(&data[..], false, &opts, |_| {}).unwrap();
    assert_eq!(up(&seen), levelled);
    // The profile wins over the option.
    let (mut opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    opts.steady_level = true;
    opts.profile.steady_level = Some(false);
    recognize(&data[..], false, &opts, |_| {}).unwrap();
    assert_eq!(up(&seen), data);

    // A live session, written in odd pieces that split samples.
    let (mut opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    opts.steady_level = true;
    let mut s = StreamingSession::start(opts, |_| {}).unwrap();
    for piece in data.chunks(777) {
        s.write(piece).unwrap();
    }
    assert_eq!(s.finish().unwrap().text, "hello");
    assert_eq!(up(&seen), levelled);

    // The same without blocking: a piece offered again after the queue was
    // full is levelled once.
    let (mut opts, seen) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    opts.steady_level = true;
    let mut s = StreamingSession::start(opts, |_| {}).unwrap();
    let mut refused = 0;
    for piece in data.chunks(641) {
        while !s.try_write(piece).unwrap() {
            refused += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert_eq!(s.finish().unwrap().text, "hello");
    assert_eq!(up(&seen), levelled, "{refused} pieces were offered again");

    // Half a sample at the end is still an error.
    let (mut opts, _) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    opts.steady_level = true;
    let mut s = StreamingSession::start(opts, |_| {}).unwrap();
    s.write(&data[..1001]).unwrap();
    assert!(matches!(s.finish().unwrap_err(), Error::Protocol(_)));
}

#[test]
fn streaming_session_cancel_and_errors() {
    let (opts, _) = serve(Reply::hang(), Reply::hang());
    let mut s = StreamingSession::start(opts, |_| {}).unwrap();
    s.write(&[0, 0]).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    s.cancel();
    let t = Instant::now();
    assert!(s.finish().unwrap_err().is_cancelled());
    assert!(t.elapsed() < Duration::from_secs(2));

    // Half a sample at finish is an error, not silently dropped.
    let (opts, _) = serve(Reply::ok(vec![]), Reply::ok(hello()));
    let mut s = StreamingSession::start(opts, |_| {}).unwrap();
    s.write(&[0, 0, 0]).unwrap();
    assert!(matches!(s.finish().unwrap_err(), Error::Protocol(_)));

    // A rejected session reports the server's status when finished.
    let (opts, _) = serve(Reply::status(403), Reply::status(403));
    let mut s = StreamingSession::start(opts, |_| {}).unwrap();
    s.write(&[0u8; 3200]).unwrap();
    let e = s.finish().unwrap_err();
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
