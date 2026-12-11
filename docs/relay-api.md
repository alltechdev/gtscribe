# Relay API

`gtscribe-server` (the relay) puts gtscribe on the web: a browser or any
other program sends audio to it, and it answers with the text, live while
the audio arrives or all at once for a recording. This page is the whole
API, as served by the relay in this repository.

A public preview runs at **`https://gtscribe.alltech.dev`**: its page at `/`
lets anyone try dictation in the browser. Its limits are under
[The public preview](#the-public-preview).

| Endpoint | Method | What it does |
|---|---|---|
| `/ws` | WebSocket | Live dictation: audio in, partial results as you speak, the final result at the end |
| `/transcribe` | `POST` | A whole recording in, the final result out (JSON) |
| `/gtscribe.js` | `GET` | The browser client (microphone capture, reconnection) |
| `/` | `GET` | A test page with a microphone button |
| `/health` | `GET` | `ok` while the relay runs |

## Audio

The relay takes **16 kHz, mono, 16-bit little-endian PCM**. `POST
/transcribe` also takes a WAV file of any usual kind (4 to 384 kHz, any number of
channels, 8/16/24/32-bit integer, 32/64-bit float, A-law or mu-law), which
it converts; MP3, Ogg, FLAC, MP4, WebM and AIFF are refused by name. Over the WebSocket, send PCM
only; the browser client converts the microphone's audio for you.

## Origins

A relay started with `--allow-origin` only serves pages from those origins
(`https://forum.example`, as the browser sends it in the `Origin` header).
Anything else gets `403`. Programs that are not browsers send no `Origin`
of their own: send one of the allowed origins.

## Languages

Add `?locale=es_ES` (or `es-ES`) to `/ws` or `/transcribe` for another
language than the relay's default (`en_US` unless started with `--locale`).
Text options apply by language: punctuation for English and for each
language the relay was given a model for (`--punctuation-model`), grammar
fixes for English only; any other language gets capitals at sentence
starts. See [languages.md](languages.md) for what each language gets.

## Settings per session

The relay's command line sets the defaults. A client may choose its own for
one session, in the query string of `/ws` or `/transcribe`:

| Name | Values | What it does |
|---|---|---|
| `punctuate` | `1` / `0` | punctuation (for languages with a model; capitals for the rest) |
| `grammar` | `1` / `0` | grammar fixes in the final text (English) |
| `clean` | `1` / `0` | the final text without stutters, restarts and "you know" or "I mean" as fillers (English; off unless the relay or the page turns it on) |
| `format` | `1` / `0` | capitals at sentence starts |
| `auto_stop` | `0`, or seconds from `0.2` to `30` | end the session by itself after that much quiet following speech |
| `steady_level` | `1` / `0` | raise speech that falls far below the loudest so far (a second speaker further from the microphone); not for noisy places |

For example `wss://HOST/ws?locale=de_DE&auto_stop=2&grammar=0`. A value
that is not one of these is refused with `400`, before the session starts.

## Live dictation: `/ws`

Open a WebSocket to `wss://HOST/ws[?locale=…&setting=…]`.

**You send:**

| Frame | Meaning |
|---|---|
| binary | audio, 16 kHz mono 16-bit PCM, any length (the browser client sends about 100 ms at a time). At the pace of speech, or faster for a recording |
| text `finish` | no more audio: send the final result |
| text `cancel` | stop now, no result |

Closing the socket, or sending nothing for the idle time (30 s by default),
cancels the session.

**You receive** text frames, each one JSON record:

```json
{"type":"partial","raw_text":"and so my fellow americans","text":"And so my fellow Americans","settled_words":3,"audio_seconds":2.40}
```

Each partial replaces the one before (it is the whole text so far, not an
addition). With punctuation on, marks appear two words behind the speaker,
and when the speaker stops for 0.8 s the relay sends the text once more with
its last sentence ended (a question mark included), without waiting for the
final result.

| Field | Meaning |
|---|---|
| `text` | the text to show, with the relay's punctuation, capitals and grammar fixes as configured |
| `raw_text` | the words as the service gave them; present when the relay changes the text |
| `settled_words` | how many words at the start the service will hardly change again; the rest often still does |
| `audio_seconds` | how far into the audio this result reaches, when the service says. A client that loses its connection starts a new session with the audio from there |

```json
{"type":"final","raw_text":"…","text":"And so my fellow Americans. Ask not what your country can do for you…","confidence":0.957}
```

The final record ends the session (the relay closes the socket after it).
`confidence` (0 to 1) is there when the service gives one. With
`--auto-stop` the relay sends the final record by itself once the speaker
stops, without waiting for `finish`.

```json
{"type":"error","message":"…","partial":"And so my fellow"}
```

An error ends the session. `partial` is the last partial text shown, if
there was one. It was never confirmed, but it is what the user saw:
keep it rather than clearing it.

**Refusals.** Before the WebSocket opens: `403` (origin not allowed),
`400` (a malformed locale, or no WebSocket upgrade), `503` (the relay is
running as many sessions as it may). A visitor over its own limits gets a
session that sends one error record saying so (for example "dictation
limit reached (15 minutes an hour); try again in 12 minutes") and closes,
so that a page can show the reason.

### From a web page

```html
<script src="https://HOST/gtscribe.js"></script>
<script>
  const session = await Gtscribe.start({
    url: "wss://HOST/ws",
    onPartial: (text) => { box.value = text; },
    locale: "en_US",                       // optional
    settings: { punctuate: true, auto_stop: 2 },   // optional, as above
  });
  // … later, when the user is done:
  const text = await session.finish();     // or session.cancel()
</script>
```

The client asks for the microphone, converts its audio to 16 kHz in an
AudioWorklet (with a fallback for pages that forbid worklets), and, when
the connection drops in mid-dictation, goes on in a new session without
losing text. `Gtscribe.transcribeFile(file, { url, onPartial })` does the
same for an audio file chosen by the user. The page must be served over
HTTPS (browsers give the microphone only to secure pages).

### From any WebSocket client

```js
const ws = new WebSocket("wss://HOST/ws");
ws.binaryType = "arraybuffer";
ws.onmessage = (e) => {
  const r = JSON.parse(e.data);
  if (r.type === "partial") show(r.text);
  if (r.type === "final") done(r.text);
  if (r.type === "error") fail(r.message, r.partial);
};
ws.onopen = () => {
  for (const chunk of pcmChunks) ws.send(chunk);   // 16 kHz mono s16le
  ws.send("finish");
};
```

## A recording: `POST /transcribe`

```bash
curl --data-binary @clip.wav -H "Origin: https://HOST" "https://HOST/transcribe?locale=en_US"
```

The body is the recording: a WAV file, or raw 16 kHz mono 16-bit PCM. Send
it with a `Content-Length`. The answer is the final record, as on the
WebSocket:

```json
{"type":"final","raw_text":"and so my fellow americans ask not …","text":"And so my fellow Americans. …","confidence":0.957}
```

| Status | When |
|---|---|
| `200` | the final record |
| `400` | a malformed locale |
| `403` | origin not allowed |
| `411` | no `Content-Length` |
| `413` | larger than the relay accepts (64 MB by default) |
| `429` | this visitor is over its limits (the record says until when) |
| `502` | the speech service failed (the error record says how) |
| `503` | the relay is running as many sessions as it may |

Errors come as error records (`{"type":"error","message":…}`). A page on an
allowed origin may read the answer: the relay answers the browser's
preflight and sends `Access-Control-Allow-Origin`.

## Limits

Set when the relay starts (`gtscribe-server --help`):

| Option | Default | Limit |
|---|---|---|
| `--max-sessions N` | 16 | sessions at once, for everyone |
| `--max-seconds N` | 120 | longest session, in seconds |
| `--idle-seconds N` | 30 | a session that sends nothing this long is ended |
| `--max-upload-mb N` | 64 | largest recording for `POST /transcribe` |
| `--max-sessions-per-visitor N` | none | sessions at once from one visitor |
| `--minutes-per-visitor-per-hour N` | none | minutes of sessions one visitor may use in any hour; a session is cut to what is left |

| `--pass-secret FILE` | none | a secret shared with a site whose members get passes: their sessions skip the per-visitor limits |

A visitor is one IPv4 address, or one IPv6 /64. Behind a reverse proxy
(nginx, Caddy, a Cloudflare tunnel), start the relay with `--behind-proxy`
so that visitors are told apart by the address the proxy forwards
(`X-Forwarded-For`) rather than all counted as the proxy.

## Putting it on a server

`scripts/deploy-relay.sh HOST` builds the relay as one static binary, which
runs on any x86-64 Linux whatever its C library, copies it to `HOST` (any
name ssh accepts) and restarts the systemd service that runs it. The binary
it replaces stays next to it as `gtscribe-server.prev`, and goes back in if
the new one does not start. `GTSCRIBE_DIR` (default `/opt/gtscribe`) and
`GTSCRIBE_SERVICE` (default `gtscribe-relay`) say where it lives and what the
service is called.

## Passes for a site's members

A site can let its own members dictate without the per-visitor limits
while everyone else keeps them. The site and the relay share a secret
(`--pass-secret FILE`, 16 characters or more); the site's server gives a
signed-in member a pass and the page adds it to the session URL
(`/ws?pass=…` or `/transcribe?pass=…`). A pass is
`<expiry>_<member>_<address>_<signature>`:

- the expiry in Unix seconds, at most a day ahead;
- the member's user ID at the site;
- the address the member's request came from: an IPv4 address as written,
  or an IPv6 address by its /64 network (`2001:db8:1:2::`), with `-` in
  place of `:` (`2001-db8-1-2--`);
- HMAC-SHA256 of `gtscribe-pass:<expiry>:<member>:<address>` (the address
  with its colons) under the secret, in lower-case hex.

In Ruby:

```ruby
address = IPAddr.new(request.remote_ip)
address = address.native if address.ipv4_mapped?
address = address.ipv6? ? address.mask(64).to_s : address.to_s
expiry = 1.hour.from_now.to_i
signature = OpenSSL::HMAC.hexdigest("SHA256", secret, "gtscribe-pass:#{expiry}:#{user.id}:#{address}")
pass = "#{expiry}_#{user.id}_#{address.tr(":", "-")}_#{signature}"
```

The relay takes a pass only from the address it names, so a pass copied
out of a member's page is no use anywhere else. It logs each member's
sessions by user ID, `--block-member ID` refuses one member, and
`--max-sessions-per-member N` limits how many sessions one member runs at
once.

A missing, expired, wrongly signed or misplaced pass is not an error: the
session simply counts against the visitor's limits. The limit on sessions
at once for everyone (`--max-sessions`) applies to members too. The first
kind of pass, `<expiry>.<signature>` of `gtscribe-pass:<expiry>`, is still
taken for now.

## The public preview

`https://gtscribe.alltech.dev` runs this relay with everything on:
punctuation for all 17 languages that have a model (English, Arabic, Dutch,
French, German, Hebrew, Hindi, Indonesian, Italian, Korean, Polish,
Portuguese, Russian, Spanish, Turkish, Ukrainian, Vietnamese), grammar fixes
and capitals. Its page has every setting above to switch, a language
picker, and a file picker for recordings. Cleanup is on the page too, off
until a visitor turns it on. Its limits:

- 2 sessions at once per visitor, 32 in all;
- 15 minutes of dictation per visitor per hour;
- 120 seconds per session;
- JTech Forums members (with the forum's pass) without the per-visitor
  limits.

It accepts pages from `https://gtscribe.alltech.dev` (its own test page),
`https://jtechforums.org` and `https://forums.jtechforums.org`. It is a preview: it can change or go away, and
audio sent to it goes on to Google's speech service. For your own site,
run your own relay (see the [README](../README.md) and
[discourse-gtscribe](../discourse-gtscribe/README.md)).
