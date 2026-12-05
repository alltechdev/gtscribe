//! Fallback profiles against a local fake server (plain HTTP on 127.0.0.1)
//! that only accepts some request paths, as if the service had moved.

use gtscribe_core::wire::{frame, put_blob, put_integer, Profile, END_FRAME, PREAMBLE};
use gtscribe_core::{recognize, Endpoint, Error, Options, Proxy, StreamingSession};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

/// What the fake server does for one request path.
#[derive(Clone)]
enum Answer {
    /// 200 with this chunked body.
    Body(Vec<u8>),
    /// This status, empty body.
    Status(u16),
    /// Hold the connection open without answering.
    Hang,
}

/// Request line and `/up` body of every request seen.
type Seen = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

fn read_chunked(r: &mut BufReader<TcpStream>) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return body;
        }
        let size = usize::from_str_radix(line.trim(), 16).unwrap_or(0);
        let mut data = vec![0u8; size + 2];
        if r.read_exact(&mut data).is_err() || size == 0 {
            return body;
        }
        body.extend_from_slice(&data[..size]);
    }
}

/// Serves `routes` (path prefix → answer); any other path gets 404.
fn serve(routes: Vec<(&'static str, Answer)>) -> (Options, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let seen2 = seen.clone();
    std::thread::spawn(move || {
        for sock in listener.incoming().flatten() {
            let (routes, seen) = (routes.clone(), seen2.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(sock.try_clone().unwrap());
                let mut first = String::new();
                let _ = r.read_line(&mut first);
                let mut chunked = false;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    chunked |= line
                        .to_ascii_lowercase()
                        .starts_with("transfer-encoding: chunked");
                }
                let path = first
                    .split(' ')
                    .nth(1)
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .to_owned();
                let answer = routes
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, a)| a.clone())
                    .unwrap_or(Answer::Status(404));
                let mut w = sock;
                // A server that rejects the path answers at once and then
                // drains the upload (closing with unread data would reset the
                // connection and lose the answer); a working one reads it first.
                if let Answer::Status(s) = answer {
                    let _ = write!(
                        w,
                        "HTTP/1.1 {s} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    seen.lock().unwrap().push((path, Vec::new()));
                    if chunked {
                        read_chunked(&mut r);
                    }
                    return;
                }
                let body = if chunked {
                    read_chunked(&mut r)
                } else {
                    Vec::new()
                };
                seen.lock().unwrap().push((path, body));
                match answer {
                    Answer::Hang => {
                        let mut sink = [0u8; 64];
                        while r.read(&mut sink).unwrap_or(0) > 0 {}
                    }
                    Answer::Status(_) => unreachable!(),
                    Answer::Body(b) => {
                        let mut out =
                            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
                        if !b.is_empty() {
                            out.extend(format!("{:x}\r\n", b.len()).as_bytes());
                            out.extend(&b);
                            out.extend(b"\r\n");
                        }
                        out.extend(b"0\r\n\r\n");
                        let _ = w.write_all(&out);
                    }
                }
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
    (opts, seen)
}

fn profile(prefix: &str) -> Profile {
    Profile {
        up_path: format!("{prefix}/up"),
        down_path: format!("{prefix}/down"),
        ..Profile::default()
    }
}

/// The service now lives under `/new`: `/new/down` stays silent and the
/// result comes back on `/new/up`.
fn moved_service() -> Vec<(&'static str, Answer)> {
    vec![
        ("/new/down", Answer::Hang),
        ("/new/up", Answer::Body(event(Some("hello"), None, Some(1)))),
    ]
}

/// 0x55 never ends the framing in front of the audio (that ends with the
/// last byte of a length varint, and no chunk here is 85 bytes or 10,880 to
/// 11,007 bytes long), so the audio of a frame is its trailing 0x55 bytes.
const PCM: [u8; 6400] = [0x55; 6400];

fn uploaded_audio(seen: &Seen, path: &str) -> usize {
    let seen = seen.lock().unwrap();
    let (_, body) = seen
        .iter()
        .find(|(p, _)| p == path)
        .expect("request on path");
    assert!(body.starts_with(&PREAMBLE) && body.ends_with(&END_FRAME));
    let header_len = u32::from_be_bytes(body[10..14].try_into().unwrap()) as usize;
    let mut rest = &body[14 + header_len..body.len() - END_FRAME.len()];
    let mut audio = 0;
    while !rest.is_empty() {
        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        audio += rest[4..4 + len]
            .iter()
            .rev()
            .take_while(|&&b| b == 0x55)
            .count();
        rest = &rest[4 + len..];
    }
    audio
}

#[test]
fn rejected_primary_profile_falls_back_with_the_full_audio() {
    let (mut opts, seen) = serve(moved_service());
    opts.profile = profile("/old");
    opts.fallback_profiles = vec![profile("/new")];
    let r = recognize(&PCM[..], false, &opts, |_| {}).unwrap();
    assert_eq!((r.text.as_str(), r.profile), ("hello", 1));
    let paths: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .collect();
    assert!(
        paths.contains(&"/old/up".to_owned()) && paths.contains(&"/new/up".to_owned()),
        "{paths:?}"
    );
    assert_eq!(
        uploaded_audio(&seen, "/new/up"),
        PCM.len(),
        "the fallback gets all the audio"
    );
}

#[test]
fn fallbacks_are_tried_in_order() {
    let (mut opts, seen) = serve(moved_service());
    opts.profile = profile("/old");
    opts.fallback_profiles = vec![profile("/older"), profile("/new"), profile("/never")];
    let r = recognize(&PCM[..], false, &opts, |_| {}).unwrap();
    assert_eq!((r.text.as_str(), r.profile), ("hello", 2));
    let ups: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _)| p.clone())
        .filter(|p| p.ends_with("/up"))
        .collect();
    assert_eq!(ups, ["/old/up", "/older/up", "/new/up"]);
}

#[test]
fn primary_profile_that_works_reports_zero_and_fallbacks_stay_unused() {
    let (mut opts, seen) = serve(moved_service());
    opts.profile = profile("/new");
    opts.fallback_profiles = vec![profile("/old")];
    let r = recognize(&PCM[..], false, &opts, |_| {}).unwrap();
    assert_eq!((r.text.as_str(), r.profile), ("hello", 0));
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .all(|(p, _)| p.starts_with("/new/")));
}

#[test]
fn without_fallbacks_or_when_all_fail_the_last_error_is_reported() {
    let (mut opts, _) = serve(moved_service());
    opts.profile = profile("/old");
    let e = recognize(&PCM[..], false, &opts, |_| {}).unwrap_err();
    assert!(
        matches!(
            e,
            Error::Http {
                route: "up",
                status: 404
            }
        ),
        "{e:?}"
    );
    opts.fallback_profiles = vec![profile("/older")];
    let e = recognize(&PCM[..], false, &opts, |_| {}).unwrap_err();
    assert!(
        matches!(
            e,
            Error::Http {
                route: "up",
                status: 404
            }
        ),
        "{e:?}"
    );
}

#[test]
fn server_errors_are_not_a_reason_to_change_profile() {
    let (mut opts, seen) = serve(vec![
        ("/old/down", Answer::Hang),
        ("/old/up", Answer::Status(503)),
    ]);
    opts.profile = profile("/old");
    opts.fallback_profiles = vec![profile("/new")];
    let e = recognize(&PCM[..], false, &opts, |_| {}).unwrap_err();
    assert!(
        matches!(
            e,
            Error::Http {
                route: "up",
                status: 503
            }
        ),
        "{e:?}"
    );
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .all(|(p, _)| p.starts_with("/old/")));
}

#[test]
fn no_fallback_once_a_partial_reached_the_app() {
    // The old service delivers a partial, then rejects the session.
    let old_down = [event(None, Some("hel"), None), event(None, None, Some(2))].concat();
    let (mut opts, seen) = serve(vec![
        ("/old/down", Answer::Body(old_down)),
        ("/old/up", Answer::Body(Vec::new())),
        ("/new/down", Answer::Hang),
        ("/new/up", Answer::Body(event(Some("hello"), None, Some(1)))),
    ]);
    opts.profile = profile("/old");
    opts.fallback_profiles = vec![profile("/new")];
    let mut partials = Vec::new();
    let e = recognize(&PCM[..], false, &opts, |p| partials.push(p.to_owned())).unwrap_err();
    assert_eq!(e.drift_class(), "rejected-status", "{e:?}");
    assert_eq!(partials, ["hel"]);
    assert!(seen
        .lock()
        .unwrap()
        .iter()
        .all(|(p, _)| p.starts_with("/old/")));
}

#[test]
fn streaming_session_falls_back_and_replays_what_was_written() {
    let (mut opts, seen) = serve(moved_service());
    opts.profile = profile("/old");
    opts.fallback_profiles = vec![profile("/new")];
    let mut s = StreamingSession::start(opts, |_| {}).unwrap();
    for chunk in PCM.chunks(1000) {
        s.write(chunk).unwrap();
    }
    let r = s.finish().unwrap();
    assert_eq!((r.text.as_str(), r.profile), ("hello", 1));
    assert_eq!(uploaded_audio(&seen, "/new/up"), PCM.len());
}

#[test]
fn profile_lists_are_separated_by_dashes() {
    let list =
        Profile::parse_list("up_path = /a/up\n---\n# second\nlocale = en_GB\n  ---  \n").unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].up_path, "/a/up");
    assert_eq!(
        list[1],
        Profile {
            locale: "en_GB".into(),
            ..Profile::default()
        }
    );
    assert_eq!(
        list[2],
        Profile::default(),
        "each section starts from the defaults"
    );
    assert_eq!(Profile::parse_list("").unwrap(), vec![Profile::default()]);
    assert_eq!(
        Profile::parse_list("locale = en_AU").unwrap(),
        vec![Profile::parse("locale = en_AU").unwrap()]
    );
    let e = Profile::parse_list("locale = en_GB\n---\n\ncolour = blue").unwrap_err();
    assert!(
        e.starts_with("line 4:"),
        "line numbers count from the start of the text: {e}"
    );
}
