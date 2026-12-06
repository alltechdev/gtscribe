# Recognition accuracy

Recognition is done by Google's servers; these numbers measure it. The one
thing the client turned out to control is silence after the last word (see
Speech Commands below). They are word error rates (WER) after
normalizing case, punctuation and number formatting on both sides.

Reproduce with `gtscribe bench` and `gtscribe score`
(`scripts/prepare-librispeech.sh` converts the audio).

## LibriSpeech test-clean (read audiobooks)

Full set: 2,620 clips, 40 speakers, 5.4 hours, sent at full speed,
4 December 2026. Every clip returned a result (0 failures).
Raw results: [evidence/librispeech-test-clean.jsonl](evidence/librispeech-test-clean.jsonl).

| Group | Clips | Words | WER | Exactly right |
|---|---|---|---|---|
| under 5 s | 1,089 | 10,117 | 7.98 % | 57.6 % |
| 5–15 s | 1,292 | 30,521 | 6.16 % | 36.1 % |
| over 15 s | 239 | 11,938 | 5.56 % | 20.1 % |
| **all** | **2,620** | **52,576** | **6.37 %** | **43.6 %** |

By speaker: best 2.1 %, median 6.2 %, worst 11.0 %.

A second full run later the same day, with the half second of silence the
client now sends after the audio, scored 6.29 % (again 0 failures).

What the differences are:

- Short function words heard as another (`in`/`and`, `a`/`the`, `an`/`and`).
- Homophones and contractions that are arguably correct (`its`/`it's`,
  `am`/`I'm`, `round`/`around`, `were`/`where`).
- Nineteenth-century vocabulary and proper names in the books
  (`counselled`, `Dedalus`, `woodbegirt`).

The corpus is literary prose read aloud, which is harder for a
voice-search recognizer than dictation or commands, so this is a
conservative baseline rather than a best case.

## LibriSpeech test-other (harder recordings)

The speakers and recordings the corpus authors found harder: 2,582 clips,
4.7 hours, sent at full speed, 4 December 2026. One session failed (the
development machine's proxy refused a connection). Raw results:
[evidence/librispeech-test-other.jsonl](evidence/librispeech-test-other.jsonl).

| Group | Clips | Words | WER | Exactly right |
|---|---|---|---|---|
| under 5 s | 1,233 | 11,097 | 17.17 % | 36.9 % |
| 5–15 s | 1,187 | 27,239 | 13.66 % | 15.3 % |
| over 15 s | 161 | 8,128 | 13.95 % | 3.7 % |
| **all** | **2,581** | **46,464** | **14.55 %** | **24.9 %** |

## FLEURS en_us test (read Wikipedia sentences)

647 clips, 1.8 hours, sent at full speed, 4 December 2026; 0 failures.
Raw results: [evidence/fleurs-en_us-test.jsonl](evidence/fleurs-en_us-test.jsonl);
`scripts/prepare-fleurs.sh` converts the audio.

| Group | Clips | Words | WER | Exactly right |
|---|---|---|---|---|
| female speakers | 412 | 9,422 | 9.34 % | 24.0 % |
| male speakers | 235 | 5,262 | 10.76 % | 23.8 % |
| **all** | **647** | **14,684** | **9.85 %** | **24.0 %** |

The sentences are long and full of names, numbers and foreign words
("mosasaurus", "chhappan bhog"), which is where most of the errors are.

## EdAcc test (conversation, many accents)

1,381 segments of two people talking, 2.2 hours, sent at full speed with 6
sessions at once, 4 December 2026. Raw results:
[evidence/edacc-test.jsonl](evidence/edacc-test.jsonl);
`scripts/prepare-edacc.sh` fetches the audio. 8 segments failed; all were
long (50 s to 6 min) and hit a client limit that has since been fixed (see
[reliability.md](reliability.md)).

| Accent (as labelled) | Clips | Words | WER |
|---|---|---|---|
| Chinese | 16 | 702 | 15.5 % |
| French | 29 | 328 | 17.7 % |
| Bulgarian | 4 | 105 | 21.9 % |
| Latin American | 22 | 690 | 23.3 % |
| Don't know | 23 | 540 | 23.7 % |
| Indian English | 268 | 3,613 | 24.8 % |
| Eastern European | 18 | 278 | 28.1 % |
| Ghanaian English | 2 | 16 | 31.3 % |
| Lithuanian | 140 | 2,210 | 34.2 % |
| Spanish | 140 | 1,555 | 34.6 % |
| Kenyan English | 251 | 3,845 | 36.7 % |
| Mainstream US English | 85 | 1,080 | 37.2 % |
| Catalan | 35 | 637 | 37.5 % |
| Scottish English | 47 | 672 | 38.2 % |
| Romanian | 28 | 489 | 40.5 % |
| Nigerian English | 265 | 4,791 | 41.2 % |
| **all** | **1,373** | **21,551** | **33.6 %** |

Two thirds of the errors are words left out (4,919 of 7,234), not words
heard wrong (2,019). The commonest are `i`, `yeah`, `the`, `you`, `and`,
`it`, `so`, `that`, `like`: the recognizer cleans up repeated words, false
starts and listener noises that the reference transcripts write down. So
this number says more about how conversation is transcribed than about
accents: US English speakers score no better than the others here. A group
with few clips is one or two speakers.

### The speaker's own English locale

The table above sent everything as `en_US`. The service also has English
models of its own for other countries (docs/languages.md). The same
segments again, 6 December 2026, under the US locale and under the
speaker's own ([raw results](evidence/accent-locales/)):

| Speakers | Segments | Words | `en_US` | Their own locale |
|---|---|---|---|---|
| Scottish English | 47 | 672 | 35.4 % | 33.0 % (`en_GB`) |
| Mainstream US English | 85 | 1,080 | 35.5 % | 33.7 % (`en_GB`) |
| Indian English | 148 | 2,159 | 22.6 % | **68.2 %** (`en_IN`) |

`en_GB` hears more words right (Scottish: 58 words heard wrong instead of
84; "no one play Scrabble with me anymore" where `en_US` wrote "no one
place grab it"), for US speakers in conversation as well, by about two
points, which is near the variation between runs. `en_IN` is a trap: it
returns nothing at all for half the segments of Indian speakers (74 of
150, against 24 under `en_US`), and on the test recording it writes "and
so my cell America as not what you are country can do for you". Use
`en_US` (or `en_GB`) for Indian English speakers, not `en_IN`.

## Speech Commands (single words)

One-second recordings of one word, by thousands of people on their own
devices: 1,022 clips of ten words, sent at full speed, 4 December 2026; 0
failures. Raw results:
[evidence/speech-commands.jsonl](evidence/speech-commands.jsonl) and
[evidence/speech-commands-no-trailing-silence.jsonl](evidence/speech-commands-no-trailing-silence.jsonl);
`scripts/prepare-speech-commands.sh` converts the audio.

| Word | Clips | Recognized, audio as it is | Recognized, with 0.5 s of silence after it |
|---|---|---|---|
| yes | 105 | 90.5 % | 97.1 % |
| no | 102 | 71.6 % | 91.2 % |
| right | 99 | 50.5 % | 85.9 % |
| left | 103 | 55.3 % | 81.6 % |
| stop | 103 | 49.5 % | 80.6 % |
| down | 102 | 25.5 % | 61.8 % |
| on | 99 | 13.1 % | 47.5 % |
| go | 101 | 16.8 % | 45.5 % |
| off | 101 | 14.9 % | 33.7 % |
| up | 107 | 9.3 % | 25.2 % |
| **all** | **1,022** | **39.8 %** | **65.0 %** |

Almost every miss is an empty result, not a wrong word (9 wrong words in
1,022). This is a voice-search recognizer: a bare "up" or "off" with no
context is often not accepted as speech at all. For a fixed set of
commands, expect to need a phrase ("turn it off") rather than one word.

The 102 background-noise clips of the same set (no speech) all came back
empty, with and without the added silence
([evidence/speech-commands-no-speech.jsonl](evidence/speech-commands-no-speech.jsonl)).

### Silence around the audio

The recognizer drops a short utterance when the audio stops right after the
last word. Measured on every fifth clip (204):

| Audio sent | Recognized | Median time to result |
|---|---|---|
| as it is | 39.2 % | 0.32 s |
| 0.5 s of silence before | 40.2 % | |
| 0.3 s of silence after | 65.2 % | 0.37 s |
| 0.5 s of silence after | 67.2 % | 0.37 s |
| 1 s of silence after | 67.2 % | 0.37 s |
| 2 s of silence after | 67.2 % | 0.41 s |
| 3 s of silence after | 67.2 % | 0.62 s |
| 0.5 s before and 1 s after | 68.1 % | |

Raw results:
[evidence/speech-commands-padding.jsonl](evidence/speech-commands-padding.jsonl).
So the client now sends 0.5 s of silence after the last audio by default
(`trailing_silence`). On sentences it changes nothing: the 200-clip
LibriSpeech subset below scored 6.54 % without it and 6.45 % with it.

## Volume

Every 13th LibriSpeech test-clean clip (200 clips, all 40 speakers) at
other levels, made with `scripts/make-variants.sh` (raw results:
[evidence/librispeech-volume.jsonl](evidence/librispeech-volume.jsonl),
[evidence/librispeech-quiet-amplified.jsonl](evidence/librispeech-quiet-amplified.jsonl)):

| Level | WER | Exactly right |
|---|---|---|
| +10 dB | 6.71 % | 41.5 % |
| as recorded | 6.54 % | 41.2 % |
| −10 dB | 6.74 % | 41.0 % |
| −20 dB | 6.79 % | 42.0 % |
| −30 dB | 6.91 % | 41.0 % |
| −40 dB | 6.81 % | 43.5 % |
| −50 dB | 9.34 % | 29.6 % |

Level does not matter until the recording is 50 dB down. Amplifying those
same quiet files by 44 dB before sending brings them back to 7.16 %, so
what the recognizer lacks there is level, not the lost bits. The client
does not do this by itself: a live stream would need the gain chosen
before the speech is heard, and from −40 dB up there is nothing to gain. An
application that knows its microphone is very quiet should amplify before
writing.

## Noise, speed, codecs, echo

The same 200 clips under 24 more conditions, made with
`scripts/make-variants.sh` (ffmpeg); 4,800 sessions, one failed. Raw
results: [evidence/librispeech-conditions.jsonl](evidence/librispeech-conditions.jsonl).
Unchanged, these clips score 6.5 %.

| Condition | WER | Exactly right |
|---|---|---|
| 3 s of silence before and after | 6.4 % | 43.0 % |
| 8-bit samples | 6.8 % | 42.5 % |
| Light echo (30 and 70 ms) | 6.9 % | 40.0 % |
| Heavy echo (60 to 320 ms) | 44.3 % | 6.5 % |
| Telephone band, 8 kHz | 7.1 % | 39.0 % |
| GSM codec | 8.9 % | 33.5 % |
| MP3 32 kbit/s | 7.2 % | 39.5 % |
| MP3 16 kbit/s | 8.3 % | 35.0 % |
| Opus 12 kbit/s | 7.3 % | 40.5 % |
| Opus 6 kbit/s | 10.3 % | 27.6 % |
| +20 dB (clipping) | 7.8 % | 35.5 % |
| White noise, 20 dB below the speech | 7.0 % | 40.0 % |
| White noise, 10 dB below | 10.2 % | 28.0 % |
| White noise, 5 dB below | 15.7 % | 20.5 % |
| White noise, as loud as the speech | 27.1 % | 7.0 % |
| Pink noise, 20 dB below | 7.0 % | 40.5 % |
| Pink noise, 10 dB below | 8.7 % | 34.5 % |
| Pink noise, 5 dB below | 12.4 % | 24.0 % |
| Pink noise, as loud as the speech | 22.5 % | 11.0 % |
| Second talker, 10 dB below | 19.6 % | 20.0 % |
| Second talker, as loud | 84.0 % | 1.5 % |
| Speed × 0.8 | 7.3 % | 41.5 % |
| Speed × 1.25 | 8.4 % | 36.0 % |
| Speed × 1.5 | 14.2 % | 19.5 % |
| Speed × 2 | 66.5 % | 3.0 % |

What holds up: telephone band, MP3 at 32 kbit/s, Opus at 12 kbit/s, light
echo, 8-bit audio, long silences, and noise 20 dB below the speech all stay
within about one point of the clean score; GSM, MP3 at 16 kbit/s and Opus
at 6 kbit/s cost two to four points. What does not: a second voice (even a
quieter one costs 13 points; an equally loud one leaves almost nothing),
noise within 5 dB of the speech, a reverberant room, and speech sped up by
half or more. At twice the speed and with a second talker most of the
error is words left out, not words heard wrong.

## Does the confidence mean anything?

Yes. The service returns a confidence with every result
(`Transcript::confidence()`, `confidence` in the CLI and relay records).
LibriSpeech test-clean again, 2,620 clips, grouped by it
(`gtscribe bench --segments`, `gtscribe score --by confidence`; raw results
without the other readings:
[evidence/librispeech-test-clean-segments.jsonl](evidence/librispeech-test-clean-segments.jsonl)):

| Confidence | Clips | Words | WER | Exactly right |
|---|---|---|---|---|
| 0.97 and up | 478 | 7,282 | 1.9 % | 83.1 % |
| 0.95 to 0.97 | 1,512 | 37,017 | 5.8 % | 40.2 % |
| 0.92 to 0.95 | 506 | 7,330 | 11.3 % | 25.5 % |
| 0.88 to 0.92 | 98 | 820 | 19.2 % | 23.5 % |
| below 0.88 | 26 | 127 | 32.3 % | 7.7 % |

A result under about 0.92 has an error in every fifth to third word; an
application can ask the speaker to repeat, or show the other readings
(`Transcript::segments`), instead of accepting it silently. The values sit
in a narrow band (nearly everything is between 0.85 and 0.99), so compare
against thresholds like these rather than reading it as a probability.

## Real time, chunk size, other sample rates

The same 65 LibriSpeech test-clean clips (1,347 words), each condition a
separate live run on 4 December 2026:

| How the audio was sent | WER |
|---|---|
| 16 kHz, as fast as the connection takes it | 5.35 % |
| The same, at the end of the day after all changes | 5.35 % |
| At speaking speed, 100 ms chunks | 5.35 % |
| At speaking speed, 50 ms chunks (64 clips) | 5.35 % |
| At speaking speed, 20 ms chunks | 5.35 % |
| As 44.1 kHz stereo WAV files, converted by `gtscribe_core::Audio` | 5.49 % (74 word errors instead of 72) |

Sending in real time or faster, and in smaller or larger pieces, gives the
same words. Audio that has been to 44.1 kHz and back differs in two words
of 1,347.

In the browser the rate conversion matters more, because a microphone
delivers sound above the 8 kHz that 16 kHz audio can carry: see "Words
misheard in the browser" in [reliability.md](reliability.md).

Other languages, including those written without spaces, are in
[languages.md](languages.md).

## Numbers and names

The 647 FLEURS en_us sentences, split by what the reference contains (a
digit or number word; a capitalized word after the first), from the same
stored results (`gtscribe-tools tag-references manifest.tsv`, then
`score --by tag`):

| Sentence has | Clips | Words | WER | Exactly right |
|---|---|---|---|---|
| Neither | 179 | 3,566 | 8.2 % | 30.2 % |
| Numbers | 69 | 1,605 | 9.4 % | 21.7 % |
| Names | 238 | 5,488 | 9.9 % | 27.3 % |
| Both | 161 | 4,025 | 11.4 % | 13.0 % |

Names and numbers each cost one to two points; a plain sentence is not
free of errors either, so they are not where most errors come from.

## Wide-band recordings through the rate conversion

357 EdAcc conversation segments (6,466 words, 40 minutes) at their original
32 kHz, brought to 16 kHz in three ways and recognized the same hour:

| Conversion to 16 kHz | WER |
|---|---|
| `gtscribe_core::Audio` (the WAV file given as it is) | 30.0 % (1,937 word errors) |
| ffmpeg | 29.7 % (1,918) |
| Every second sample, no filter | 30.0 % (1,941) |

The three are within a third of a point of each other (23 words of
6,466; two full runs of LibriSpeech test-clean differed by 0.12 points).
So the conversion is about as good as ffmpeg's, and for ordinary speech
the filter makes no measurable difference: a voice has little energy
above 8 kHz to fold down. It matters when there is strong sound up there (hiss,
whistling electronics), which is what the browser test with an added
9 to 15 kHz sound shows ([reliability.md](reliability.md)).
Results: `docs/evidence/edacc-32k-*.jsonl`.
