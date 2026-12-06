//! The web path in Firefox: the relay's test page captures a stream that
//! plays the public JFK recording, and the recognized text appears in the
//! page. Firefox has no file-fed fake microphone, so the page's
//! `getUserMedia` is replaced by one that plays the recording through Web
//! Audio; capture, rate conversion, the WebSocket and the page are the
//! real ones.
//!
//! Needs GTSCRIBE_LIVE=1, GTSCRIBE_GECKODRIVER (path to geckodriver, which
//! starts Firefox) and an audio server (Firefox runs no AudioContext
//! without one). Driven over WebDriver's HTTP interface by this test.

use gtscribe_server::{serve, Config};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const EXPECTED: &str =
    "and so my fellow Americans ask not what your country can do for you ask what you can do for your country";

struct Driver {
    child: Child,
    port: u16,
    session: String,
}

impl Drop for Driver {
    fn drop(&mut self) {
        if !self.session.is_empty() {
            let _ = request(
                self.port,
                "DELETE",
                &format!("/session/{}", self.session),
                None,
            );
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One HTTP request to geckodriver; the JSON it answers with.
fn request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(|e| e.to_string())?;
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    while reader.read_line(&mut line).map_err(|e| e.to_string())? > 2 {
        line.clear();
    }
    let mut answer = String::new();
    reader
        .read_to_string(&mut answer)
        .map_err(|e| e.to_string())?;
    let json: serde_json::Value =
        serde_json::from_str(&answer).map_err(|e| format!("{e}: {answer}"))?;
    if json["value"]["error"].is_string() {
        return Err(json["value"].to_string());
    }
    Ok(json["value"].clone())
}

impl Driver {
    fn script(&self, script: &str) -> serde_json::Value {
        let body = serde_json::json!({ "script": script, "args": [] });
        request(
            self.port,
            "POST",
            &format!("/session/{}/execute/sync", self.session),
            Some(&body),
        )
        .unwrap_or_else(|e| panic!("script failed: {e}"))
    }

    fn text_of(&self, id: &str) -> String {
        self.script(&format!(
            "return document.getElementById('{id}').textContent"
        ))
        .as_str()
        .unwrap_or("")
        .to_owned()
    }

    fn wait_for(&self, id: &str, wanted: &str, limit: Duration) -> String {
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
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

#[test]
fn live_dictation_in_firefox() {
    if !std::env::var("GTSCRIBE_LIVE").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set GTSCRIBE_LIVE=1");
        return;
    }
    let Ok(geckodriver) = std::env::var("GTSCRIBE_GECKODRIVER") else {
        eprintln!("skipped: set GTSCRIBE_GECKODRIVER to the geckodriver program");
        return;
    };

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

    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = Command::new(&geckodriver)
        .args(["--port", &port.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start geckodriver");
    let mut driver = Driver {
        child,
        port,
        session: String::new(),
    };
    let start = Instant::now();
    while request(port, "GET", "/status", None).is_err() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "geckodriver did not start"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    let capabilities = serde_json::json!({ "capabilities": { "alwaysMatch": {
        "browserName": "firefox",
        "moz:firefoxOptions": {
            "args": ["-headless"],
            "prefs": {
                "media.autoplay.default": 0,
                "media.autoplay.blocking_policy": 0,
                "media.autoplay.block-webaudio": false,
                "network.proxy.type": 0
            }
        }
    } } });
    let session = request(port, "POST", "/session", Some(&capabilities)).expect("start Firefox");
    driver.session = session["sessionId"]
        .as_str()
        .expect("session id")
        .to_owned();
    eprintln!(
        "browser: {} {}",
        session["capabilities"]["browserName"], session["capabilities"]["browserVersion"]
    );
    let navigate = serde_json::json!({ "url": format!("http://127.0.0.1:{relay}/") });
    request(
        port,
        "POST",
        &format!("/session/{}/url", driver.session),
        Some(&navigate),
    )
    .expect("open the page");
    driver.wait_for("status", "idle", Duration::from_secs(15));
    // This test is about capture and transport: the words as heard, with
    // capitals (the page asks for punctuation and grammar by default).
    driver.script("document.getElementById('punctuate').checked = false; document.getElementById('grammar').checked = false");

    // The recording, handed to the page in pieces, and a microphone that
    // plays it.
    let pcm = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/public-jfk.pcm"
    ))
    .unwrap();
    driver.script("window.__hex = ''");
    for piece in pcm.chunks(20_000) {
        let hex: String = piece.iter().map(|b| format!("{b:02x}")).collect();
        driver.script(&format!("window.__hex += '{hex}'"));
    }
    driver.script(
        "const h = window.__hex; const samples = new Int16Array(h.length / 4); \
         for (let i = 0; i < samples.length; i++) { \
           const v = parseInt(h.substr(i * 4, 2), 16) | (parseInt(h.substr(i * 4 + 2, 2), 16) << 8); \
           samples[i] = v >= 32768 ? v - 65536 : v; } \
         window.__fallback = 0; \
         const make = AudioContext.prototype.createScriptProcessor; \
         AudioContext.prototype.createScriptProcessor = function () { window.__fallback++; return make.apply(this, arguments); }; \
         navigator.mediaDevices.getUserMedia = async () => { \
           const context = new AudioContext(); \
           const buffer = context.createBuffer(1, samples.length, 16000); \
           const data = buffer.getChannelData(0); \
           for (let i = 0; i < samples.length; i++) data[i] = samples[i] / 32768; \
           const source = context.createBufferSource(); source.buffer = buffer; \
           const out = context.createMediaStreamDestination(); source.connect(out); source.start(); \
           window.__player = context; return out.stream; };",
    );

    driver.script("document.getElementById('toggle').click()");
    driver.wait_for("status", "listening", Duration::from_secs(20));
    let began = Instant::now();
    let mut seen = Vec::new();
    while began.elapsed() < Duration::from_secs(13) {
        let now = driver.text_of("text");
        if !now.is_empty() && seen.last() != Some(&now) {
            seen.push(now);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let player = driver.script("return [window.__player && window.__player.state, window.__player && window.__player.sampleRate, window.__fallback]");
    eprintln!(
        "{} distinct live updates; last: {:?}; player {player}",
        seen.len(),
        seen.last()
    );
    assert!(
        seen.len() >= 5,
        "expected live updates in the page, saw {seen:?} (player {player})"
    );

    driver.script("document.getElementById('toggle').click()");
    let status = driver.wait_for("status", "done", Duration::from_secs(30));
    let text = driver.text_of("text");
    eprintln!("status {status:?}, final text in the page: {text:?}");
    let words = |s: &str| {
        s.to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(words(&text), words(EXPECTED));
    // The AudioWorklet path, not the fallback.
    assert_eq!(player[2].as_u64(), Some(0), "capture path");
}
