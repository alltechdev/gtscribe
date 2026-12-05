# When the service changes

gtscribe talks to an undocumented Google endpoint. This is how a change is
noticed, diagnosed and fixed. The history so far is in
[api-history.md](api-history.md): no breaking change in ten years.

## Noticing

`gtscribe canary` transcribes a known recording live and prints one record:

```bash
gtscribe canary tests/fixtures/public-jfk.pcm \
  --expect "and so my fellow Americans ask not what your country can do for you ask what you can do for your country" \
  --known docs/evidence/known-response-fields.txt --evidence out/
```

Exit 0 healthy, 3 the service appears to have changed, 4 network problem.
The `canary` workflow runs it daily and keeps one issue open while it fails.
To see that work without a real failure, push `.github/run-canary` with
a first line starting with `drill`: the canary then expects a text the
service never returns, and the issue it opens says it is a drill. The
next ordinary run closes it.
Where the workflow cannot run, `scripts/canary.sh` is the same check for a
scheduler of your own (its exit code says whether the service changed; a
cron line is in the script).
Applications can do the same with `Error::drift_class()` on real sessions.

## What each class means

| Class | What happened | First thing to check |
|---|---|---|
| `http-status` | A request was answered with something other than 200 | 404/410: the path moved or was removed. 400: a request field is no longer accepted. 401/403: credentials are now required. 429: rate limiting |
| `rejected-status` | The server completed with status 2 or 3 | The configuration message: client metadata, locale, settings integers |
| `framing` | Length prefixes or the HTTP layer no longer parse | Whether responses are now compressed or framed differently (`down-response.bin`) |
| `protobuf` | A frame is no longer valid protobuf, or text is not UTF-8 | Same file; compare with `tests/fixtures/public-jfk-response.bin` |
| `no-completion` | The stream ended without a completion status | Whether the completion field moved; whether the end marker is still understood |
| `wrong-transcript` | It completed, but the text is empty or different | Whether the transcript moved to other fields (see `new_fields`), or audio settings changed meaning |
| `network` | Could not connect, TLS failed, or timed out | Not a change in the service |

`new_fields` lists response fields that were never seen before. On their own
they are harmless (the decoder skips what it does not know), but they are
the earliest sign of a change in progress.

## Diagnosing

The evidence directory holds the exact request and both raw responses:

```bash
gtscribe decode out/down-response.bin     # replay the response offline
```

Compare `up-request.bin` with a fresh `gtscribe build-request` to rule out a
client regression, and the responses with the saved fixture.

## Fixing

1. If field values changed, obtain a current Google app or Voice Access
   release and read the new values. Try them as a request profile first:
   the same `key = value` text works as `gtscribe --profile FILE`, as
   `gts_options.profile` in C and as the `profile` argument in Java, so
   applications can ship the fix as data. Keys: `locale`, `client`, `os`,
   `device`, `model`, `application`, `settings` (such as `3:5 5:1 7:0`),
   `up_path`, `down_path`, `trailing_silence` (seconds of silence sent
   after the last audio); keys not given keep the built-in values
   (`wire::Profile::default()` in `crates/gtscribe-core/src/wire.rs`).
   To ship a fix before knowing it is needed everywhere, add it as a
   fallback: after a line holding only `---`, the next profile is tried
   (with the audio replayed) when the service rejects the one before with
   HTTP 4xx, a rejected status, or a response that no longer parses, and
   only if no partial result has reached the app yet. Server errors (5xx)
   and network failures never switch profiles. A result obtained through a
   fallback says so (`Transcript::profile`, `"profile": n` in the CLI's
   final line): treat that as a drift signal and promote the fallback.
2. Save the new live response as a fixture and add a decoding test.
3. Add the new field kinds to `docs/evidence/known-response-fields.txt`.
4. Record the change, with its date, in `docs/api-history.md`.
