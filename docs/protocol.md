# Byte-level protocol specification

How gtscribe talks to the speech service, byte by byte. The protocol is
taken from the speech client of an Android app,
`com.kyocera.mediumkey.stt.GoogleS3` (called **the reference client**
below), and checked against the live service in December 2026. Google has
published no schema and gives no stability guarantee. Field names below
describe the roles the fields are seen to play; the numeric tags, wire
types, values, order and nesting are the reference client's. Do not read
further meanings or supported settings into these values.

## HTTP setup and sequencing

Use TLS with normal hostname/certificate verification, host `www.google.com`,
port 443. Do not follow redirects automatically. The client uses two
HTTP/1.1 connections, opened in parallel.

```http
POST /m/voice-search/down?pair=<pair> HTTP/1.1
Host: www.google.com
Content-Type: application/octet-stream
Cache-Control: no-cache, no-store
Content-Length: 0

```

After transmitting that empty request, concurrently send:

```http
POST /m/voice-search/up?pair=<same-pair> HTTP/1.1
Host: www.google.com
Content-Type: application/octet-stream
Cache-Control: no-cache, no-store
Transfer-Encoding: chunked

<HTTP chunks containing the binary upload body>
```

Generate `pair` as a fresh UUID v4 with hyphens removed: 32 lowercase hexadecimal
characters. It links the two requests. A separate dashed UUID is placed in the
configuration message. Reuse neither ID between recognition sessions.

The original code's explicit headers are the ones shown; its HTTP library can
add runtime defaults. It sets an 8-second connection timeout, an 18-second read
timeout, waits up to 10 seconds for the download request to be sent, and waits up
to 22 seconds for download completion **after** an empty upload response. These
are client choices, not provider duration limits.

The original Java upload sets HTTP chunk size 1,024 and flushes after each audio
frame. This client sends one HTTP chunk per application frame instead. Both use
the same application framing, and live tests succeed. HTTP
chunk boundaries do not define protobuf frame boundaries. HTTP libraries must
remove HTTP chunk encoding before passing response bytes to the S3 decoder.

## Binary upload body

```text
10-byte preamble
4-byte header length, big-endian
header protobuf bytes
repeat:
    4-byte audio-message length, big-endian
    audio-message protobuf bytes
4-byte end-message length, big-endian
end-message protobuf bytes
```

The preamble is **exactly**:

```text
00 00 c5 48 23 2a f5 c8 05 ff
```

It is sent once, before the first length prefix. It is not itself a framed
message. Upload contains no JSON, multipart boundaries, WAV headers, or base64.

Every length prefix is a four-byte **big-endian** integer, counting only the
following protobuf payload. PCM samples are **little-endian**. Protobuf varints
use their ordinary seven-bits-per-byte encoding. The sample rate is an IEEE-754
float32, little-endian, stored under protobuf wire type 5.

Define these byte constructors:

```text
V(n)       = unsigned protobuf varint(n)
I(tag, n)  = V(tag << 3) || V(n)                       # wire type 0
B(tag, x)  = V((tag << 3) | 2) || V(byte_length(x)) || x # wire type 2
F(x)       = uint32_big_endian(byte_length(x)) || x
S(s)       = UTF-8 bytes of s
||         = byte concatenation, without padding
```

### Configuration message

Send the fields in this order to reproduce the inspected implementation:

| Top-level tag | Wire type | Exact content |
| --- | --- | --- |
| 1 | 2 | UTF-8 `recognizer` |
| 2 | 0 | `1` |
| 293100 | 2 | Audio configuration below |
| 294000 | 2 | Client metadata below |
| 293000 | 2 | Locale configuration below |
| 294500 | 2 | Opaque recognition settings below |
| 27423252 | 2 | `B(1, S(dashed UUID v4))` |
| 77499489 | 2 | `I(1, 0)` |

Audio configuration, within field **293100**:

| Nested tag | Wire type | Value |
| --- | --- | --- |
| 2 | 5 | float32 `16000.0`; tag byte `15`, value bytes `00 00 7a 46` |
| 3 | 0 | `0` |
| 4 | 0 | `1` |

Do not reinterpret the two integer fields as documented codec/channel enums.
The implementation actually sends 16 kHz mono signed 16-bit little-endian PCM.

Client metadata, within field **294000**:

| Nested tag | Wire type | Exact UTF-8 value |
| --- | --- | --- |
| 1 | 2 | Empty string, explicitly encoded as `0a 00` |
| 2 | 2 | `voice-access` |
| 8 | 2 | `Android` |
| 9 | 2 | `E4810 dictation test` |
| 11 | 2 | `E4810` |
| 16 | 2 | `com.google.android.apps.accessibility.voiceaccess` |

These are the reference client's values. They are not account credentials
and do not require Voice Access to be installed. Other values have not been
tested.

Locale configuration, within field **293000**:

```text
B(2, B(1, S("en_US")) || I(2, 2))
```

The tested language is English. Other locale values and mixed-language accuracy
are unverified. Unicode support in the binary decoder does not establish ASR
support for that language.

Recognition settings, within field **294500**:

```text
I(3, 5) || I(5, 1) || I(7, 0) || I(13, 0) || I(20, 1) || I(21, 1)
```

The reference client sends these numbers. Their meanings are not
documented, and this page does not guess names for them such as
“automatic punctuation” or “grammar correction.”

With the exact strings above and a 36-character dashed UUID, the header has
**225 bytes**, so its frame prefix is `00 00 00 e1`. The implementation is
`header()` in `crates/gtscribe-core/src/wire.rs`.

### Audio messages

For every nonempty PCM chunk:

```text
F(I(2, 1) || B(293101, B(1, pcm_bytes)))
```

Read up to 3,200 PCM bytes at a time, equivalent to 1,600 samples or 100 ms. The
last chunk may be shorter. Never split a two-byte sample. A full 3,200-byte audio
chunk produces a 3,211-byte protobuf payload and a **3,215-byte frame**, including
the length prefix.

For PCM bytes `00 80 ff 7f` (two samples: -32768 and +32767), the complete
audio frame is:

```text
00 00 00 0d 10 01 ea 8e 8f 01 06 0a 04 00 80 ff 7f
```

The reference client's continuous stream has no cap on the total bytes or
frames uploaded. (An older streaming client of the same app stopped at
960,000 PCM bytes, 30 seconds, and a separate helper of it that takes
floating-point samples checks for 30 seconds of input; neither applies to
the continuous stream.)

### End of audio

At normal PCM EOF, send:

```text
F(I(2, 1) || I(3, 1))
```

Exact complete frame:

```text
00 00 00 04 10 01 18 01
```

Then finish the HTTP upload body. For HTTP chunked transfer, the HTTP library
also sends the HTTP terminating chunk `0\r\n\r\n`. The eight S3 bytes above and
the HTTP terminating chunk are separate layers; both are needed.

## Response framing

After HTTP transfer decoding, response bodies are a sequence of:

```text
uint32_big_endian(payload_length) || protobuf_payload
```

There is **no upload preamble on responses**. A zero-length frame is allowed.
The saved fixture starts with one. Read the entire four-byte length and then
exactly the stated number of bytes; TCP/HTTP reads may split anywhere.

Reject negative-as-signed / greater-than-4-MiB lengths, truncated payloads,
invalid protobuf field tags, varint overflow, unsupported group wire types, and
malformed UTF-8 transcript strings. Skip unknown valid fields by wire type.
The reference client's parser understands wire types 0, 1, 2 and 5. Limit
the number of fields per message to about 16,384. The reference client
rejects more than 4,096 consecutive empty frames, resetting the counter on
each non-empty frame, and has no cap on the total response bytes or frames.

### Committed transcript segments

Traverse these nested length-delimited fields:

```text
response[1253625]  repeated recognition envelopes
  [1]             repeated result/event messages
    [3]           repeated committed segment messages
      [3]         repeated alternatives; use the FIRST
        [1]       UTF-8 transcript string
```

Trim each committed segment and append nonempty segments with one space.
Do not append every alternative. Do not append partial drafts to the committed
text. The times, confidence and other readings are optional extras (see
"Other fields seen in responses" below); a response without them is complete.

### Partial transcript drafts

Within the same `response[1253625][1]` event:

```text
    [4]           repeated partial blocks
      [1]         repeated token messages
        [1]       UTF-8 token string
```

Concatenate token strings without inventing separators; tokens can already
contain spaces. Trim the assembled draft. A display hypothesis is the committed
prefix, followed by one separating space if needed, followed by this event's
draft. Replace the previous hypothesis with it. A revised partial can be shorter
or differently capitalized. Events may repeat an unchanged hypothesis.

### Other fields seen in responses (December 2026)

Not needed to get the text. Observed in live captures; roles are inferred
from the values. gtscribe reads the segment times, confidence and other
readings (`Transcript::segments`) and ignores the rest.

```text
response[1253625]
  [1] event
    [1]           0, or 1 on the event that commits the last segment
    [3] committed segment
      [1] [2]     start and end of the segment in the audio, microseconds
      [3] reading (the first is the one used)
        [1]       text
        [2]       float32 confidence, 0 to 1
        [12]      the same text as word pieces ("▁and ▁so ▁my ▁f ell ow")
        [18] [19] [20]  float32 costs (20 = 18 + 19)
    [4] partial block
      [1] token
        [1]       text
        [2]       float64 stability: 0.9 for the settled part, 0.01 for the
                  newest words, which may still change
      [2] [3]     start and end of the draft so far, microseconds
      [14]        readings of the draft, as in a committed segment
    [10]          counters
    [20]          once, after the last segment: a short label (seen:
                  "gmm-mercator"); not in every session
  [2]             speech detected: start and end of the first sound, microseconds
```

A segment is closed where the speaker pauses, so the gap between one
segment's end and the next one's start is the length of that pause. For the
JFK recording: 0.17–2.69 s "and so my fellow Americans" (0.94), 3.15–4.89 s
"ask not" (0.92), 5.30–10.94 s the rest (0.97).

### Completion and error status

After processing transcript fields in each frame, inspect top-level **field 1,
wire type 0**:

| Value | Observed client behavior |
| --- | --- |
| 1 | Recognition complete; return only accumulated committed text |
| 2 or 3 | Recognition rejected; fail the session |
| Absent or another value | Continue reading |

EOF, a socket timeout, an HTTP 200 with an incomplete body, or partial text alone
does not constitute successful completion. Completion can legitimately return
an empty string, such as on silence.

## Selecting the result channel

The download reader runs concurrently with upload. After upload EOF:

```text
require up HTTP status == 200
peek at the first up-response body byte
if a byte exists:
    put the byte back and parse the full up response
    use channel "up"
else:
    wait for the download parser's completed result
    use channel "down"
```

Consequences:

- An empty `/up` response is normal when the results arrive on `/down`.
- A `/down` error after its request was sent need not be fatal if `/up` has a
  valid completed response; the reference client keeps it on purpose.
- A malformed nonempty `/up` response is an error, not a reason to silently
  accept a different transcript from `/down`.
- Failure to send the initial `/down` request is a startup failure.
- Do not merge committed text from both channels; choose the completed result
  using this rule.

Both routes have been observed live with this client (December 2026). In
normal operation the `/up` response body is empty and the result arrives on
`/down`. When the `/down` request fails (tried by sending it to a wrong
path), the server returns the complete result on `/up` instead. The failure
cases above are covered by tests against a local server.

Related live observations:

- `/down` does not answer, not even with headers, until audio starts
  arriving on `/up`. Waiting for `/down` before sending audio only adds delay.
- The locale field is honoured; an unknown locale behaves like `en_US`
  (see `languages.md`).
- A session with no audio at all, or with only silence, completes normally
  with empty text.
- About one in fifteen sessions that upload a whole file at full speed is
  closed on `/up` before any response. Nothing has been delivered at that
  point, so the client starts a fresh session and replays the audio.
- The `/up` response, headers included, comes only once the service has
  worked through all the audio, at about four times speaking speed. For a
  long recording uploaded at once that is well after the upload ended (69 s
  for 199 s of audio), while partial results keep arriving on `/down`. A
  read timeout on `/up` must not be applied while `/down` is delivering.
- With audio sent as it is spoken and followed by half a second of
  silence, the complete result has come on `/up` instead of `/down` (seen
  from GitHub runners on a direct connection, not through the proxy of the
  development machine). The text is the same; a client must accept either.
- An utterance of one short word is often dropped when the audio stops
  right after it; half a second of silence after the audio is enough to
  keep it (see `accuracy.md`).
- A session is closed by the service 300 seconds after it began: `/down`
  ends without a completion. It counts time, not audio: 330 s of audio
  sent in 55 s is transcribed whole, the same audio sent as it is spoken
  ends at 299.5 s. A live client has to continue in a new session before
  that (see `reliability.md`).
- A session whose audio begins in the middle of a phrase may leave out
  the first words, though it has heard them (they are among the other
  readings of its first segment). Seen with the JFK recording begun near
  its end; not with LibriSpeech utterances begun in mid-sentence (see
  `reliability.md`).
- Every partial result carries how far into the audio it reaches, and the
  partial results and those positions are the same whether the audio is
  sent as it is spoken or four times as fast.

## Cancellation, memory, and application integration

Normal Stop sends the end marker and awaits completion. Cancel closes both
requests, stops capture, clears queued PCM, and suppresses later callbacks. Keep
an application session ID and editor-target identity so late results cannot
modify a different field after focus changes. Do not automatically retry a
partially streamed request and append its second transcript: that can duplicate
text. A retry is a new pair and a new recognition session.

This client does not recreate the keyboard's editor selection guards, local
fallback model, VAD, UI, or automatic two-second silence stop. Those are
application features; the Google wire fields above are unchanged.
