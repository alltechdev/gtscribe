# gtscribe for iOS and macOS (Swift)

A Swift package over the C library: whole recordings, live sessions with
partial results, punctuation that settles as partials arrive, and text
formatting.

```bash
scripts/build-apple.sh            # on a Mac with Xcode: GtscribeFFI.xcframework
cd bindings/swift && swift test   # GTSCRIBE_LIVE=1 for the live tests
```

Then add `bindings/swift` to an app as a local package and `import Gtscribe`:

```swift
// A whole recording (16 kHz mono 16-bit PCM, or a WAV file's bytes):
let text = try Gtscribe.recognize(pcm, onPartial: { partial in print(partial) })

// Live, from the microphone:
let punctuation = Gtscribe.LivePunctuation()
var session: Gtscribe.Session!
session = try Gtscribe.Session(onPartial: { text in
    let shown = punctuation.partial(text, audioSeconds: session.audioSeconds)
    DispatchQueue.main.async { label.text = shown }
})
// for each 16 kHz chunk from the microphone:
punctuation.audio(chunk)
try session.write(chunk)
// when the user stops:
let final = punctuation.finish(try session.finish())
```

Another language: `Gtscribe.Options(locale: "es_ES")`, and for its
punctuation `Gtscribe.LivePunctuation(model: <contents of models/punct-es.bin>,
locale: "es_ES")`.

Partial results arrive on a library thread. Converting the microphone's
audio to 16 kHz mono 16-bit PCM is the app's part (`AVAudioConverter`). The
app needs network access and, for live dictation, the microphone permission
(`NSMicrophoneUsageDescription`).

Tested on every push: on macOS and in the iPhone simulator, live against
Google (`.github/workflows/platforms.yml`, job `ios`).
