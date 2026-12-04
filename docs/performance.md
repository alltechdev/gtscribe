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
| Final result after the end of real-time audio (11 s clip) | about 0.5 s |
| Cancel during a live session | returns in about 0.5 s (the test cancels 0.5 s after the first partial) |

Opening `/up` and `/down` at the same time instead of one after the other
cut the time to first partial by about a quarter.

## Size

| Artifact | Size |
|---|---|
| `libgtscribe.so`, Android arm64-v8a | 1.9 MB |
| `libgtscribe.so`, Android armeabi-v7a | 1.3 MB |
| `libgtscribe.so`, Linux x86-64 | 2.2 MB |
| `libgtscribe_jni.so`, Linux x86-64 | 2.2 MB |
| `gtscribe` command, Linux x86-64 | 2.6 MB |

Most of that is the TLS implementation and the bundled root certificates.

## Budgets (requirements, not yet all measured)

The library must run on low-end phones and old desktops.

| | Budget |
|---|---|
| Native library per ABI | 3 MB |
| Peak memory for a session, excluding the app | 10 MB |
| CPU while streaming | under 2 % of one slow core |
| Threads per session | 4 |
| Default punctuation model | 2 MB, under 20 ms per sentence on an old ARM core |
