# gtscribe

Fast speech-to-text through Google's voice-search speech endpoints, in pure
Rust. Live partial results as you speak, automatic punctuation in 17
languages, grammar fixes for English, no API key or account. Small enough
for low-end phones: 2 to 3 MB, 4 to 9 MB of memory while running.

Runs on **Android, Linux (x86-64 and ARM64), Windows, macOS, iOS and the
web**, through a Rust crate, a C library, Java/Kotlin (JNI), C#/.NET, Swift,
a WebSocket relay for browsers, and a command-line tool.

**Try it in the browser: [gtscribe.alltech.dev](https://gtscribe.alltech.dev)**
(a public preview of the relay: pick a language, press the button, talk).

> The endpoints are undocumented: Google can change them without notice, and
> audio is sent to Google. How changes are noticed and handled is in
> [docs/api-drift.md](docs/api-drift.md); what has been verified, and how,
> is in [ROADMAP.md](ROADMAP.md).

## Features

- **Live text:** partial results arrive a median 0.4 s after you start and
  0.09 s behind the audio; each one replaces the one before. The final
  result follows the last audio by a median 0.26 s.
- **Sessions of any length:** the service ends a session after five
  minutes; the client carries on in a new one at a pause, and you see one
  session and one text. A connection lost mid-sentence is picked up the
  same way, without losing what was shown.
- **Punctuation** that settles instead of flickering on partial results,
  helped by the pauses and the voice in the audio: built in for English,
  and a model file each for Spanish, German, French, Italian, Portuguese,
  Dutch, Polish, Russian, Indonesian, Turkish, Ukrainian, Vietnamese,
  Korean, Hindi, Hebrew and Arabic (0.6 to 1.8 MB each, in `models/`).
- **Grammar fixes** for English that change text only when the fix is
  certain ("they was" → "they were"); see [docs/grammar.md](docs/grammar.md).
- **Cleanup**, off unless asked for: the final result without stutters
  ("the the"), restarts and "you know" or "I mean" as fillers
  (`--clean`; [docs/grammar.md](docs/grammar.md#cleanup)).
- **Any audio:** raw 16 kHz PCM, or WAV of any usual kind (any rate,
  channels and sample format), converted with a proper filter.
- **Confidence and alternatives** for each stretch of speech, settled-word
  counts for showing the still-changing words lighter, and how far into
  the audio each result reaches.
- **Robust in practice:** retries a session dropped before any result,
  works through HTTP proxies, resumes TLS between sessions, can open its
  connections ahead of time, and can raise a quieter second speaker
  (`--steady-level`). Everything seen going wrong live, and what is done
  about it: [docs/reliability.md](docs/reliability.md).

## Quick start

```bash
cargo build --release
target/release/gtscribe transcribe in.wav --text-mode auto             # with punctuation
target/release/gtscribe transcribe in.wav --text-mode auto --grammar   # and grammar fixes
target/release/gtscribe transcribe in.wav --text-mode auto --clean     # without stutters and fillers
target/release/gtscribe transcribe in.wav --text-mode auto --text      # just the text, one line
arecord -f S16_LE -r 16000 -c 1 -t raw | target/release/gtscribe transcribe - --text-mode auto   # live from the microphone
```

Built with the `mic` feature (`cargo build --release --features mic`; on
Linux it needs the ALSA headers, `libasound2-dev`), the CLI records from
the default microphone itself on Linux, macOS and Windows, and a library
user gets `gtscribe_core::Microphone`, a reader of the PCM the service
takes:

```bash
target/release/gtscribe transcribe --mic --text-mode auto --auto-stop 2
```

The CLI prints partial results on stderr and the final result as JSON on
stdout (exit 0, 1 on failure, 130 when cancelled). Other formats go through
ffmpeg first; an MP3, Ogg, FLAC or M4A file given directly is refused with
that advice rather than sent as noise:

```bash
ffmpeg -i in.mp3 -f wav - | target/release/gtscribe transcribe -
```

## Use it from your code

**Rust** — `crates/gtscribe-core`

```rust
let mut s = gtscribe_core::StreamingSession::start(Default::default(), |partial| println!("{partial}"))?;
s.write(&pcm)?;                 // as audio is captured
let text = s.finish()?.text;    // or s.cancel()

// A file: WAV of any usual kind, or raw PCM.
let file = gtscribe_core::Audio::new(std::fs::File::open("in.wav")?);
let text = gtscribe_core::recognize(file, false, &Default::default(), |_| {})?.text;
```

**C** — `crates/gtscribe-ffi/include/gtscribe.h` (shared or static library)

```c
gts_recognize(pcm, len, 0, NULL, on_partial, NULL, &text, &error);
```

**Java / Kotlin (Android and desktop)** — `bindings/java`, library
`gtscribe_jni`; an Android library (AAR) and sample app in
[android/](android/README.md)

```java
try (Gtscribe.Session s = new Gtscribe.Session(text -> show(text))) {
    s.write(buffer, 0, n);
    String text = s.finish();
}
```

**C# / .NET** — `bindings/dotnet/Gtscribe.cs`

```csharp
using (var s = new Gtscribe.Session(text => Show(text))) {
    s.Write(buffer, 0, n);
    string text = s.Finish();
}
```

**Swift (iOS and macOS)** — a Swift package in
[bindings/swift](bindings/swift/README.md)

```swift
let session = try Gtscribe.Session(onPartial: { text in show(text) })
try session.write(chunk)
let text = try session.finish()
```

**Web** — browsers cannot call the endpoint directly, so run the relay and
use the browser client it serves (`/gtscribe.js`):

```bash
gtscribe-server --listen 127.0.0.1:8787 --allow-origin https://your.site --punctuate
```

```js
const session = await Gtscribe.start({ url: "wss://your.site/gtscribe/ws", onPartial: (text) => show(text) });
const text = await session.finish();
const text2 = await Gtscribe.transcribeFile(input.files[0], { url, onPartial });  // a recording
```

The relay also takes a whole recording over plain HTTP:

```bash
curl --data-binary @clip.wav "http://127.0.0.1:8787/transcribe?locale=en_US"
# {"type":"final","raw_text":"and so my fellow americans ...","text":"And so my fellow Americans ...","confidence":0.957}
```

Its whole API, including per-session settings and limits for running it
in public, is in [docs/relay-api.md](docs/relay-api.md). The browser
client converts the microphone to 16 kHz with a filter (so hiss cannot
become misheard words), and reconnects by itself if the connection to the
relay drops in the middle of a dictation.

**Discourse** — a theme component that adds a dictation button to the
composer: install `https://github.com/alltechdev/discourse-gtscribe` as a
theme component ([details](discourse-gtscribe/README.md)).

## Languages and punctuation

Pick the language with `--locale es_ES` (CLI and relay), the `locale`
option in code, or `locale: "es_ES"` in the browser client; one relay
serves every language. Which locales work, and how well:
[docs/languages.md](docs/languages.md).

Punctuation: `--text-mode auto` in the CLI, `--punctuate` on the relay,
format mode 2 (3 with grammar fixes) in C and Java; cleanup with `gts_clean`
and its counterpart in each binding. For partial results use
the live punctuator (`gtscribe_auto::LivePunctuator` in Rust, `gts_live_*`
in C, `LivePunctuation` in Java, .NET and Swift): marks settle instead of
flickering, and given the audio, it uses pauses and how the voice falls and
rises to place sentence ends and commas.

Another language takes its model file: `--locale es_ES --text-mode auto
--punctuation-model models/punct-es.bin` in the CLI, `--punctuate
--punctuation-model es=models/punct-es.bin` (repeatable) on the relay,
`gts_live_new_with_model` in C, a model argument to `LivePunctuation` in
Java, .NET and Swift. Spanish questions get their "¿", French ones their
space before the "?", Hindi its danda ("।"), Arabic its own comma and
question mark. A model for a further language takes its text and about
half an hour of training (`scripts/prepare-text-other-language.sh`).

## Measured

| | |
|---|---|
| Read audiobooks (LibriSpeech test-clean, 2,620 clips) | 6.4 % word error rate |
| Harder recordings (LibriSpeech test-other, 2,581 clips) | 14.6 % |
| Read Wikipedia sentences (FLEURS en_us, 647 clips) | 9.9 % |
| Conversation, 16 accent groups (EdAcc, 1,373 segments) | 33.6 %, mostly fillers and repeats left out |
| Single command words (Speech Commands, 1,022 clips) | 65 % recognized |
| 20 other languages (FLEURS, 120 clips each) | 4.7 % (Spanish) to 10.3 % for eleven of them; by characters 5.3 % Thai, 6.1 % Japanese, 10.6 % Cantonese, 18.0 % Mandarin; see [docs/languages.md](docs/languages.md) |
| Punctuation on single sentences recognized live (2,017 LibriSpeech utterances) | sentence end F1 88.5 %; 59 % of commas written are right, 42 % of the reference's found |
| Punctuation in long dictation (299 recordings of about 120 words) | sentence end F1 69.1 % (56.2 % from the words alone); commas 46 % right, 47 % found |
| Punctuation in spontaneous speech (832 stretches of earnings calls, 1,645 parliament speeches) | sentence end F1 55.9 % in the calls, 89.5 % in parliament; commas 34 % and 45 % |
| Punctuation in 16 more languages (FLEURS, every dev recording) | sentence end F1 82.6 to 93.5 % on single recordings, 72 to 90 % in long dictations |
| A second speaker 20 dB quieter | 85 % of the words kept; 98 % with `--steady-level` |
| First partial result after starting | 0.4 s median |
| Partial result behind the audio, in real time | 0.09 s median |
| Final result after the last audio, in real time | 0.26 s median |
| Size and memory | 2.0 to 3.0 MB per platform; 4 to 7 MB while running (x86-64 and ARM64), 9 MB after twenty minutes of dictation with punctuation |

Recognition is Google's; these numbers measure it. Details and raw
results: [docs/accuracy.md](docs/accuracy.md),
[docs/text-quality.md](docs/text-quality.md),
[docs/performance.md](docs/performance.md); the commands behind every
number: [docs/measuring.md](docs/measuring.md).

## Testing

```bash
scripts/ci-local.sh          # offline
scripts/ci-local.sh --live   # also live against Google (sends tests/fixtures/public-jfk.pcm),
                             # including the relay and, where Chrome is installed, the browser client
```

GitHub Actions run the same checks live on every push: Linux x86-64 (with
Chrome and Firefox), Linux ARM64, Windows, macOS, the iPhone simulator and an
Android emulator, with the C, Java, .NET and Swift bindings. A live check
that fails runs once more before it counts (`scripts/twice.sh`): a network
blip on a runner is not a broken build, a failure twice in a row is. The Discourse
component is tested in a real, current Discourse on every change and every
week, and a daily canary sends one recording and opens an issue if the
service answers differently. Without Actions, run `gtscribe canary` from a
scheduler of your own.

## Documentation

- [docs/relay-api.md](docs/relay-api.md) — the relay's WebSocket and HTTP API
- [docs/languages.md](docs/languages.md) — supported locales and how well each works
- [docs/accuracy.md](docs/accuracy.md) — recognition accuracy, measured
- [docs/text-quality.md](docs/text-quality.md) — punctuation quality, measured
- [docs/grammar.md](docs/grammar.md) — what the grammar fixes change, and never change
- [docs/reliability.md](docs/reliability.md) — failures seen live and how they are handled
- [docs/performance.md](docs/performance.md) — latency, size, memory
- [docs/api-history.md](docs/api-history.md) and [docs/api-drift.md](docs/api-drift.md) — how stable the service has been, and what happens if it changes
- [docs/protocol.md](docs/protocol.md) — the wire protocol
- [docs/measuring.md](docs/measuring.md) — reproducing every number
- [ROADMAP.md](ROADMAP.md) — status, and the record of every verified item

## Licence

The code is under either of the [Apache License, Version 2.0](LICENSE-APACHE)
or the [MIT licence](LICENSE-MIT), at your option. The built-in punctuation
model was trained on public text whose sources and licences are listed in
[docs/text-quality.md](docs/text-quality.md). These licences cover this
code only: the speech service is Google's and undocumented, and nothing
here grants a right to use it (see [docs/api-drift.md](docs/api-drift.md)).
Attribution notices are in [NOTICE](NOTICE).
