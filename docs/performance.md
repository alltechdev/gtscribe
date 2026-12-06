# Speed and footprint

Everything here was measured live against Google from one Linux x86-64
machine that reaches the internet through an HTTP proxy, on 4 December 2026.
A direct connection should be somewhat faster.

## Latency

| Measure | Result |
|---|---|
| First partial after starting a session (40 sessions, same clip) | median 0.41 s, 90th percentile 0.55 s |
| Same, before both connections were opened in parallel | median 0.55 s, 90th percentile 0.62 s |
| First partial across 2,620 different clips | median 0.40 s, 90th percentile 0.53 s |
| Whole 11 s recording sent at full speed | about 2.5 s |
| 66 s recording sent at full speed | 13.5 s |
| 130 s and 199 s recordings sent at full speed | 26 s and 69 s (the service works through audio at about four times speaking speed) |
| Half a second of silence added after the last audio (`trailing_silence`) | about 0.04 s more (median of 204 one-second clips: 0.32 s without, 0.37 s with) |
| Final result after the end of real-time audio (11 s clip) | about 0.5 s |
| Same, 65 different clips in real time, 4 at once | median 0.26 s, 90 % within 0.34 s, longest 0.51 s |
| A partial result behind the audio it covers, real time (1,862 partials of those 65 clips) | median 0.09 s, 90 % within 0.12 s, longest 0.19 s |
| Cancel during a live session | returns in about 0.5 s (the test cancels 0.5 s after the first partial) |

Opening `/up` and `/down` at the same time instead of one after the other
cut the time to first partial by about a quarter.

How far recognition is behind the speaker: every partial result says how
far into the audio it reaches (`Options::audio_micros`), and
`gtscribe bench --paced --partials` records that next to the time it
arrived. The difference is the whole delay a user sees between saying
something and reading it: the 100 ms upload chunk, the network both ways
and the recognizer.

Smaller upload chunks do not make it faster. The same 65 clips in real
time with 100, 50 and 20 ms chunks (`bench --chunk-ms`):

| Chunk | Partials behind the audio (median, 90 %) | Final after the audio (median, 90 %) | Partials | WER |
|---|---|---|---|---|
| 100 ms (default) | 0.09 s, 0.12 s | 0.26 s, 0.34 s | 1,862 | 5.35 % |
| 50 ms | 0.10 s, 0.13 s | 0.27 s, 0.35 s | 1,833 (64 clips) | 5.35 % |
| 20 ms | 0.12 s, 0.14 s | 0.27 s, 0.37 s | 1,862 | 5.35 % |

The service sends the same partial results at the same moments whatever
the chunk size, and the words are the same, so the chunk stays at 100 ms:
a fifth of the writes and TLS records of 20 ms. (In the 50 ms run one clip
failed on the development machine's proxy, a 502 on connecting.)

The half second of silence after the audio is sent at once rather than at
speaking speed. With the silence paced like the audio, the same 65 clips
got their final result a median 0.71 s after the end of the audio; sent at
once, 0.26 s.

Reading a WAV file costs little next to the upload: converting 11 s of
44.1 kHz stereo to 16 kHz mono takes 12 ms on the development machine
(about 900 times faster than the recording plays), 96 kHz six-channel
audio about 40 ms. The filter for each position between two input samples
is computed once and kept (160 of them for 44.1 kHz, one for 48 kHz).

Each audio chunk is framed in one buffer that is reused for the whole
recording, and the connection reuses one buffer for the outgoing HTTP
chunk: per 100 ms of audio the samples are copied twice and nothing is
allocated.

TLS sessions are resumed between recognition sessions: every connection
shares one TLS configuration and its session cache, so after the first
session a connection skips certificate verification. With TLS 1.3 this
saves CPU (most noticeable on low-end phones), not a network round trip.
Verified offline for TLS 1.2 and 1.3 (`later_sessions_resume_the_tls_session`;
the first session's two connections start together, so both are full
handshakes). Live, from a Windows runner Google resumed all 10 connections
after the first session, from an Android emulator 5 of 10
(`live_tls_resumption_between_sessions`; recorded per session in `Capture`
as `down_tls_resumed`, `up_tls_resumed`).

Pre-connect takes connection set-up out of the session altogether:
`preconnect` (`gts_preconnect` in C, `Gtscribe.preconnect` in Java) opens
the next session's two connections (TCP, proxy tunnel, TLS handshake)
ahead of time, for example when the microphone button is pressed or the
screen that has it is shown. The next session to the same endpoint through
the same proxy takes them if they are still open and were opened less than
20 s ago; otherwise it connects as usual, so a pre-connect that came too
early costs nothing but the connections. `Capture` records whether a
session used them (`down_preconnected`, `up_preconnected`). The time saved
is reported live by `live_preconnect`: on a direct connection from a
GitHub runner opening the pair took 17–20 ms (Windows) and 36–49 ms (an
Android emulator), and every session used it. That is the time saved; it
grows with the network round-trip time (mobile networks, proxies).

Connection set-up on its own, through the proxy of the development machine
(`cargo run --release -p gtscribe-core --example connect_time -- 12`, two
runs): opening the pair took 0.17 and 0.20 s with full handshakes and a
median 0.19 s (0.07 to 0.25 s) in the 22 rounds that resumed the TLS
session. Through a proxy the time is the round trips, which resumption
does not shorten.

## Size

Built for size (`opt-level = "s"`, link-time optimization, symbols
stripped). With the usual speed setting the Linux library was 3.2 MB and
used the same 10 ms of CPU, so there is nothing to gain from it here.

| Artifact | Size |
|---|---|
| `libgtscribe_jni.so`, Android arm64-v8a | 2.6 MB |
| `libgtscribe_jni.so`, Android armeabi-v7a | 2.0 MB |
| `libgtscribe.so` (C library), Linux x86-64 | 2.7 MB |
| `libgtscribe_jni.so`, Linux x86-64 | 2.8 MB |
| `gtscribe` command, Linux x86-64 | 3.0 MB |
| `libgtscribe.so` and `libgtscribe_jni.so`, Linux ARM64 | 2.6 MB |
| `gtscribe` command, Linux ARM64 | 2.8 MB |
| `gtscribe-server` (relay), Linux x86-64 | 2.8 MB |

With the recurrent punctuation model built in (5 December, 0.61 MB where
the linear one had 0.79 MB) and the longer word list for capitals, the
x86-64 library is 2.83 MB and the command 3.09 MB, 0.07 MB less each than
in the table; the other rows are from before both.

About 0.9 MB of each is the built-in punctuation model (0.6 MB) and the word
lists for capitals (0.3 MB); the C library can be built without them
(`--no-default-features`). Most of the rest is the TLS implementation and
the bundled root certificates.

## Memory and CPU

Measured with `gtscribe transcribe --stats` (Linux x86-64, whole process
including the command-line program itself):

| Session | Peak memory | CPU time | Threads |
|---|---|---|---|
| 11 s clip at full speed (2.3 s) | 5.3 MB | 10 ms | 3 |
| 11 s clip in real time | 4.8 MB | 30 ms (0.3 % of one core) | 3 |
| 11 s clip at full speed, with punctuation and grammar | 7.0 MB | 10 ms | 3 |
| The same with the recurrent punctuation model (the rows above and below are from before it) | 6.7 MB | 30 ms | 3 |
| 11 s clip in real time with the recurrent model punctuating every partial result | 6.5 MB | 60 ms (0.5 % of one core) | 3 |
| 330 s live session with the recurrent model punctuating each of 698 partial results (`--text-mode auto`; two upstream sessions, all 660 words) | 7.1 MB | 3.07 s (0.9 % of one core) | 3 |
| 20 minute live session with the recurrent model punctuating each of 2,548 partial results (before the beginning of speech without sentence ends was settled; five upstream sessions, 2,420 words) | 9.0 MB | 16.1 s (1.3 % of one core) | 3 |
| 330 s live session (continues once in a new upstream session; keeps the audio not yet recognized) | 5.7 MB | 1.76 s (0.5 % of one core) | 3 |
| 20 minute live session with punctuation of every partial result (2,420 words, five upstream sessions) | 9.2 MB | 15.8 s (1.3 % of one core) | 3 |

The same on ARM64 Linux (GitHub `ubuntu-24.04-arm`, Neoverse N2, run
47442226527):

| Session | Peak memory | CPU time | Threads |
|---|---|---|---|
| 11 s clip at full speed (2.0 s) | 4.3 MB | under 10 ms | 3 |
| 11 s clip in real time | 4.1 MB | 20 ms (0.2 % of one core) | 3 |
| 11 s clip at full speed, with punctuation and grammar | 6.0 MB | under 10 ms | 3 |

Punctuation there took 2.3 microseconds per word with the linear model,
the same as on x86-64. The recurrent model that is built in now takes 35
on x86-64 (a 20-word sentence: under a millisecond) and has not been
timed on ARM.

## Budgets

The library must run on low-end phones and old desktops. Measured values
above are within every budget on x86-64 and on a server-class ARM64 core;
a low-end ARM phone is still to be measured.

| | Budget |
|---|---|
| Native library per ABI | 3 MB |
| Peak memory for a session, excluding the app | 10 MB |
| CPU while streaming | under 2 % of one slow core |
| Threads per session | 4 |
| Default punctuation model | 2 MB, under 20 ms per sentence on an old ARM core |

A live session that goes on in a new upstream session (near the service's
five-minute limit, or after a lost or stalled one) has both for a moment:
the old one's threads end when its last result is in, or at its read
timeout if it never comes. The thread budget is for the time between.

Memory grows slowly with the length of a dictation: with punctuation of
every partial result, 7.4 MB after one minute and 9.2 MB after twenty.
Longer than that has not been measured; the 10 MB budget is met for the
lengths that were.
