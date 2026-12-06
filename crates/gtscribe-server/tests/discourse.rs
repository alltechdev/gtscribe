//! The Discourse theme component in a real Discourse: Chrome signs in to the
//! forum, points the component at a relay started by this test, opens the
//! composer, presses the dictation button, and its (fake) microphone plays
//! the public JFK recording. The words must appear in the composer while
//! the recording plays, and the punctuated text must be there after the
//! button is pressed again.
//!
//! Needs GTSCRIBE_LIVE=1, Chrome (GTSCRIBE_CHROME or /usr/bin/google-chrome)
//! and a Discourse with the component installed:
//!
//!   GTSCRIBE_DISCOURSE_URL       e.g. http://127.0.0.1:3000
//!   GTSCRIBE_DISCOURSE_USER      an admin (the test sets the relay address)
//!   GTSCRIBE_DISCOURSE_PASSWORD
//!   GTSCRIBE_DISCOURSE_THEME     the component's name (default "gtscribe dictation")
//!
//! The component's relay address is put back as it was at the end.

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
    /// The page's console messages, errors and log entries, as they came.
    log: Vec<String>,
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
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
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
        DevTools {
            reader,
            next_id: 0,
            log: Vec::new(),
        }
    }

    /// Send a DevTools command and return its result.
    fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.next_id += 1;
        let id = self.next_id;
        let request = serde_json::json!({"id": id, "method": method, "params": params});
        ws::write_text(self, &request.to_string(), true).unwrap();
        loop {
            match ws::read_message_up_to(self, false, 64 << 20).unwrap() {
                ws::Message::Text(t) => {
                    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                    if v["id"] == id {
                        return v["result"].clone();
                    }
                    self.note(&v);
                }
                other => panic!("unexpected DevTools message: {other:?}"),
            }
        }
    }

    fn note(&mut self, v: &serde_json::Value) {
        let p = &v["params"];
        let line =
            match v["method"].as_str() {
                Some("Runtime.consoleAPICalled") => {
                    format!(
                        "console.{}: {}",
                        p["type"].as_str().unwrap_or(""),
                        p["args"]
                            .as_array()
                            .map(|a| a
                                .iter()
                                .map(|x| x["value"].as_str().map(str::to_owned).unwrap_or_else(
                                    || x["description"].as_str().unwrap_or("").to_owned()
                                ))
                                .collect::<Vec<_>>()
                                .join(" "))
                            .unwrap_or_default()
                    )
                }
                Some("Runtime.exceptionThrown") => format!(
                    "exception: {}",
                    p["exceptionDetails"]["exception"]["description"]
                        .as_str()
                        .unwrap_or(p["exceptionDetails"]["text"].as_str().unwrap_or(""))
                ),
                Some("Log.entryAdded") => format!(
                    "{} {}: {} {}",
                    p["entry"]["source"].as_str().unwrap_or(""),
                    p["entry"]["level"].as_str().unwrap_or(""),
                    p["entry"]["text"].as_str().unwrap_or(""),
                    p["entry"]["url"].as_str().unwrap_or("")
                ),
                _ => return,
            };
        self.log.push(line);
    }

    /// Evaluate JavaScript in the page and return its value (null while the
    /// page is between documents, or when the expression throws).
    fn eval(&mut self, expression: &str) -> serde_json::Value {
        let r = self.call(
            "Runtime.evaluate",
            serde_json::json!({"expression": expression, "returnByValue": true, "userGesture": true, "awaitPromise": true}),
        );
        if let Some(e) = r["exceptionDetails"].as_object() {
            eprintln!("page: {}", e["exception"]["description"]);
        }
        r["result"]["value"].clone()
    }

    /// The console lines that mention the component or the relay, or are errors.
    fn relevant_log(&self) -> Vec<&String> {
        self.log
            .iter()
            .filter(|l| {
                let l = l.to_lowercase();
                l.contains("gtscribe")
                    || l.contains("error")
                    || l.contains("exception")
                    || l.contains("ws://")
                    || l.contains("security")
                    || l.contains("worklet")
            })
            .collect()
    }

    /// Wait until `expression` is true in the page.
    fn wait_until(&mut self, expression: &str, limit: Duration) {
        let start = Instant::now();
        while self.eval(expression) != serde_json::Value::Bool(true) {
            assert!(
                start.elapsed() < limit,
                "waited {limit:?} for {expression}; page at {}",
                self.eval("location.href")
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The composer's text, in either editor.
    fn composer_text(&mut self) -> String {
        self.eval(
            "(e => !e ? '' : e instanceof HTMLTextAreaElement ? e.value : e.innerText.trim())\
             (document.querySelector('.d-editor-input'))",
        )
        .as_str()
        .unwrap_or("")
        .to_owned()
    }
}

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

/// The JFK recording as a 16 kHz WAV for Chrome's fake microphone.
fn write_wav(path: &std::path::Path) {
    let pcm = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/public-jfk.pcm"
    ))
    .unwrap();
    let bytes = pcm.len() as u32;
    let mut wav = Vec::with_capacity(pcm.len() + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    wav.extend_from_slice(&pcm);
    std::fs::write(path, wav).unwrap();
}

/// A JSON string literal for JavaScript.
fn js(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string()
}

/// Text typed before dictation starts: the dictated text must follow it,
/// separated by a space.
const TYPED: &str = "Quoting Kennedy:";

/// The rich editor, the composer's default.
#[test]
fn live_dictation_in_the_discourse_rich_editor() {
    dictate_in_discourse(false);
}

/// The Markdown editor (a plain text box).
#[test]
fn live_dictation_in_the_discourse_markdown_editor() {
    dictate_in_discourse(true);
}

fn dictate_in_discourse(markdown: bool) {
    if !std::env::var("GTSCRIBE_LIVE").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set GTSCRIBE_LIVE=1");
        return;
    }
    let Ok(forum) = std::env::var("GTSCRIBE_DISCOURSE_URL") else {
        eprintln!("skipped: set GTSCRIBE_DISCOURSE_URL (and _USER, _PASSWORD)");
        return;
    };
    let forum = forum.trim_end_matches('/').to_owned();
    let user = std::env::var("GTSCRIBE_DISCOURSE_USER").expect("GTSCRIBE_DISCOURSE_USER");
    let password =
        std::env::var("GTSCRIBE_DISCOURSE_PASSWORD").expect("GTSCRIBE_DISCOURSE_PASSWORD");
    let theme = std::env::var("GTSCRIBE_DISCOURSE_THEME")
        .unwrap_or_else(|_| "gtscribe dictation".to_owned());
    let chrome_path =
        std::env::var("GTSCRIBE_CHROME").unwrap_or_else(|_| "/usr/bin/google-chrome".into());
    if !std::path::Path::new(&chrome_path).exists() {
        eprintln!("skipped: no Chrome at {chrome_path}");
        return;
    }

    // The relay, open to the forum's pages only, as it would be deployed.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let relay = listener.local_addr().unwrap().port();
    let forum_origin = forum.clone();
    std::thread::spawn(move || {
        serve(
            listener,
            Config {
                allowed_origins: vec![forum_origin],
                format: true,
                punctuate: true,
                ..Config::default()
            },
        )
    });

    let dir = std::env::temp_dir().join(format!(
        "gtscribe-discourse-{}-{}",
        std::process::id(),
        u8::from(markdown)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let wav = dir.join("jfk.wav");
    write_wav(&wav);
    let mut child = Command::new(&chrome_path)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--no-first-run",
            "--no-proxy-server",
            "--remote-debugging-port=0",
            "--window-size=1280,900",
            "--use-fake-ui-for-media-stream",
            "--use-fake-device-for-media-stream",
            "--autoplay-policy=no-user-gesture-required",
        ])
        .arg(format!(
            "--use-file-for-fake-audio-capture={}%noloop",
            wav.display()
        ))
        .arg(format!("--user-data-dir={}", dir.join("profile").display()))
        .arg(format!("{forum}/about"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start Chrome");
    let stderr = BufReader::new(child.stderr.take().unwrap());
    let _chrome = Chrome(child, dir.clone());
    let mut devtools_port = 0u16;
    for line in stderr.lines().map_while(Result::ok) {
        if let Some(rest) = line.split("DevTools listening on ws://127.0.0.1:").nth(1) {
            devtools_port = rest.split('/').next().unwrap().parse().unwrap();
            break;
        }
    }
    assert!(devtools_port != 0, "Chrome did not report a DevTools port");
    let start = Instant::now();
    let page_path = loop {
        let list = http_get(devtools_port, "/json/list");
        let body = list.find('[').map(|i| &list[i..]).unwrap_or("[]");
        let body = body.rfind(']').map(|i| &body[..=i]).unwrap_or("[]");
        let targets: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
        let found = targets
            .as_array()
            .and_then(|a| a.iter().find(|t| t["type"] == "page"));
        if let Some(url) = found.and_then(|t| t["webSocketDebuggerUrl"].as_str()) {
            break url.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no page: {list}");
        std::thread::sleep(Duration::from_millis(200));
    };
    let mut page = DevTools::connect(devtools_port, &page_path);
    page.call("Runtime.enable", serde_json::json!({}));
    page.call("Log.enable", serde_json::json!({}));
    page.wait_until(
        "document.readyState === 'complete' && !!document.querySelector('#main-outlet')",
        Duration::from_secs(120),
    );

    // Sign in, and point the component at this test's relay, through the
    // forum's own JSON API, as the forum's pages do.
    let api = r#"
        window.__api = async (method, path, body) => {
          const csrf = await (await fetch('/session/csrf', {headers: {'X-Requested-With': 'XMLHttpRequest'}})).json();
          const r = await fetch(path, {method, body: body && new URLSearchParams(body),
            headers: {'X-CSRF-Token': csrf.csrf, 'X-Requested-With': 'XMLHttpRequest'}});
          return {status: r.status, body: await r.text()};
        }; true"#;
    page.eval(api);
    let login = page.eval(&format!(
        "__api('POST', '/session', {{login: {}, password: {}}})",
        js(&user),
        js(&password)
    ));
    assert_eq!(login["status"], 200, "sign-in: {login}");
    assert!(
        !login["body"].as_str().unwrap_or("").contains("\"error\""),
        "sign-in: {login}"
    );
    let themes = page.eval("__api('GET', '/admin/themes.json')");
    let themes: serde_json::Value =
        serde_json::from_str(themes["body"].as_str().unwrap_or("{}")).unwrap();
    let component = themes["themes"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["name"] == theme.as_str()))
        .unwrap_or_else(|| panic!("no theme component named {theme:?} on the forum"));
    let id = component["id"].as_i64().unwrap();
    let before = component["settings"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["setting"] == "relay_url"))
        .and_then(|s| s["value"].as_str())
        .unwrap_or("")
        .to_owned();
    let set_relay = |page: &mut DevTools, url: &str| {
        let r = page.eval(&format!(
            "__api('PUT', '/admin/themes/{id}/setting', {{name: 'relay_url', value: {}}})",
            js(url)
        ));
        assert_eq!(r["status"], 200, "setting relay_url: {r}");
    };
    set_relay(&mut page, &format!("ws://127.0.0.1:{relay}/ws"));

    // A new topic's composer, with the dictation button in its toolbar.
    page.eval(&format!(
        "location.href = {}",
        js(&format!("{forum}/new-topic"))
    ));
    std::thread::sleep(Duration::from_millis(500));
    page.wait_until(
        "!!document.querySelector('.d-editor-input') && !!document.querySelector('.d-editor-button-bar .gtscribe-button')",
        Duration::from_secs(120),
    );
    let is_markdown = "document.querySelector('.d-editor-input') instanceof HTMLTextAreaElement";
    if page.eval(is_markdown) != serde_json::Value::Bool(markdown) {
        page.eval("document.querySelector('.composer-toggle-switch').click(); true");
        page.wait_until(
            &format!("({is_markdown}) === {markdown} && !!document.querySelector('.d-editor-button-bar .gtscribe-button')"),
            Duration::from_secs(30),
        );
    }
    eprintln!("editor: {}", if markdown { "Markdown" } else { "rich" });
    // One dictation button, with an icon no other button in the toolbar has
    // (a theme may have its own microphone, for voice messages).
    let toolbar = page.eval(
        "(() => { const bar = document.querySelector('.d-editor-button-bar'); \
           const icon = (b) => b.querySelector('use')?.getAttribute('href') ?? ''; \
           const ours = [...bar.querySelectorAll('.gtscribe-button')]; \
           const others = [...bar.querySelectorAll('button')].filter((b) => !b.classList.contains('gtscribe-button')); \
           return { count: ours.length, icon: ours[0] ? icon(ours[0]) : '', \
                    title: ours[0]?.getAttribute('title') ?? '', \
                    others: others.map((b) => b.className.split(' ').find((c) => c !== 'btn' && !c.startsWith('btn-') && c !== 'no-text') + '=' + icon(b)) }; })()",
    );
    eprintln!("toolbar: {toolbar}");
    assert_eq!(toolbar["count"], 1, "{toolbar}");
    // First of the toolbar's buttons, before bold.
    assert!(
        page.eval(
            "(() => { const all = [...document.querySelectorAll('.d-editor-button-bar button')]; \
               const ours = all.findIndex((b) => b.classList.contains('gtscribe-button')); \
               const bold = all.findIndex((b) => b.querySelector('use')?.getAttribute('href') === '#bold'); \
               return ours >= 0 && (bold < 0 || ours < bold); })()"
        ) == serde_json::Value::Bool(true),
        "the dictation button is not before bold: {toolbar}"
    );
    let ours = toolbar["icon"].as_str().unwrap_or("");
    assert!(!ours.is_empty(), "{toolbar}");
    assert!(
        toolbar["others"]
            .as_array()
            .is_some_and(|a| a.iter().all(|o| !o.as_str().unwrap_or("").ends_with(&format!("={ours}")))),
        "another toolbar button has the dictation icon: {toolbar}"
    );
    page.eval(&format!(
        "document.querySelector('.d-editor-input').focus(); document.execCommand('insertText', false, {}); true",
        js(TYPED)
    ));
    assert_eq!(page.composer_text(), TYPED);
    let button = "document.querySelector('.d-editor-button-bar .gtscribe-button')";
    page.eval(&format!("{button}.click(); true"));
    page.wait_until(
        &format!("{button}.classList.contains('gtscribe-listening')"),
        Duration::from_secs(20),
    );
    let began = Instant::now();

    let mut seen: Vec<String> = Vec::new();
    while began.elapsed() < Duration::from_secs(13) {
        let now = page.composer_text();
        if now != TYPED && seen.last() != Some(&now) {
            seen.push(now);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    eprintln!(
        "{} distinct live updates in the composer; last: {:?}",
        seen.len(),
        seen.last()
    );
    assert!(
        seen.len() >= 5,
        "expected live updates in the composer, saw {seen:?}; page console: {:#?}",
        page.relevant_log()
    );
    assert!(
        seen[0].len() < TYPED.len() + EXPECTED.len() / 2,
        "first update should be an early partial: {:?}",
        seen[0]
    );

    // Stop: the final, punctuated text stays in the composer.
    page.eval(&format!("{button}.click(); true"));
    page.wait_until(
        &format!("!{button}.classList.contains('gtscribe-listening')"),
        Duration::from_secs(10),
    );
    let start = Instant::now();
    let mut text = page.composer_text();
    while start.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(500));
        let now = page.composer_text();
        if now == text && now.ends_with('.') {
            break;
        }
        text = now;
    }
    eprintln!("final text in the composer: {text:?}");
    let words = |s: &str| {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(words(&text), words(&format!("{TYPED} {EXPECTED}")));
    assert!(
        text.starts_with(&format!("{TYPED} And so my fellow Americans")),
        "{text:?}"
    );
    assert!(text.ends_with("for your country."), "{text:?}");

    // Post it: the forum must have taken the dictated text as typed text.
    let title = format!(
        "Dictation check {} {}",
        std::process::id(),
        if markdown { "markdown" } else { "rich" }
    );
    page.eval(&format!(
        "(() => {{ const t = document.querySelector('#reply-title'); t.value = {}; \
           t.dispatchEvent(new Event('input', {{bubbles: true}})); return true; }})()",
        js(&title)
    ));
    page.eval("document.querySelector('.save-or-cancel .create, .save-or-cancel button.btn-primary').click(); true");
    page.wait_until(
        "/\\/t\\/[^/]+\\/\\d+/.test(location.pathname)",
        Duration::from_secs(60),
    );
    let topic = page
        .eval("location.pathname.match(/\\/t\\/[^/]+\\/(\\d+)/)[1]")
        .as_str()
        .unwrap()
        .to_owned();
    page.eval(api);
    let posted = page.eval(&format!("__api('GET', '/t/{topic}.json?include_raw=1')"));
    let posted: serde_json::Value =
        serde_json::from_str(posted["body"].as_str().unwrap_or("{}")).unwrap();
    let raw = posted["post_stream"]["posts"][0]["raw"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    eprintln!("posted as topic {topic}: {raw:?}");
    assert_eq!(raw.trim(), text.trim());

    set_relay(&mut page, &before);
    let removed = page.eval(&format!("__api('DELETE', '/t/{topic}.json')"));
    eprintln!("test topic removed: {}", removed["status"]);
}
