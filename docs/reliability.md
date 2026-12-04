# Reliability

What goes wrong in practice, found by running thousands of live sessions,
and what the library does about each. Counts are from 4 December 2026, from
one machine behind an HTTP proxy.

## Session dropped at startup

About 1 in 15 sessions that upload a whole file at full speed (24 of 366
with retry off) had `/up` closed by the far side within half a second,
before any response. Sessions sent back to back one at a time were not
affected (0 of 30), so it grows with concurrency.

**Handling:** nothing has been delivered at that point, so the client opens
a fresh session with a new pair and sends the audio again. With this on (the
default, `retries: 2`), 2,620 of 2,620 clips completed.

## No connection at all

A name lookup that fails, a refused connection, an unreachable network or
a connect timeout, as happens while a phone changes networks (and was seen
on an Android emulator whose network was not up yet).

**Handling:** nothing has been sent, so the session is started again after
a pause of 0.5 s, then 1 s (within `retries` and the deadline); the cause
is recorded in `Capture::retried_after` as `cannot connect to ...`.

## Real-time session that never starts

With the machine heavily loaded, 2 of 175 real-time sessions sent 21–25 s of
audio, received no partial at all, and ended with HTTP 500 on `/up`.

**Handling:**

- If `/down` has not answered within `down_ready_timeout` (5 s) of audio
  starting, or its connection is dropped, the session is restarted at once
  and the audio so far is replayed, so only a moment is lost.
- If the server answers 5xx at the end and nothing was delivered, the kept
  audio (up to 60 s) is replayed on a fresh session.

## What is never retried

- Anything after a partial result has reached the application: replaying
  could deliver the same words twice. The error is returned instead, and the
  application still has the last partial.
- HTTP 4xx, TLS and proxy errors, bad audio, cancellation, deadline. (An
  HTTP 4xx or a response that no longer parses does switch to the next
  fallback profile, if the application gave any; see
  [api-drift.md](api-drift.md).)
- More than `retries` times.

## Session that stalls after delivering partials

Seen once in 175 real-time sessions under load: partials arrived, then no
final result within the read timeout (18 s).

**Handling:** it stays an error. Replaying could deliver words twice, and
the last partial is never passed off as the final text. The application
already holds that partial (it was delivered through the callback) and
should keep it on screen marked as unconfirmed: the sample app and the
relay test page do, and the relay's error record carries it as
`"partial"` (tested offline with a fake service that stalls after one
partial).

## Cancel or deadline while a system call holds the session

A cancel or the deadline closes the session's sockets, which ends any read
or write blocked on them. On Windows a socket call was once seen not to
end (a cancel during `finish` returned after 4.5 s).

**Handling:** `StreamingSession::finish` (and `write` while the queue is
full) waits at most 0.5 s for the session thread after a cancel or the
deadline, then returns the cancel or timeout error without it; the thread
ends by itself later and delivers nothing more. Tested offline with a
session thread held in a slow callback.

## Knobs

| Option | Default | Meaning |
|---|---|---|
| `retries` | 2 | Fresh sessions allowed when nothing was delivered; 0 disables |
| `down_ready_timeout` | 5 s | How long `/down` may stay silent once audio flows |
| `timeout` | none | Deadline for the whole session |
| `fallback_profiles` | none | Request profiles tried in order when the service rejects the one before |
| `read_timeout` | 18 s | Longest silence on a connection |

`Capture::attempts` counts the sessions started for one recognition and
`Capture::retried_after` says why each earlier one was given up (failure
class and message). `gtscribe bench` writes both into every result line
(`attempts`, `retried_after`, and `class` for a failure), and
`scripts/bench-summary.sh results.jsonl` counts failures by class, retries
by cause and the time to first partial. `Capture::audio_started` is when
the first audio frame was sent (bench: `audio_start_s`), and
`bench --partials` adds every partial result with its arrival time
(`partial_times`), which lines partials up with the audio.

Every failure carries a class (`Error::drift_class`) that separates network
trouble from a change in the service; see [api-drift.md](api-drift.md).
