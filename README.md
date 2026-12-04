# gtscribe

Speech-to-text client for Google's paired `/down` + `/up` voice-search
endpoints, written in Rust, with a C library that other languages plug into.
It streams raw audio, delivers live partial results, and returns the final
transcript. No API key, account or Google SDK is involved.

These are undocumented Google endpoints. They can change or disappear without
notice; see the roadmap for how that is detected and handled. Audio you
transcribe is sent to Google.

**Status and what has actually been verified: [ROADMAP.md](ROADMAP.md).**
Protocol details: [docs/protocol.md](docs/protocol.md).

## Audio format

Raw signed 16-bit little-endian PCM, 16,000 Hz, mono, with no WAV header:

```bash
ffmpeg -i recording.wav -ar 16000 -ac 1 -f s16le recording.pcm
```

## Command line

```bash
cargo build --release
target/release/gtscribe transcribe recording.pcm            # as fast as possible
target/release/gtscribe transcribe recording.pcm --paced    # at speaking speed
ffmpeg -f pulse -i default -ar 16000 -ac 1 -f s16le - | target/release/gtscribe transcribe -
```

Partial results are JSON lines on stderr, the final result is one JSON line
on stdout. Each partial replaces the previous one. Exit status: 0 success,
1 error, 130 cancelled (Ctrl-C). `--timeout SECONDS` sets an overall deadline.

## Rust

```rust
use gtscribe_core::{recognize, Options, StreamingSession};

// A file or any reader:
let result = recognize(std::fs::File::open("recording.pcm")?, false, &Options::default(), |partial| {
    eprintln!("{partial}");
})?;
println!("{}", result.text);

// Live audio:
let mut session = StreamingSession::start(Options::default(), |partial| eprintln!("{partial}"))?;
session.write(&pcm_chunk)?;          // call as audio is captured
let result = session.finish()?;      // or session.cancel()
```

## C

Header: [`crates/gtscribe-ffi/include/gtscribe.h`](crates/gtscribe-ffi/include/gtscribe.h).
`cargo build --release -p gtscribe-ffi` produces `libgtscribe.so` /
`gtscribe.dll` and a static library.

```c
char *text = NULL, *error = NULL;
if (gts_recognize(pcm, len, 0, NULL, on_partial, NULL, &text, &error) == GTS_OK)
    puts(text);
gts_string_free(text);
gts_string_free(error);
```

## Python

[`bindings/python/gtscribe.py`](bindings/python/gtscribe.py) is a single file
with no dependencies; point `GTSCRIBE_LIB` at the shared library.

```python
import gtscribe
text = gtscribe.recognize(open("recording.pcm", "rb").read(), on_partial=print)

with gtscribe.Session(on_partial=print) as session:
    session.write(chunk)
    text = session.finish()
```

## Network

Connections go to `www.google.com:443` over TLS with normal certificate
verification. `HTTPS_PROXY` (an HTTP CONNECT proxy) is honoured by default.

## Tests

```bash
cargo test                                             # offline, real sockets
GTSCRIBE_LIVE=1 cargo test -p gtscribe-core --test live -- --test-threads=1   # live
```

The live tests send the bundled public recording in `tests/fixtures`.
