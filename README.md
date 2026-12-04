# gtscribe

Fast speech-to-text through Google's paired voice-search endpoints. Rust core,
live partial results, no API key or account. Plugs into Android, Linux and
Windows through a C library, JNI, Python, or the command line.

> Undocumented Google endpoints: they can change without notice. Audio is sent
> to Google. What is verified, and how, is in **[ROADMAP.md](ROADMAP.md)**.

## Audio

Raw 16-bit little-endian PCM, 16 kHz, mono, no header:

```bash
ffmpeg -i in.wav -ar 16000 -ac 1 -f s16le in.pcm
```

## Use it

**CLI** — partials on stderr, final JSON on stdout; exit 0 / 1 / 130 (cancelled)

```bash
cargo build --release
target/release/gtscribe transcribe in.pcm
arecord -f S16_LE -r 16000 -c 1 -t raw | target/release/gtscribe transcribe -
```

**Rust** — `crates/gtscribe-core`

```rust
let mut s = gtscribe_core::StreamingSession::start(Default::default(), |partial| println!("{partial}"))?;
s.write(&pcm)?;                 // as audio is captured
let text = s.finish()?.text;    // or s.cancel()
```

**Java / Kotlin (Android and desktop)** — `bindings/java`, library `gtscribe_jni`

```java
try (Gtscribe.Session s = new Gtscribe.Session(text -> show(text))) {
    s.write(buffer, 0, n);
    String text = s.finish();
}
```

**Python** — `bindings/python/gtscribe.py`, one file, no dependencies

```python
text = gtscribe.recognize(pcm_bytes, on_partial=print)
```

**C** — `crates/gtscribe-ffi/include/gtscribe.h`

```c
gts_recognize(pcm, len, 0, NULL, on_partial, NULL, &text, &error);
```

Each partial **replaces** the previous one. `HTTPS_PROXY` is honoured.

## Test

```bash
scripts/ci-local.sh          # offline
scripts/ci-local.sh --live   # also live against Google (sends tests/fixtures/public-jfk.pcm)
```

Protocol details: [docs/protocol.md](docs/protocol.md).
