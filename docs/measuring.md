# Measuring it yourself

Every number in these documents comes from the commands below. Results are
JSON lines; the ones behind the published tables are in `docs/evidence/`
and can be scored again without sending anything.

## Recognition accuracy

1. Get recordings with reference text into a manifest: one line per clip,
   `id<TAB>path<TAB>reference[<TAB>tag]`, paths relative to the manifest.
   Audio is raw 16 kHz mono 16-bit PCM or WAV of any usual kind. The
   scripts write that form from the public corpora:

   | Script | Corpus |
   |---|---|
   | `scripts/prepare-librispeech.sh` | LibriSpeech (read audiobooks) |
   | `scripts/prepare-fleurs.sh` | FLEURS, any of its languages |
   | `scripts/prepare-edacc.sh` | EdAcc (conversation, many accents) |
   | `scripts/prepare-speech-commands.sh` | Speech Commands (single words) |
   | `scripts/make-variants.sh` | noise, speed, codecs, echo, volume applied to a manifest (ffmpeg) |

2. Send them:

   ```bash
   gtscribe bench manifest.tsv results.jsonl --jobs 4            # as fast as it goes
   gtscribe bench manifest.tsv results.jsonl --paced --partials  # at speaking speed, keeping every partial
   ```

   `--locale L` for another language, `--segments` to keep times and
   confidence, `--chunk-ms`, `--trailing-silence` and `--retries` to vary
   how audio is sent. Results are appended, so use a new file for a new
   run. `scripts/bench-summary.sh results.jsonl` summarizes failures,
   retries and timings.

3. Score:

   ```bash
   gtscribe score manifest.tsv results.jsonl                     # word error rate
   gtscribe score manifest.tsv results.jsonl --by speaker        # or length, tag, confidence
   gtscribe score manifest.tsv results.jsonl --worst 10 --confusions 20
   ```

   `gtscribe-tools tag-references manifest.tsv` writes the manifest with
   a tag per clip (numbers, names, both, neither) for `--by tag`.

   For other languages: `--plain` (nothing read as English), `--fold`
   (spelling that is not hearing: Arabic letter forms, Hindi nukta, Russian
   ё), `--chars` (character error rate), `--numbers LANG` (a number counts
   as one token however it is written), `--no-brackets` (drop what the
   reference has in round brackets). With `--paced --partials` results the
   score also reports how far partial results are behind the audio and how
   long the final result takes after it.

## Latency, size, memory

```bash
gtscribe transcribe clip.wav --times            # arrival time of every record
gtscribe transcribe clip.wav --paced --stats    # peak memory and CPU time
cargo run --release -p gtscribe-core --example connect_time -- 12
ls -la target/release/libgtscribe.so target/release/gtscribe
```

## Long and interrupted live sessions

```bash
# Five and a half minutes at recording speed: longer than the service lets
# one session last. All thirty repetitions must come back.
for i in $(seq 30); do cat tests/fixtures/public-jfk.pcm; done > long.pcm
gtscribe transcribe long.pcm --paced --times --details --stats > final.json 2> partials.log
grep -o 'for your country' final.json | wc -l      # with --details the readings count too; see the text field
gtscribe transcribe long.pcm --paced --times --no-continue   # the service's own limit: an error at 300 s

# Connections cut, and results that stop while the connections stay open,
# in the middle of a session (through a proxy the tests start themselves):
GTSCRIBE_LIVE=1 cargo test -p gtscribe-core --test live live_session_survives -- --nocapture --test-threads=1
```

The `long-session` workflow does the first part on a GitHub runner, which
reaches the service directly.

## Checking a platform by hand

The `platforms` and `arm` workflows do this on GitHub. Where they cannot
run, the same steps on the machine itself take a few minutes:

```bash
# Windows (PowerShell or Git Bash; Rust with the MSVC toolchain), Linux, macOS
cargo test --workspace                                   # offline
cargo build --release --workspace
GTSCRIBE_LIVE=1 cargo test -p gtscribe-core --test live -- --nocapture --test-threads=1
#   PowerShell: $env:GTSCRIBE_LIVE = "1"; cargo test ...
target/release/gtscribe transcribe tests/fixtures/public-jfk.pcm --paced --text-mode auto
```

The live core tests include the long, cut, muted and no-network sessions.
C, Java and .NET: the commands in `.github/workflows/platforms.yml`, as
they stand. Android: `android/README.md`; with the sample installed,

```bash
adb shell am start -n dev.alltech.gtscribe.sample/.MainActivity --ez selftest true
adb logcat -s gtscribe      # "Self-test PASSED in ... ms" or FAILED
```

checks a phone without speaking, and Start/Stop in the app checks its
microphone.

Short of running there, `scripts/typecheck-targets.sh` at least shows that
everything, tests included, still compiles for every installed Rust target
(Windows, the three Android ones) on a machine with no C compiler for
them; `scripts/ci-local.sh` runs it.

## Punctuation and grammar

```bash
scripts/prepare-text-download.sh downloads && scripts/prepare-text-corpus.sh downloads corpus   # held-out text: corpus/*.test.txt
cargo run --release -p gtscribe-punct --example eval -- tests/fixtures/punctuation-cases.tsv corpus/sgd.test.txt
cargo run --release -p gtscribe-auto --example flicker             # marks changing between partials (--every=20: a twentieth of the transcripts)
cargo run --release -p gtscribe-auto --example live_accuracy -- corpus/gutenberg.test.txt --join 4 --limit 300   # final text of a long dictation against references
cargo test -p gtscribe-grammar                                       # 296 grammar cases
```

Pauses in real speech as a punctuation signal need live sessions with
partials: `gtscribe-tools pause-data` picks utterances that have punctuated
references, `bench --paced --partials` records them, `gtscribe-tools
pause-clips` joins the two and `cargo run --release -p gtscribe-punct
--example pauses` fits and scores (the `pauses` workflow does all four).

Spontaneous speech (since 6 December). Read speech alone cannot settle
how pauses should count, since readers rarely stop in the middle of a
sentence and people talking do. Two sets of real speech with punctuated
transcripts, both from Hugging Face:

- Earnings-22 (`distil-whisper/earnings22`, CC BY 4.0 by its card): earnings calls
  from companies in many countries, prepared remarks and questions. The
  `full` files hold each call's audio, the `chunked` files its segments
  with start and end times and punctuated text (four of the 38 chunked
  files cover 16 calls). Stretches of consecutive segments, with gaps of
  at most 1.5 s between them and 20 to 60 s long, are cut from the call's
  own audio, so the pauses are the speaker's: 836 stretches, 11.2 hours
  (680 from speakers the set calls "Other", 86 British, 70 North
  American). Markup in angle and square brackets is taken out of the
  references; fillers ("uh") stay, and count as deletions where the
  recognizer leaves them out.
- VoxPopuli English test (`facebook/voxpopuli`, CC0 and "other" by its card): European Parliament
  speeches, one segment each (cut at pauses, without the audio around
  it, so not joined into longer recordings): 1,646 segments of eight
  words or more, 4.6 hours, 245 of them holding a sentence end inside.

Both are read with a Parquet reader and `ffmpeg` (MP3 and WAV in the
files) into the usual manifest (`id`, `pcm/id.pcm`, reference, the
speaker's dialect or accent), then go through `bench --paced
--partials`, `pause-levels` and `pause-clips` as above.

## Is the service still the same?

```bash
gtscribe canary tests/fixtures/public-jfk.pcm \
  --expect "and so my fellow Americans ask not what your country can do for you ask what you can do for your country" \
  --known docs/evidence/known-response-fields.txt --evidence out/
```

Exit code 0 means unchanged, 3 that the service answers differently (the
saved exchange in `out/` replays with `gtscribe decode`), 4 a network
problem. `canary.yml` runs this daily.
