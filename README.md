# gtscribe

Fast speech-to-text through Google's paired voice-search endpoints. Pure Rust,
live partial results, automatic punctuation and grammar fixes, no API key or
account. Small
enough for low-end phones (2 to 3 MB, 5 to 9 MB of memory). Plugs into Android,
Linux (x86-64 and ARM64), Windows and the web through a C library, JNI, a
WebSocket relay, or the command line.

> Undocumented Google endpoints: they can change without notice. Audio is sent
> to Google. What is verified, and how, is in **[ROADMAP.md](ROADMAP.md)**.

## Audio

The service takes raw 16-bit little-endian PCM, 16 kHz, mono, no header;
that is what a live session is given (a microphone delivers it directly).

WAV files are read as they are by the command line, by the Rust crate
(`gtscribe_core::Audio` wraps any reader) and by the one-shot calls of the
C, Java and .NET libraries: 8 to 32-bit integer, floating point, A-law or
mu-law samples, any number of channels, 4 to 384 kHz, converted on the fly
with a filter that removes what 16 kHz cannot carry. In the browser,
`Gtscribe.transcribeFile` takes whatever the browser can decode. Anything
else goes through ffmpeg first (an MP3, Ogg, FLAC or M4A file given
directly is refused with that advice, not sent as noise):

```bash
ffmpeg -i in.mp3 -f wav - | target/release/gtscribe transcribe -
```

## Use it

**CLI** — partials on stderr, final JSON on stdout; exit 0 / 1 / 130 (cancelled)

```bash
cargo build --release
target/release/gtscribe transcribe in.wav --text-mode auto     # with punctuation
target/release/gtscribe transcribe in.wav --text-mode auto --grammar   # and grammar fixes
target/release/gtscribe transcribe in.wav --text-mode auto --text      # just the text, one line
arecord -f S16_LE -r 16000 -c 1 -t raw | target/release/gtscribe transcribe - --text-mode auto   # live, for as long as you talk
```

A live session may last as long as needed. The service itself ends one
after five minutes; the client goes on in a new one at a pause, and the
caller sees a single session and a single text. The same happens when a
connection is lost in the middle of one: the text so far stays and a new
session takes over from the audio not yet recognized.

The service follows the loudest speech of a session and leaves out much
of what is said far below it: a second person further from the
microphone, or the same one across the room, loses one word in seven at
20 dB down. `--steady-level` (CLI and relay; `Options::steady_level`;
`steady_level = on` in a profile) raises such speech before it is sent
and brings those words back; it is off by default because in a noisy
place it would raise other people's talk too
([docs/reliability.md](docs/reliability.md)).

The browser client does the same one step out: if its connection to the
relay is lost in the middle of a dictation (a phone changing networks),
it goes on in a new relay session, keeps the text shown, sends the audio
not yet recognized again, and tries for 20 seconds before giving up.

**Rust** — `crates/gtscribe-core`

```rust
let mut s = gtscribe_core::StreamingSession::start(Default::default(), |partial| println!("{partial}"))?;
s.write(&pcm)?;                 // as audio is captured
let text = s.finish()?.text;    // or s.cancel()

// A file: WAV of any usual kind, or raw PCM.
let file = gtscribe_core::Audio::new(std::fs::File::open("in.wav")?);
let text = gtscribe_core::recognize(file, false, &Default::default(), |_| {})?.text;
```

**Java / Kotlin (Android and desktop)** — `bindings/java`, library `gtscribe_jni`

```java
try (Gtscribe.Session s = new Gtscribe.Session(text -> show(text))) {
    s.write(buffer, 0, n);
    String text = s.finish();
}
```

**C** — `crates/gtscribe-ffi/include/gtscribe.h`

```c
gts_recognize(pcm, len, 0, NULL, on_partial, NULL, &text, &error);
```

**C# / .NET** — `bindings/dotnet/Gtscribe.cs` over the C library (run live on Windows: 26 of 26 checks; on Linux with punctuated partials and a model file: 44 of 44)

```csharp
using (var s = new Gtscribe.Session(text => Show(text))) {
    s.Write(buffer, 0, n);
    string text = s.Finish();
}
```

**Web** — browsers cannot call the endpoint directly, so run the relay and
use `gtscribe.js` (served by it); a Discourse component is in
`discourse-gtscribe/` (install it from git with branch `discourse-component`).
The relay's API is in [docs/relay-api.md](docs/relay-api.md); a public
preview runs at https://gtscribe.alltech.dev

```bash
gtscribe-server --listen 127.0.0.1:8787 --allow-origin https://your.site
```

The relay also takes a whole recording over plain HTTP, for servers and
scripts that have a file and no need for live text (WAV of any usual kind
or raw PCM in, the final record as JSON out):

```bash
curl --data-binary @clip.wav "http://127.0.0.1:8787/transcribe?locale=en_US"
# {"type":"final","raw_text":"and so my fellow americans ...","text":"And so my fellow Americans ...","confidence":0.957}
```

Pages on an origin given with `--allow-origin` may post to it with
`fetch` as well.

```js
const session = await Gtscribe.start({ url, onPartial: (text) => show(text) });   // microphone
const text = await session.finish();
const text2 = await Gtscribe.transcribeFile(input.files[0], { url, onPartial });  // a recording
```

The client captures the microphone at the browser's rate and brings it to
16 kHz with a filter, so hiss above the speech band cannot turn into
misheard words; tested in real Chrome (also without AudioWorklet) and
in Firefox. A
recording can be in any format the browser decodes (WAV, MP3, M4A, Ogg,
WebM) and is sent faster than it plays; the relay's `--max-seconds`
(default 120) bounds how long one session may take.

Each partial **replaces** the previous one. If a session fails after
partials were shown, the last partial was never confirmed: keep it on
screen marked as such (the relay's error record carries it as `partial`).
`HTTPS_PROXY` is honoured; TLS sessions are resumed between recognitions.
Half a second of silence is sent after the last audio, because a word right
before the end is otherwise often lost (`trailing_silence`,
`--trailing-silence`). It goes out at once, so a live session does not wait
for it: in real time a partial result is a median 0.09 s behind the audio
it covers and the final result follows the last audio by a median 0.26 s
([docs/performance.md](docs/performance.md)).
To start sending audio without waiting for the connections, open them when
a recording becomes likely (say, when the microphone button is pressed):
`gtscribe_core::preconnect`, `gts_preconnect` (C) or `Gtscribe.preconnect`
(Java). The next session uses them if they are still open and under 20 s
old, and connects as usual otherwise.

Other languages: `--locale es_ES` (CLI and relay), the `locale` option in
code, or `locale: "es_ES"` in the browser client (one relay then serves
every language). If Google
changes what the request must contain, a request profile (`key = value`
text) overrides the client values and paths without a new release:
`--profile` (CLI and relay), `profile` in `gts_options` (C), or the
`profile` argument (Java). Profiles after a `---` line are fallbacks, tried in order
when the service rejects the one before; see
[docs/api-drift.md](docs/api-drift.md).

Each partial also comes with the number of words at its start that the
service has settled on; the last one or two usually still change, and an
application can show them lighter (`Options::settled_words`,
`gts_session_settled_words`, `Session.settledWords()`, `settled_words` in
the relay's partial records). It also says how far into the audio it
reaches (`Options::audio_micros`, `gts_session_audio_seconds`,
`Session.audioSeconds()`, `audio_seconds` in the relay's records).

A result also says how sure the service is and what else it considered:
`Transcript::segments` in Rust gives each stretch of speech with its place
in the audio, a confidence from 0 to 1 and the other readings;
`Transcript::confidence()` sums it up. The CLI prints `confidence` in the
final record and the segments with `--details`; the relay's final record
has `confidence`. C, Java and .NET return the same as one JSON object:
`gts_recognize_details` / `gts_session_finish_details`,
`Gtscribe.recognizeDetails` / `Session.finishDetails`,
`Recognizer.RecognizeDetails` / `Session.FinishDetails`.

Punctuation is built in for English and comes as a model file for
Spanish, German, French, Italian, Portuguese, Dutch, Polish, Russian,
Indonesian, Turkish, Ukrainian, Vietnamese, Korean, Hindi, Hebrew and Arabic
(`models/punct-es.bin`, `-de`, `-fr`, `-it`, `-pt`, `-nl`, `-pl`, `-ru`,
`-id`, `-tr`, `-uk`, `-vi`, `-ko`, `-hi`, `-he`, `-ar`, 0.6 to 1.8 MB each;
see below); grammar fixes are English only. Format mode 2
(punctuation) or 3 (and grammar) in C and Java, `--text-mode auto
[--grammar]` in the CLI, `--punctuate [--grammar]` on the relay. Partial results get punctuation that
settles instead of flickering: `gtscribe_auto::LivePunctuator` in Rust,
`gts_live_*` in C, `Gtscribe.LivePunctuation` in Java, `LivePunctuation` in .NET; the CLI and the relay
use it. Given the audio, it also uses pauses in the speech to place
sentence ends and commas; pauses are matched to words by their place in
the audio, so this works for a recording sent in a tenth of its length as
well as for live speech. A short pause speaks for a comma and a long one
for a sentence end, and how the voice falls and rises around a pause
tells a sentence end from a comma: in long dictation recognized live (299
recordings of about 120 words) sentence end F1 is 69.1 % against 56.2 % from the words
alone, and twice as many of the commas are found; see
[docs/text-quality.md](docs/text-quality.md). The same modes
undo capitals the recognizer puts inside sentences ("a cold Lucid
indifference").

Another language takes its model file: `--locale es_ES --text-mode auto
--punctuation-model models/punct-es.bin` in the CLI,
`--punctuate --punctuation-model es=models/punct-es.bin` (repeatable) on
the relay, `Language::from_model` with `LivePunctuator::in_language` in
Rust, `gts_live_new_with_model` in C, `new LivePunctuation(model,
locale)` in Java and .NET. Spanish questions get their "¿", French ones their
space before the "?". On every FLEURS dev recording of each language
recognized live, sentence end F1 is 90.6 % (Spanish), 93.5 % (German),
87.1 % (French), 85.7 % (Italian), 91.8 % (Portuguese), 86.5 % (Dutch),
91.1 % (Polish), 88.7 % (Russian), 82.6 % (Indonesian), 88.9 %
(Turkish), 91.7 % (Ukrainian), 84.1 % (Vietnamese), 87.1 % (Korean),
91.1 % (Hindi, written with its danda: "।"), 88.5 % (Hebrew) and
85.3 % (Arabic, with its own comma and question mark),
and 72 to
90 % in long dictations of six recordings in a row. The files also undo
the capitals the recognizer puts inside sentences ("po czym Rzucając"):
half of them in the languages where it does so most; a model for a further language is its text and half an hour of
training (`scripts/prepare-text-other-language.sh`).

## Measured

| | |
|---|---|
| Read audiobooks (LibriSpeech test-clean, 2,620 clips) | 6.4 % word error rate |
| Harder recordings (LibriSpeech test-other, 2,581 clips) | 14.6 % |
| Read Wikipedia sentences (FLEURS en_us, 647 clips) | 9.9 % |
| Conversation, 16 accent groups (EdAcc, 1,373 segments) | 33.6 %, mostly fillers and repeats left out |
| Single command words (Speech Commands, 1,022 clips) | 65 % recognized |
| 20 other languages (FLEURS, 120 clips each) | 4.7 % (Spanish) to 10.3 % for eleven of them (Arabic with its spelling conventions set aside); by characters 5.3 % Thai, 6.1 % Japanese, 10.6 % Cantonese, 18.0 % Mandarin; see [docs/languages.md](docs/languages.md) |
| Punctuation added to speech recognized live (2,017 LibriSpeech utterances with punctuated references, pauses and voice used) | sentence end F1 88.5 %, 59 % of commas written are right and 42 % of the reference's are found, 31.1 % of utterances exactly as the reference |
| The same in long dictation (299 recordings of six utterances in a row, 118 words on average) | sentence end F1 69.1 % (56.2 % from the words alone), 46 % of commas written are right and 47 % found (51 % and 24 %) |
| Spontaneous speech: 832 stretches of earnings calls (11 hours, many accents) and 1,645 parliament segments, recognized live | sentence end F1 55.9 % in the calls (51.6 % from the words alone; the recognizer leaves out a quarter of their words), 89.5 % in the parliament segments; commas 34 % and 45 % |
| Stray capitals inside sentences on the same clips | 2.8 % of words as recognized, 1.4 % after the formatter |
| Punctuation in thirteen more languages (every FLEURS dev recording of each, recognized live) | sentence end F1 82.6 to 93.5 % on single recordings, 72 to 90 % in long dictations; exactly right 34 to 52 % of recordings |
| Stray capitals in those languages | halved in Italian, Portuguese, Dutch, Polish, Russian, Indonesian and Turkish (1.3 to 3.6 % of words as recognized) |
| A speaker 20 dB quieter than before in the same session | 85 % of the words kept; 98 % with `--steady-level` |
| First partial result after starting | 0.4 s median |
| Partial result behind the audio it covers, in real time | 0.09 s median |
| Final result after the last audio, in real time | 0.26 s median |
| Size and memory | 2.0 to 3.0 MB per platform, 4 to 7 MB while running (x86-64 and ARM64), 9 MB after twenty minutes of dictation with punctuation |

Recognition is Google's; these numbers measure it. Details and raw results:
[docs/accuracy.md](docs/accuracy.md), [docs/performance.md](docs/performance.md).

## Test

```bash
scripts/ci-local.sh          # offline
scripts/ci-local.sh --live   # also live against Google (sends tests/fixtures/public-jfk.pcm),
                             # including the relay and, where Chrome is installed, the browser client
```

On GitHub the same script runs live on Linux x86-64 and ARM64, with the
Java, C and .NET bindings on Windows and the library and sample app in an
Android emulator (`.github/workflows/platforms.yml`, `arm.yml`; started by
changing `.github/run-platforms` or `.github/run-arm`). A daily canary
(`canary.yml`) sends one recording and opens an issue if the service
answers differently. Where Actions cannot run, the same checks by hand are
in [docs/measuring.md](docs/measuring.md); the canary is then
`gtscribe canary` from a scheduler of your own.

## More

- [docs/accuracy.md](docs/accuracy.md) — measured word error rates
- [docs/text-quality.md](docs/text-quality.md) — measured punctuation quality
- [docs/grammar.md](docs/grammar.md) — what the grammar fixes change and never change
- [docs/languages.md](docs/languages.md) — supported locales
- [docs/reliability.md](docs/reliability.md) — failures seen live and how they are handled
- [docs/performance.md](docs/performance.md) — latency, size, memory
- [docs/api-history.md](docs/api-history.md) and [docs/api-drift.md](docs/api-drift.md) — how stable the service has been and what happens if it changes
- [docs/measuring.md](docs/measuring.md) — the commands behind every number
- [docs/protocol.md](docs/protocol.md) — the wire protocol

## Licence

The code is under either of the [Apache License, Version 2.0](LICENSE-APACHE)
or the [MIT licence](LICENSE-MIT), at your option. The built-in punctuation
model was trained on public text whose sources and licences are listed in
[docs/text-quality.md](docs/text-quality.md). These licences cover this
code only: the speech service is Google's and undocumented, and nothing
here grants a right to use it (see [docs/api-drift.md](docs/api-drift.md)).
