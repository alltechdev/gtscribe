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
| Cancel during a live session | returns in about 0.5 s (the test cancels 0.5 s after the first partial) |

Opening `/up` and `/down` at the same time instead of one after the other
cut the time to first partial by about a quarter.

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

## Size

| Artifact | Size |
|---|---|
| `libgtscribe.so`, Android arm64-v8a | 1.9 MB |
| `libgtscribe.so`, Android armeabi-v7a | 1.3 MB |
| `libgtscribe.so`, Linux x86-64 | 2.2 MB |
| `libgtscribe_jni.so`, Linux x86-64 | 2.2 MB |
| `gtscribe` command, Linux x86-64 | 2.6 MB |

Most of that is the TLS implementation and the bundled root certificates.

## Memory and CPU

Measured with `gtscribe transcribe --stats` (Linux x86-64, whole process
including the command-line program itself):

| Session | Peak memory | CPU time | Threads |
|---|---|---|---|
| 11 s clip at full speed (2.4 s) | 4.8 MB | 10 ms | 3 |
| 11 s clip in real time | 4.8 MB | 30 ms (0.3 % of one core) | 3 |

## Budgets

The library must run on low-end phones and old desktops. Measured values
above are within every budget on x86-64; ARM devices still to be measured.

| | Budget |
|---|---|
| Native library per ABI | 3 MB |
| Peak memory for a session, excluding the app | 10 MB |
| CPU while streaming | under 2 % of one slow core |
| Threads per session | 4 |
| Default punctuation model | 2 MB, under 20 ms per sentence on an old ARM core |
