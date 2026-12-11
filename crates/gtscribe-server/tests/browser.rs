//! The whole web path in a real browser: Chrome opens the relay's test page,
//! its (fake) microphone plays the public JFK recording, the page captures
//! and resamples it in an AudioWorklet, streams it to the relay, and the
//! recognized text appears in the page.
//!
//! Needs GTSCRIBE_LIVE=1 and Chrome (GTSCRIBE_CHROME or /usr/bin/google-chrome).
//! Chrome is driven over its DevTools WebSocket by this test; no other tools.

use gtscribe_server::{serve, ws, Config};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const EXPECTED: &str =
    "and so my fellow Americans ask not what your country can do for you ask what you can do for your country";

struct Chrome(Child, std::path::PathBuf);
impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

struct DevTools {
    reader: BufReader<TcpStream>,
    next_id: u64,
}

impl Read for DevTools {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.reader.read(b)
    }
}
impl Write for DevTools {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.reader.get_mut().write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl DevTools {
    fn connect(port: u16, path: &str) -> DevTools {
        let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let mut reader = BufReader::new(s);
        write!(
            reader.get_mut(),
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("101"), "DevTools upgrade failed: {line}");
        while line != "\r\n" {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        DevTools { reader, next_id: 0 }
    }

    /// Evaluate JavaScript in the page and return its value.
    fn eval(&mut self, expression: &str) -> serde_json::Value {
        self.next_id += 1;
        let id = self.next_id;
        let request = serde_json::json!({
            "id": id,
            "method": "Runtime.evaluate",
            "params": {"expression": expression, "returnByValue": true, "userGesture": true, "awaitPromise": true}
        });
        ws::write_text(self, &request.to_string(), true).unwrap();
        loop {
            match ws::read_message_up_to(self, false, 64 << 20).unwrap() {
                ws::Message::Text(t) => {
                    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                    if v["id"] == id {
                        return v["result"]["result"]["value"].clone();
                    }
                }
                other => panic!("unexpected DevTools message: {other:?}"),
            }
        }
    }

    fn text_of(&mut self, id: &str) -> String {
        self.eval(&format!("document.getElementById('{id}').textContent"))
            .as_str()
            .unwrap_or("")
            .to_owned()
    }

    fn wait_for(&mut self, id: &str, wanted: &str, limit: Duration) -> String {
        let start = Instant::now();
        loop {
            let now = self.text_of(id);
            if now.starts_with(wanted) {
                return now;
            }
            assert!(
                start.elapsed() < limit,
                "{id} is {now:?}, waited for {wanted:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// GET a small page; empty if the server is not answering yet.
fn http_get(port: u16, path: &str) -> String {
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
        return String::new();
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    if write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .is_err()
    {
        return String::new();
    }
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

/// A WAV file of the fixture for Chrome's fake microphone.
/// The JFK recording as the fake microphone's file. With `high_band`, at
/// 48 kHz with a loud warbling sound between 9 and 15 kHz added: sound that
/// a real microphone picks up (hiss, sibilants, electronics) and that must
/// not end up inside the speech band when the audio is brought to 16 kHz.
fn write_wav(path: &std::path::Path, high_band: bool) {
    let pcm = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/public-jfk.pcm"
    ))
    .unwrap();
    let speech: Vec<f64> = pcm
        .chunks_exact(2)
        .map(|b| f64::from(i16::from_le_bytes([b[0], b[1]])))
        .collect();
    let (rate, samples): (u32, Vec<i16>) = if high_band {
        let mut phase = 0.0f64;
        let out = (0..speech.len() * 3)
            .map(|i| {
                // Three times the rate, straight lines between samples.
                let (k, f) = (i / 3, (i % 3) as f64 / 3.0);
                let s = speech[k] * (1.0 - f) + speech.get(k + 1).copied().unwrap_or(0.0) * f;
                // 9 to 15 kHz, sweeping seven times a second, pulsing.
                let t = i as f64 / 48_000.0;
                let hz = 12_000.0 + 3_000.0 * (2.0 * std::f64::consts::PI * 7.0 * t).sin();
                phase += 2.0 * std::f64::consts::PI * hz / 48_000.0;
                let level = 6_000.0 * (0.6 + 0.4 * (2.0 * std::f64::consts::PI * 3.0 * t).sin());
                (s * 0.7 + level * phase.sin()).clamp(-32768.0, 32767.0) as i16
            })
            .collect();
        (48_000, out)
    } else {
        (16_000, speech.iter().map(|&s| s as i16).collect())
    };
    let bytes = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(bytes as usize + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, wav).unwrap();
}

#[test]
fn live_dictation_in_chrome() {
    dictate_in_chrome(false, false);
}

/// A microphone that also delivers sound above what 16 kHz audio can carry.
#[test]
fn live_dictation_in_chrome_with_sound_above_the_speech_band() {
    dictate_in_chrome(false, true);
}

#[test]
fn live_dictation_in_chrome_with_sound_above_the_speech_band_without_audio_worklet() {
    dictate_in_chrome(true, true);
}

/// The same with the AudioWorklet taken away, as in an old browser or on a
/// page whose security policy forbids it: capture then runs on the main
/// thread.
#[test]
fn live_dictation_in_chrome_without_audio_worklet() {
    dictate_in_chrome(true, false);
}

/// Start the relay and Chrome on its test page; `None` when the live tests
/// are off or there is no Chrome.
fn open_page(tag: &str, high_band: bool) -> Option<(Chrome, DevTools)> {
    open_page_through_forwarder(tag, high_band).map(|(chrome, page, _)| (chrome, page))
}

/// Every connection between the page and the relay, to be cut at will: the
/// page reaches the relay through a forwarder on this machine.
struct Forwarder(std::sync::Arc<std::sync::Mutex<Vec<TcpStream>>>);

impl Forwarder {
    fn start(relay: u16) -> (u16, Forwarder) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let list = open.clone();
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let Ok(server) = TcpStream::connect(("127.0.0.1", relay)) else {
                    continue;
                };
                let mut list = list.lock().unwrap();
                list.push(client.try_clone().unwrap());
                list.push(server.try_clone().unwrap());
                drop(list);
                let (mut c, mut s) = (client.try_clone().unwrap(), server.try_clone().unwrap());
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut c, &mut s);
                    let _ = s.shutdown(std::net::Shutdown::Both);
                });
                let (mut c, mut s) = (client, server);
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut s, &mut c);
                    let _ = c.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        (port, Forwarder(open))
    }

    /// Close everything open now; new connections work.
    fn cut(&self) -> usize {
        let mut open = self.0.lock().unwrap();
        for stream in open.iter() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        let n = open.len() / 2;
        open.clear();
        n
    }
}

fn open_page_through_forwarder(
    tag: &str,
    high_band: bool,
) -> Option<(Chrome, DevTools, Forwarder)> {
    if !std::env::var("GTSCRIBE_LIVE").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set GTSCRIBE_LIVE=1");
        return None;
    }
    let chrome_path =
        std::env::var("GTSCRIBE_CHROME").unwrap_or_else(|_| "/usr/bin/google-chrome".into());
    if !std::path::Path::new(&chrome_path).exists() {
        eprintln!("skipped: no Chrome at {chrome_path}");
        return None;
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let relay = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        serve(
            listener,
            Config {
                format: true,
                ..Config::default()
            },
        )
    });

    let (relay, forwarder) = Forwarder::start(relay);

    let dir = std::env::temp_dir().join(format!("gtscribe-chrome-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("jfk.wav");
    write_wav(&wav, high_band);
    if let Ok(out) = Command::new(&chrome_path).arg("--version").output() {
        eprintln!("browser: {}", String::from_utf8_lossy(&out.stdout).trim());
    }
    let mut child = Command::new(&chrome_path)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--no-first-run",
            "--no-proxy-server",
            "--remote-debugging-port=0",
            "--use-fake-ui-for-media-stream",
            "--use-fake-device-for-media-stream",
            "--autoplay-policy=no-user-gesture-required",
        ])
        .arg(format!(
            "--use-file-for-fake-audio-capture={}%noloop",
            wav.display()
        ))
        .arg(format!("--user-data-dir={}", dir.join("profile").display()))
        .arg(format!("http://127.0.0.1:{relay}/"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start Chrome");
    let stderr = BufReader::new(child.stderr.take().unwrap());
    let chrome = Chrome(child, dir.clone());
    let mut devtools_port = 0u16;
    for line in stderr.lines().map_while(Result::ok) {
        if let Some(rest) = line.split("DevTools listening on ws://127.0.0.1:").nth(1) {
            devtools_port = rest.split('/').next().unwrap().parse().unwrap();
            break;
        }
    }
    assert!(devtools_port != 0, "Chrome did not report a DevTools port");

    // Find the page target.
    let start = Instant::now();
    let page_path = loop {
        let list = http_get(devtools_port, "/json/list");
        let body = list.find('[').map(|i| &list[i..]).unwrap_or("[]");
        let body = body.rfind(']').map(|i| &body[..=i]).unwrap_or("[]");
        let targets: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
        let found = targets.as_array().and_then(|a| {
            a.iter().find(|t| {
                t["type"] == "page"
                    && t["url"]
                        .as_str()
                        .is_some_and(|u| u.contains(&relay.to_string()))
            })
        });
        if let Some(url) = found.and_then(|t| t["webSocketDebuggerUrl"].as_str()) {
            break url.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap();
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "page target not found: {list}"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    let mut page = DevTools::connect(devtools_port, &page_path);
    page.wait_for("status", "idle", Duration::from_secs(15));
    // These tests are about capture and transport: the words as heard, with
    // capitals (the page asks for punctuation and grammar by default).
    page.eval("document.getElementById('punctuate').checked = false; document.getElementById('grammar').checked = false; true");
    Some((chrome, page, forwarder))
}

fn dictate_in_chrome(without_worklet: bool, high_band: bool) {
    let tag = format!("{}{}", u8::from(without_worklet), u8::from(high_band));
    let Some((chrome, mut page)) = open_page(&tag, high_band) else {
        return;
    };

    page.eval(
        "window.__fallback = 0; \
         const make = AudioContext.prototype.createScriptProcessor; \
         AudioContext.prototype.createScriptProcessor = function () { window.__fallback++; return make.apply(this, arguments); };",
    );
    if without_worklet {
        page.eval("Object.defineProperty(AudioContext.prototype, 'audioWorklet', { get() { return undefined; } })");
    }

    // Start dictation, as a user clicking the button.
    page.eval("document.getElementById('toggle').click()");
    page.wait_for("status", "listening", Duration::from_secs(20));
    let began = Instant::now();

    // Text must appear while the recording is still playing.
    let mut seen = Vec::new();
    while began.elapsed() < Duration::from_secs(13) {
        let now = page.text_of("text");
        if !now.is_empty() && seen.last() != Some(&now) {
            seen.push(now);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    eprintln!(
        "{} distinct live updates; last: {:?}",
        seen.len(),
        seen.last()
    );
    assert!(
        seen.len() >= 5,
        "expected live updates in the page, saw {seen:?}; status {:?}, main-thread capture nodes made: {:?}",
        page.text_of("status"),
        page.eval("window.__fallback"),
    );
    assert!(
        seen[0].len() < EXPECTED.len() / 2,
        "first update should be an early partial: {:?}",
        seen[0]
    );

    // Stop, and read the final text from the page.
    page.eval("document.getElementById('toggle').click()");
    let status = page.wait_for("status", "done", Duration::from_secs(30));
    let text = page.text_of("text");
    eprintln!("status {status:?}, final text in the page: {text:?}");
    // The relay capitalizes the sentence; the words must be the recording's.
    let words = |s: &str| {
        s.to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    // Exact without added sound. With loud sound above the speech band the
    // service may still hear one word differently ("America" for
    // "Americans" on macOS); sound folded into the band costs several.
    let (got, want) = (words(&text), words(EXPECTED));
    let differ =
        got.len().abs_diff(want.len()) + got.iter().zip(&want).filter(|(a, b)| a != b).count();
    if high_band {
        assert!(differ <= 1, "{differ} words differ: {got:?}");
    } else {
        assert_eq!(got, want);
    }
    assert!(text.starts_with("And so"));
    let fallbacks = page.eval("window.__fallback").as_u64();
    assert_eq!(fallbacks, Some(u64::from(without_worklet)), "capture path");
    drop(page);
    drop(chrome);
}

/// The connection between the page and the relay is lost five seconds into
/// a dictation (a phone changing networks): the page goes on in a new relay
/// session by itself, keeps what it had shown, and ends with the whole text.
#[test]
fn live_dictation_in_chrome_survives_a_lost_relay_connection() {
    let Some((chrome, mut page, forwarder)) = open_page_through_forwarder("cut", false) else {
        return;
    };
    page.eval(
        "window.__sockets = 0; \
         window.WebSocket = new Proxy(WebSocket, { construct(target, args) { window.__sockets++; return new target(...args); } });",
    );
    page.eval("document.getElementById('toggle').click()");
    page.wait_for("status", "listening", Duration::from_secs(20));
    // The cut comes five seconds in, or later if the service has not shown
    // anything yet (a slow start on a CI runner); then eight seconds more.
    let began = Instant::now();
    let mut cut_at = None;
    let mut shown_at_cut = None;
    let mut after_cut = Vec::new();
    while cut_at.is_none_or(|at: Instant| at.elapsed() < Duration::from_secs(8)) {
        let now = page.text_of("text");
        if shown_at_cut.is_none() && began.elapsed() >= Duration::from_secs(5) && !now.is_empty() {
            let cut = forwarder.cut();
            eprintln!(
                "cut {cut} connections at {:?}; shown so far: {now:?}",
                began.elapsed()
            );
            assert!(cut >= 1);
            cut_at = Some(Instant::now());
            shown_at_cut = Some(now.clone());
        } else if shown_at_cut.is_some() && after_cut.last() != Some(&now) {
            after_cut.push(now);
        }
        assert!(
            began.elapsed() < Duration::from_secs(25),
            "nothing shown in 25 s"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    page.eval("document.getElementById('toggle').click()");
    let status = page.wait_for("status", "done", Duration::from_secs(30));
    let text = page.text_of("text");
    let sockets = page.eval("window.__sockets").as_u64();
    eprintln!("status {status:?}, {sockets:?} connections to the relay, {} updates after the cut, final text: {text:?}", after_cut.len());
    let shown_at_cut = shown_at_cut.unwrap().to_lowercase();
    let lower = text.to_lowercase();
    assert_eq!(sockets, Some(2), "one connection lost, one more made");
    assert!(lower.starts_with(&shown_at_cut), "what was shown stays");
    // The new session's first word is not given a sentence's capital.
    let next = text[shown_at_cut.len()..].trim_start().chars().next();
    assert!(next.is_some_and(char::is_lowercase), "{text}");
    assert!(
        after_cut
            .iter()
            .all(|t| t.to_lowercase().starts_with(&shown_at_cut)),
        "{after_cut:?}"
    );
    // Text kept coming after the cut; the final text below shows it all
    // arrived, however fast the new session's partial results did.
    assert!(
        after_cut.iter().any(|t| t.to_lowercase() != shown_at_cut),
        "text kept coming after the cut: {after_cut:?}"
    );
    assert!(lower.ends_with("for your country"), "{text}");
    let heard = lower.split_whitespace().count();
    let expected = EXPECTED.split_whitespace().count();
    assert!(
        heard + 3 >= expected && heard <= expected + 3,
        "{heard} words: {text}"
    );
    drop(page);
    drop(chrome);
}

/// A recording chosen in the page instead of the microphone: decoded by the
/// browser, brought to 16 kHz by the client, sent through the relay.
#[test]
fn live_file_in_chrome() {
    let Some((chrome, mut page)) = open_page("file", false) else {
        return;
    };
    // The recording as a WAV file (the one written for the fake
    // microphone), handed to the page in pieces and put into the file
    // field as a user's choice would be.
    let dir = std::env::temp_dir().join(format!("gtscribe-chrome-{}-file", std::process::id()));
    let wav = std::fs::read(dir.join("jfk.wav")).unwrap();
    page.eval("window.__hex = ''");
    for piece in wav.chunks(20_000) {
        let hex: String = piece.iter().map(|b| format!("{b:02x}")).collect();
        page.eval(&format!("window.__hex += '{hex}'; 0"));
    }
    let began = Instant::now();
    page.eval(
        "(() => { const h = window.__hex; const bytes = new Uint8Array(h.length / 2); \
           for (let i = 0; i < bytes.length; i++) bytes[i] = parseInt(h.substr(i * 2, 2), 16); \
           const data = new DataTransfer(); data.items.add(new File([bytes], 'jfk.wav', { type: 'audio/wav' })); \
           const field = document.getElementById('file'); field.files = data.files; \
           field.dispatchEvent(new Event('change')); return bytes.length; })()",
    );
    let status = page.wait_for("status", "done", Duration::from_secs(60));
    let text = page.text_of("text");
    eprintln!(
        "status {status:?} after {:.1} s, text in the page: {text:?}",
        began.elapsed().as_secs_f64()
    );
    let words = |s: &str| {
        s.to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(words(&text), words(EXPECTED));
    // Faster than the recording plays (11 s).
    assert!(
        began.elapsed() < Duration::from_secs(9),
        "took {:?}",
        began.elapsed()
    );

    // Something that is not audio: an error in the page, no hang.
    page.eval(
        "(() => { const data = new DataTransfer(); data.items.add(new File(['not audio at all'], 'notes.txt')); \
           const field = document.getElementById('file'); field.files = data.files; \
           field.dispatchEvent(new Event('change')); return 0; })()",
    );
    let status = page.wait_for("status", "error", Duration::from_secs(20));
    assert!(
        status.contains("not audio the browser can read"),
        "{status}"
    );
    drop(page);
    drop(chrome);
}
