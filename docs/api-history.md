# How often has this API changed?

Short answer from the evidence gathered so far: **the wire protocol gtscribe
uses has been stable for at least ten years.** The endpoint paths, the framing
and the protobuf field numbers seen in a 2016 capture are the same ones the
2026 client sends and decodes today. What changed over that time was additive
(new optional fields, another audio format), not breaking.

This is evidence about the past, not a guarantee. Google has never documented
or promised anything about these endpoints.

## Data points

| When | Source | What it shows |
|---|---|---|
| 2012 | Chromium source (`google_streaming_remote_engine`, copyright 2012) | Chrome's sibling service `speech-api/full-duplex/v1` already uses the same design: two HTTPS connections, `/up` and `/down`, joined by a `pair` key, results in chunks with a 4-byte length prefix |
| March 2016 | Public write-up of Google app 5.9 traffic ([yangwenbo.com](https://yangwenbo.com/articles/google-app-api-protocol-voice-search.html)) | `https://www.google.com/m/voice-search/up` and `/down` with `pair`; 10-byte upload preamble; big-endian 4-byte length frames; request fields 293000, 293100, 293101, 294000, 294500, 27423252, 77499489; response field 1253625; completion flag in field 1 |
| 2026 (the Android app's speech client) | The implementation gtscribe was derived from ([protocol.md](protocol.md)) | Same paths, same preamble length, same framing, same field numbers |
| December 2026 | gtscribe live tests | All of the above still accepted and answered by the live service |
| 4 December 2026 | gtscribe canary (GitHub runner, direct connection) | A response message not seen in earlier captures: after the last segment, a field 20 holding a short label ("gmm-mercator"). Additive: the decoder skipped it and the transcript was unaffected |
| 5 December 2026 | gtscribe canary (`scripts/canary.sh`, development machine, through its proxy) | As expected: the known transcript, HTTP 200 on both connections, 24 partial results, nine response fields the decoder does not use, none of them new. |

### Field-by-field comparison, 2016 capture vs today

| Item | 2016 | 2026 (gtscribe) | Changed? |
|---|---|---|---|
| Paths | `/m/voice-search/up`, `/down`, `?pair=` | same | no |
| `/down` request | POST, empty body, `Content-Length: 0` | same | no |
| `/up` request | chunked POST, `application/octet-stream`, `Cache-Control: no-cache, no-store` | same | no |
| Upload framing | 10-byte header, then 4-byte big-endian length + message | same | no |
| Response framing | 4-byte big-endian length + message | same | no |
| Locale/user block | field 293000 | field 293000 | no |
| Audio settings | field 293100, sample rate as float in field 2 (16000.0) | same, plus integer fields 3 and 4 | additive |
| Audio data | field 293101, bytes in field 1 | same | no |
| Client info | field 294000: type 2, OS 8, model 9, brand 11 | same numbers, plus 1 and 16 | additive |
| Preferences | field 294500 | field 294500 | no |
| Extra blocks | 27423252, 77499489 (seen empty) | same numbers, now carrying a request ID and a flag | additive |
| End of audio | field 3 | field 3 (= 1) | no |
| Results | field 1253625 → 1 → final candidates in 3, live segments in 4 → 1 → text in 1 | identical path | no |
| Completion | field 1 | field 1 (= 1) | no |
| Audio encoding | AMR-WB, 300-byte packets | raw 16-bit PCM, 100 ms frames | a second format is accepted; whether AMR-WB still works is untested |
| Pair format | UUID with dashes | UUID without dashes | client-side choice; both forms have been accepted |

## What this means for gtscribe

- The realistic risks are, in order: the service being switched off or
  restricted (rate limits, required credentials), new required fields, and
  only then renumbered fields. Ten years of additive-only change makes a
  silent renumbering unlikely.
- Additive change is exactly what the decoder already tolerates: unknown
  fields are skipped by wire type.
- The canary, evidence capture and request-profile work in the roadmap
  (section 10) is aimed at the first two risks.

## Still to do

- [ ] More dated data points between 2016 and 2026: field values and headers
      from several Google app / Voice Access releases, to date when the PCM
      audio option and the extra client fields appeared
- [ ] Check whether the 2016 request (AMR-WB, dashed pair) is still accepted
      today, which would show how far back compatibility reaches
- [ ] Chromium `full-duplex/v1` change log as a second, fully public timeline
- [~] Record each canary result over time in this file, so the history keeps
      growing from now on (started: the 4 December 2026 row above)
