//! The two browser clients (the relay's own and the Discourse component's)
//! carry the same audio conversion.

fn resampler(source: &str) -> String {
    let from = source
        .find("function makeResampler")
        .expect("makeResampler");
    let to = from + source[from..].find("const WORKLET").expect("WORKLET");
    source[from..to]
        .lines()
        // Comments differ in how they are wrapped; code may not.
        .map(|line| line.split("//").next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn discourse_client_has_the_relay_clients_resampler() {
    let relay = gtscribe_server::CLIENT_JS;
    let discourse =
        include_str!("../../../discourse-gtscribe/javascripts/discourse/lib/gtscribe-client.js");
    let (a, b) = (resampler(relay), resampler(discourse));
    assert!(
        a.contains("Math.sin") && a.len() > 800,
        "not the filter: {a}"
    );
    assert_eq!(a, b);
    // Definition, worklet and fallback in both; the relay's client also
    // converts recordings.
    for (source, uses) in [(relay, 4), (discourse, 3)] {
        // Neither goes back to picking samples without filtering.
        assert!(!source.contains("ratio = sampleRate / 16000"));
        // The worklet names the function itself (minifiers rename it here).
        assert!(source.contains("\"const makeResampler = \" + makeResampler.toString()"));
        assert_eq!(source.matches("makeResampler(").count(), uses);
    }
}

fn relay_session(source: &str) -> String {
    let from = source.find("function relaySession").expect("relaySession");
    let to = from
        + source[from..]
            .find("async function start")
            .expect("the function after it");
    source[from..to]
        .lines()
        .map(|line| line.split("//").next().unwrap_or("").trim())
        .filter(|line| !line.is_empty() && *line != "export")
        .collect::<Vec<_>>()
        .join("\n")
}

/// Going on in a new relay session when the connection is lost is the
/// same code in both clients; the relay's own is the one run in Chrome.
#[test]
fn discourse_client_has_the_relay_clients_reconnection() {
    let relay = gtscribe_server::CLIENT_JS;
    let discourse =
        include_str!("../../../discourse-gtscribe/javascripts/discourse/lib/gtscribe-client.js");
    let (a, b) = (relay_session(relay), relay_session(discourse));
    assert!(
        a.contains("async function reconnect") && a.len() > 2000,
        "{a}"
    );
    assert_eq!(a, b);
    for source in [relay, discourse] {
        assert_eq!(
            source.matches("relaySession(").count(),
            2,
            "defined and used once"
        );
        assert_eq!(
            source.matches("session.send(").count(),
            2,
            "worklet and fallback"
        );
    }
}

/// The reconnection logic run by itself in Node, with pretend sockets and
/// a pretend clock: the cases a real browser test cannot easily stage.
/// Skipped where there is no `node`.
#[test]
fn reconnection_logic_in_node() {
    let source = gtscribe_server::CLIENT_JS;
    let from = source.find("function relaySession").unwrap();
    let to = from + source[from..].find("async function start").unwrap();
    let script = format!(
        "{}\n{}\n{}",
        r#"
const assert = require("assert");
let now = 0;
const Date = { now: () => now };
const setTimeout = (run, ms) => { now += ms; queueMicrotask(run); };
const WebSocket = { OPEN: 1 };
function socket() {
  return {
    readyState: 1, sent: [],
    send(data) { this.sent.push(data); },
    close() { if (this.readyState === 1) { this.readyState = 3; if (this.onclose) this.onclose(); } },
    say(record) { this.onmessage({ data: JSON.stringify(record) }); },
  };
}
const tick = () => new Promise((resolve) => setImmediate(resolve));
const audio = (samples) => new ArrayBuffer(samples * 2);
function dictation(sockets) {
  const seen = { partials: [], finals: [], ended: 0 };
  const session = relaySession(
    () => { const next = sockets.shift(); return next ? Promise.resolve(next) : Promise.reject(new Error("no network")); },
    (text, record) => seen.partials.push(record),
    (record) => seen.finals.push(record),
    () => { seen.ended++; },
    (message, partial) => Object.assign(new Error(message), { partial }),
  );
  return { session, seen };
}
"#,
        &source[from..to],
        r#"
(async () => {
  // One session, nothing lost.
  {
    const a = socket();
    const { session, seen } = dictation([a]);
    await session.begin();
    session.send(audio(800));
    a.say({ type: "partial", text: "Hello", raw_text: "hello", settled_words: 0, audio_seconds: 0.04 });
    const finished = session.finish();
    assert.deepStrictEqual(a.sent[1], "finish");
    a.say({ type: "final", text: "Hello there", raw_text: "hello there", confidence: 0.9 });
    assert.strictEqual(await finished, "Hello there");
    assert.strictEqual(seen.partials[0].text, "Hello");
    assert.strictEqual(seen.finals[0].raw_text, "hello there");
    assert.strictEqual(seen.ended, 1);
  }
  // The connection is lost after a result that reached 0.1 s: the text
  // stays, the audio after it goes to the new session, counts go on.
  {
    const [a, b] = [socket(), socket()];
    const { session, seen } = dictation([a, b]);
    await session.begin();
    const pieces = [audio(800), audio(800), audio(800), audio(800)];   // 50 ms each
    pieces.forEach((p) => session.send(p));
    a.say({ type: "partial", text: "And so", raw_text: "and so", settled_words: 1, audio_seconds: 0.1 });
    a.close();
    await tick();
    // Pieces three and four had not been covered; (the piece before the
    // position is kept too when it is the only one left).
    assert.deepStrictEqual(b.sent, [pieces[2], pieces[3]]);
    session.send(audio(800));
    assert.strictEqual(b.sent.length, 3);
    b.say({ type: "partial", text: "My fellow", raw_text: "my fellow", settled_words: 1, audio_seconds: 0.05 });
    const last = seen.partials[seen.partials.length - 1];
    assert.strictEqual(last.text, "And so my fellow");          // no sentence capital in mid-sentence
    assert.strictEqual(last.raw_text, "and so my fellow");
    assert.strictEqual(last.settled_words, 3);
    assert.ok(Math.abs(last.audio_seconds - 0.15) < 1e-9);
    // A name keeps its capital.
    b.say({ type: "partial", text: "Americans ask", raw_text: "Americans ask", settled_words: 2, audio_seconds: 0.1 });
    assert.strictEqual(seen.partials[seen.partials.length - 1].text, "And so Americans ask");
    const finished = session.finish();
    b.say({ type: "final", text: "Americans ask not", raw_text: "Americans ask not" });
    assert.strictEqual(await finished, "And so Americans ask not");
    assert.strictEqual(seen.finals[0].raw_text, "and so Americans ask not");
  }
  // After a sentence end the new session's capital stays.
  {
    const [a, b] = [socket(), socket()];
    const { session, seen } = dictation([a, b]);
    await session.begin();
    session.send(audio(1600));
    a.say({ type: "partial", text: "It is done.", raw_text: "it is done", audio_seconds: 0.1 });
    a.close();
    await tick();
    b.say({ type: "partial", text: "Now the next", raw_text: "now the next" });
    assert.strictEqual(seen.partials[1].text, "It is done. Now the next");
  }
  // Lost while finishing: the new session is asked to finish as well.
  {
    const [a, b] = [socket(), socket()];
    const { session } = dictation([a, b]);
    await session.begin();
    session.send(audio(800));
    a.say({ type: "partial", text: "One", audio_seconds: 0.01 });
    const finished = session.finish();
    a.close();
    await tick();
    assert.deepStrictEqual(b.sent.slice(-1), ["finish"]);
    assert.strictEqual(b.sent.length, 2);
    b.say({ type: "final", text: "two" });
    assert.strictEqual(await finished, "One two");
  }
  // No network for 19 s, then back: it goes on. For more than 20 s: it
  // gives up with what was shown.
  for (const [failures, comes_back] of [[38, true], [100, false]]) {
    now = 0;
    const [a, b] = [socket(), socket()];
    const sockets = [a];
    const { session, seen } = dictation(sockets);
    await session.begin();
    session.send(audio(800));
    a.say({ type: "partial", text: "Kept", audio_seconds: 0.05 });
    let tries = 0;
    sockets.shift = () => (++tries > failures ? b : undefined);
    sockets.length = 0;
    a.close();
    for (let i = 0; i < 300; i++) await tick();
    if (comes_back) {
      assert.strictEqual(tries, failures + 1);
      b.say({ type: "final", text: "going" });
      assert.strictEqual(await session.result, "Kept going");
    } else {
      const error = await session.result.catch((e) => e);
      assert.strictEqual(error.message, "speech session closed");
      assert.strictEqual(error.partial, "Kept");
      assert.ok(now >= 20000 && now < 21000, String(now));
      assert.strictEqual(seen.ended, 1);
    }
  }
  // Sessions that open and close again without a word: not for ever.
  {
    const sockets = Array.from({ length: 20 }, socket);
    const all = sockets.slice();
    const { session } = dictation(sockets);
    await session.begin();
    for (const s of all) { s.close(); await tick(); }
    const error = await session.result.catch((e) => e);
    assert.strictEqual(error.message, "speech session closed");
    assert.strictEqual(20 - sockets.length, 6, "the first and five more");
  }
  // An error from the relay is not a lost connection; cancel ends it quietly.
  {
    const a = socket();
    const { session } = dictation([a, socket()]);
    await session.begin();
    a.say({ type: "partial", text: "So far" });
    a.say({ type: "error", message: "upstream failed", partial: "So far" });
    const error = await session.result.catch((e) => e);
    assert.strictEqual(error.message, "upstream failed");
    assert.strictEqual(error.partial, "So far");
    const b = socket();
    const sockets = [b, socket()];
    const second = dictation(sockets);
    await second.session.begin();
    second.session.cancel();
    await tick();
    assert.strictEqual(sockets.length, 1, "no new connection after cancel");
    assert.deepStrictEqual(b.sent, ["cancel"]);
  }
  console.log("ok");
})().catch((error) => { console.error(error); process.exit(1); });
"#
    );
    let path = std::env::temp_dir().join(format!("gtscribe-reconnect-{}.js", std::process::id()));
    std::fs::write(&path, script).unwrap();
    let out = match std::process::Command::new("node").arg(&path).output() {
        Ok(out) => out,
        Err(e) => {
            eprintln!("skipped: no node ({e})");
            return;
        }
    };
    let _ = std::fs::remove_file(&path);
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "ok",
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
