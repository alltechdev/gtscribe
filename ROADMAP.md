# Roadmap and verification record

What gtscribe does, what is still open, and how each part was verified.
Every ticked item names the test or command that showed it working, and
where it ran.

## Status in brief

- **Working and verified live:** the speech protocol and its edge cases;
  live sessions of any length; automatic retry, reconnection and proxies;
  punctuation in 17 languages, English grammar fixes and cleanup of
  stutters and fillers (off unless asked for); the CLI; the C,
  Java/Android, .NET and Swift bindings; the relay with its browser client
  (Chrome and Firefox) and the Discourse component; Linux x86-64 and ARM64,
  Windows, macOS, the iPhone simulator, Android (emulator and a phone); a public
  preview at [gtscribe.alltech.dev](https://gtscribe.alltech.dev).
- **Open:** punctuation of spontaneous speech (section 4), timing on a
  phone (section 4), packaging for crates.io, Maven and Swift
  Package registries (section 11).

## How to read this file

Status key: `[x]` verified by a real run · `[~]` written or partly
verified · `[ ]` not started.

- An item is ticked only after it has been run for real and passed.
  Anything that talks to Google is ticked only after a live run on that
  platform; compiling is not verification.
- Recognition is done by Google's servers. This project measures it and
  removes every client-side cause of error; numbers are reported as
  measured.
- Test locations: `W` = `crates/gtscribe-core/tests/wire.rs`,
  `T` = `tests/transport.rs` (real sockets, local fake server),
  `E` = `tests/edge.rs` (real sockets, local TLS server, fake proxy),
  `L` = `tests/live.rs` (live against Google, `GTSCRIBE_LIVE=1`). Offline
  tests with local fake services are also in
  `crates/gtscribe-core/tests/fallback.rs` and
  `crates/gtscribe-server/tests/relay.rs`.
- Where things ran: a Linux x86-64 machine reaching the internet through an
  HTTP proxy, and GitHub runners (Linux x86-64 and ARM64, Windows, macOS,
  the iPhone simulator, an Android emulator) on a direct connection; the
  GitHub run is named where it matters. All in December 2026.

## 1. Core protocol (`gtscribe-core`)

- [x] Upload encoding byte-identical to recovered vectors (W)
- [x] Response decoding with all limits from `docs/protocol.md` (W)
- [x] HTTP/1.1 over rustls, chunked upload, no redirects (L)
- [x] HTTPS proxy via `HTTPS_PROXY` CONNECT (L: the Linux test machine only
      reaches Google through a proxy)
- [x] Direct connection without a proxy (canary on a GitHub Linux runner:
      exact transcript, 24 partials, one attempt, 11.1 s)
- [x] Result channel selection (T). Both routes observed live: normally the
      result arrives on `/down`; when the `/down` request fails (tried with a
      wrong path) Google returns the whole result on `/up`, and the client
      delivers it
- [x] Cancellation and overall deadline (T and L)
- [x] Push-style `StreamingSession` (T and L)
- [x] Live JFK transcription (L: the live suite, 15 tests, passed on Linux,
      Windows and the Android emulator; 17 of 17 with the TLS resumption
      and pre-connect reports on Windows and the emulator, run 47409778147)
- [x] Segments of a result (`Transcript::segments`): where each is in the
      audio, the service's confidence and its other readings; `pauses()`
      and `confidence()` derived from them (W
      `segments_carry_times_confidence_and_other_readings` on the recorded
      JFK response, `segment_extras_are_optional_and_never_an_error`,
      `pauses_and_confidence_come_from_the_segments`; the recording's 3
      segments are 0.17–2.69 s, 3.15–4.89 s and 5.30–10.94 s; live: CLI
      `transcribe --details` on JFK gives the 3 segments and confidence
      0.957). CLI `confidence` and `--details`,
      `bench --segments`, relay final record `confidence` (relay test
      `final_record_carries_the_confidence_when_the_service_gives_one`),
      browser client `onFinal`
- [x] Confidence checked against accuracy: on 2,620 LibriSpeech clips WER is
      1.9 % at 0.97 and up, 5.8 % at 0.95 to 0.97, 11.3 % at 0.92 to 0.95,
      19.2 % at 0.88 to 0.92 and 32.3 % below (`score --by confidence`,
      docs/accuracy.md)
- [x] Segments and confidence in C (`gts_recognize_details`,
      `gts_session_finish_details`) and Java (`recognizeDetails`,
      `Session.finishDetails`) as one JSON object
      (`Transcript::to_json`): checks in both live test programs pass on
      Linux (W `result_as_json` for the format)
- [x] The same in .NET (`RecognizeDetails`, `FinishDetails`): live on
      `windows-latest` (run 47440697426): text first, confidence, segment
      times and other readings, valid JSON, also from a session
- [x] Settled words of partial results: the service marks the part of each
      draft it will hardly change again; `Options::settled_words` (Rust),
      `gts_session_settled_words` (C), `Session.settledWords()` (Java),
      `settled_words` in the relay's and the CLI's partial records; the
      relay's test page shows the open words lighter (W
      `settled_word_count_accompanies_each_partial` on the recorded
      response: all but the last one or two words; relay test
      `partial_records_say_how_many_words_are_settled`; live in the CLI and
      in the C and Java test programs on Linux; Chrome test still passes)
- [x] The same in .NET (`Session.SettledWords`): live on `windows-latest`
      (run 47440697426): 24 partials, up to 20 words settled

## 2. Edge-case matrix

Every row must end up `[x]`. Rows are added whenever a new case is found.

### Encoding (upload)

| | Case | Test |
|---|---|---|
| [x] | Header is exactly the 225 recovered bytes | W `header_matches_recovered_vector_exactly` |
| [x] | Preamble + `000000e1` prefix | W same |
| [x] | Audio frame bytes for `0080ff7f`; end frame bytes | W `audio_and_end_frames_match_vectors` |
| [x] | Full 3,200-byte chunk gives a 3,215-byte frame | W same |
| [x] | Empty or odd-length chunk rejected | W `bad_audio_chunks_rejected` |
| [x] | Payload over 4 MiB rejected | W `frame_size_limits` |
| [x] | PCM conserved for sizes 0, 2, 100, 3198, 3200, 3202, 70000 | T `pcm_conserved_for_reader_of_any_size` |
| [x] | Total PCM with odd byte count rejected | T `odd_pcm_rejected` |
| [x] | Reader returning 1 byte at a time (odd short reads) still conserves PCM | E `one_byte_reader_conserves_pcm` |
| [x] | Pair is 32 lowercase hex, UUID v4 bits set, unique per session; request ID is a different dashed v4 | E `pair_and_request_ids_are_fresh_v4` |
| [x] | Both requests carry exact headers; `/down` has `Content-Length: 0`; `/up` is chunked | T `run` helper assertions |
| [x] | `/up` body starts with preamble, ends with end frame | T same |
| [~] | `/up` sends nothing until the `/down` request is on the wire (both connect in parallel) | By construction in `attempt_once`; a server cannot observe the order of two independent sockets, so there is no test |

### Decoding (responses)

| | Case | Test |
|---|---|---|
| [x] | Real captured response: 43 partials + expected final | W `real_captured_response` |
| [x] | Network delivering 1 byte per read | W `one_byte_network_reads` |
| [x] | Every possible truncation rejected | W `every_truncation_rejected` |
| [x] | Varint boundaries and 1,000 random values | W `varint_roundtrip_boundaries_and_random` |
| [x] | Varint overflow / truncation | W `varint_overflow_and_truncation` |
| [x] | Wire types 0/1/2/5; unknown fields skipped | W `field_types_and_unknown_fields` |
| [x] | Invalid field number, group wire type, bad length, >16,384 fields | W `invalid_field_number_type_length_count` |
| [x] | Frame length over 4 MiB / `0xffffffff` | W `frame_size_limits` |
| [x] | 4,096 empty frames allowed, counter resets, 4,097 rejected | W `empty_frames_and_flood_guard_reset` |
| [x] | Status 2 and 3 fail; unknown status continues | W `rejected_and_unknown_statuses` |
| [x] | Unicode (accented, RTL, emoji) preserved; invalid UTF-8 rejected | W `unicode_and_invalid_utf8` |
| [x] | Partials replace, finals append | W `partials_replace_and_finals_append` |
| [x] | Only the first alternative is used | W `first_final_alternative_only` |
| [x] | Partial tokens concatenated without invented separators | W `partial_tokens_concatenated` |
| [x] | Raw text, punctuation, case, newlines untouched | W `raw_text_preserved` |
| [x] | Whitespace-only final; partial-only completion gives empty text | W `whitespace_final_and_partial_only_completion` |
| [x] | 5,000 random malformed payloads never panic | W `random_malformed_payloads_never_panic` |
| [x] | Error from the partial callback path aborts decoding | W `callback_error_aborts_decoding` |
| [x] | Wire types 3, 4, 6, 7 each rejected explicitly | W `group_and_reserved_wire_types_rejected` |
| [x] | Field 1 with wire type 2 is not mistaken for a status | W `field_one_as_bytes_or_fixed_is_not_a_status` |
| [x] | Several events and several recognitions in one frame | W `several_events_and_recognitions_in_one_frame` |
| [x] | Structured fuzzing (mutated real fixture, 100k cases) never panics | W `mutated_real_response_never_panics` |
| [x] | The whole real response changed, cut short, spliced, or replaced by noise (20,000 cases): a result or an error, bounded output | W `damaged_responses_never_panic` |
| [x] | Relay: 50,000 noise WebSocket streams never panic; a frame length past 4 GiB is refused (compared as 64-bit, so it cannot wrap on a 32-bit machine) | `ws::tests::noise_and_absurd_lengths_never_panic` |

### HTTP and TLS

| | Case | Test |
|---|---|---|
| [x] | Chunked response split at awkward boundaries | T (server splits every 7 bytes) |
| [x] | `Content-Length` response bodies | T `download_route_with_content_length_bodies` |
| [x] | Non-200 on `/up` (403, 500) and redirect 302 not followed | T `upload_http_errors_and_redirect_rejected` |
| [x] | Non-200 on `/down` with empty `/up` | T `download_failure_when_upload_empty` |
| [x] | Server closes mid-body: incomplete, not success | T `incomplete_download_response` |
| [x] | Connection refused | T `connection_refused_is_startup_failure` |
| [x] | Silent server: read timeout | T `read_timeout_when_server_is_silent` |
| [x] | `/down` quiet for longer than the read timeout while audio is still being sent: no error (the service says nothing through silence and goes on); the timeout counts from the end of the upload | T `a_quiet_down_channel_is_no_error_while_audio_is_being_sent`; live, one session each without retries: 25 s and 60 s of silence between two readings, 44 of 44 words, `/down` quiet 26.2 s and 61.3 s (before: read timeout at 30 s) |
| [x] | Body delimited by connection close (no length, not chunked) | E `body_delimited_by_connection_close` |
| [x] | `100 Continue` interim response skipped | E `interim_100_continue_and_lowercase_headers` |
| [x] | Malformed status line / garbage instead of HTTP | E `garbage_instead_of_http` |
| [x] | Lower-case header names; chunk extensions | E `lowercase_chunked_with_chunk_extensions_and_trailers` |
| [x] | Server answers early and closes while audio is still uploading | E `server_answers_early_while_audio_uploads` |
| [x] | DNS failure | E `dns_failure` |
| [x] | Untrusted certificate rejected (local TLS server, self-signed) | E `untrusted_certificate_rejected` |
| [x] | Wrong-hostname certificate rejected | E `wrong_hostname_certificate_rejected` |
| [x] | TLS 1.2-only and TLS 1.3 servers both work | E `full_session_over_tls13_and_tls12` |

### Proxy

| | Case | Test |
|---|---|---|
| [x] | CONNECT tunnel to Google works | L (all live tests run through one) |
| [x] | Proxy refuses CONNECT (403/407): clear error | E `proxy_refusal_is_a_clear_error` |
| [x] | Basic auth header sent when URL has credentials | E `proxy_basic_auth_header` |
| [x] | Malformed proxy URL rejected | E `malformed_proxy_urls_rejected` |
| [x] | Proxy that never answers: timeout | E `silent_proxy_times_out` |
| [x] | `Proxy::Direct` ignores the environment | E `proxy_from_env_is_used_and_direct_ignores_it` |

### Result channel

| | Case | Test |
|---|---|---|
| [x] | Empty `/up`, result on `/down` | T `download_route` |
| [x] | Result on `/up` although `/down` failed (504) | T `upload_route_even_when_download_failed` |
| [x] | Result on `/up` while `/down` hangs | T `upload_route_wins_while_download_hangs` |
| [x] | Malformed non-empty `/up` is an error, never replaced by `/down` | T `malformed_upload_response_is_not_replaced_by_download` |
| [x] | Rejected status on `/down` | T `rejected_status_on_download` |
| [x] | Results on both channels are never merged | E `results_on_both_channels_are_never_merged` |

### Cancellation, deadline, callbacks

| | Case | Test |
|---|---|---|
| [x] | Cancelled before start: no request sent | T `cancelled_before_start` |
| [x] | Cancel while both sockets block (two variants) | T `cancel_interrupts_blocked_network_reads` |
| [x] | Deadline while sockets block | T `deadline_interrupts_blocked_network_reads` |
| [x] | Deadline during paced upload | T `deadline_interrupts_paced_upload` |
| [x] | Pacing takes real audio duration | T `paced_upload_takes_audio_duration` |
| [x] | Consecutive duplicate partials suppressed, order kept | T `partials_deduplicated_and_ordered` |
| [x] | Live cancel mid-stream returns within 0.5 s, no late callbacks | L `live_cancel_mid_stream` |
| [x] | Live deadline (3 s on 11 s audio) | L `live_deadline` |
| [x] | Zero timeout rejected | E `zero_timeout_rejected` |
| [x] | Cancel during paced wait (not only deadline) | E `cancel_during_paced_wait` |
| [x] | Callback that panics does not hang or poison the session | E `panicking_callback_aborts_cleanly` |
| [x] | `finish` returns within 0.5 s of a cancel or the deadline even while the session thread is held (in a slow callback, or in a socket call that closing the socket does not interrupt; seen once on Windows: 4.5 s) | E `finish_returns_promptly_on_cancel_while_the_session_thread_is_stuck`, `finish_returns_promptly_at_the_deadline_while_the_session_thread_is_stuck` |
| [x] | No threads or sockets left behind after 200 sessions (leak check) | E `no_threads_or_sockets_leak_after_many_sessions (300 sessions)` |

### Streaming session

| | Case | Test |
|---|---|---|
| [x] | Odd-sized writes that split samples: PCM conserved | T `streaming_session_conserves_pcm_across_odd_writes` |
| [x] | Cancel; half-sample at finish; server rejection reported at finish | T `streaming_session_cancel_and_errors` |
| [x] | Live real-time 50 ms writes | L `live_streaming_session_realtime` |
| [x] | Queue full: `try_write` reports false, `write` applies back-pressure | E `queue_full_backpressure_and_cancel_of_blocked_write` |
| [x] | Dropped without finish: session cancelled, nothing leaks | E `dropped_session_is_cancelled_and_closes_connections` |
| [x] | Finish with no audio at all | E `finish_with_no_audio` |
| [x] | Write after the session ended returns the real error | E `queue_full_backpressure_and_cancel_of_blocked_write` |

### Automatic retry (connection dropped before any result)

Measured live: about 5–15 % of sessions that upload a whole file at full
speed are closed by the far side on `/up` within 0.5 s, before any response.
Holding the upload until `/down` answers was tried and rejected (`/down` only
answers once audio arrives; it added ~2 s and fixed nothing). The fix is a
fresh session that replays the audio, allowed only while nothing has been
delivered to the app.

| | Case | Test |
|---|---|---|
| [x] | Dropped once or twice at startup: retried with a new pair, full audio, no duplication | E `dropped_startup_is_retried_with_a_fresh_pair_and_full_audio` |
| [x] | No connection at all (name lookup, refused, unreachable, connect timeout): retried after 0.5 s, then 1 s | E `failed_connect_is_retried_after_a_pause` (on Windows the OS itself retries a refused local connect for about 2 s, so there the unit test `a_connection_that_cannot_be_made_is_retried_on_every_platform` in `client.rs` covers it) |
| [x] | `retries: 0` disables; attempts are bounded | E `retries_can_be_disabled_and_are_bounded` |
| [x] | Never retried after a partial reached the app | E `no_retry_once_a_partial_was_delivered` |
| [x] | Never retried for HTTP errors or bad audio; deadline wins over endless drops | E `no_retry_for_http_errors_bad_audio_or_cancel` |
| [x] | Streaming session replays already-written audio | E `streaming_session_replays_audio_after_a_dropped_start` |
| [x] | Paced upload resumes pacing after the replayed part | E `paced_retry_resumes_pacing_after_the_replayed_audio` |
| [x] | Live: failure rate on fast clips, retry off vs on | Earlier runs with retry off: 24 of 366 sessions dropped (6.6 %). Full pass on 5 December, the same 300 clips eight at a time: off 11 of 300 dropped (all within 0.3 s, `/up` closed before any response), on 0 of 300 (7 completed at the second attempt) |
| [x] | Live: do paced (real-time) sessions ever see this drop? | Not in 300 real-time sessions with retries off, eight at a time (`bench --paced --retries 0`): 0 dropped, 0 empty |
| [x] | Is the drop caused by the dev machine's outbound proxy or by Google? Compare on a direct connection (CI runner) | The proxy. On a GitHub runner's direct connection (`drops.yml`, run 47711650043) the same 300 fast clips eight at a time: retries off 0 of 300 dropped, on 0 of 300 (none needed a retry), off again 0 of 300; first partial median 0.18 s, 90th percentile 0.23 to 0.24 s. Through the development machine's proxy: 11 of 300 with retries off. The retry stays: proxies are common on the machines this runs on |

### Real-time sessions that are lost

Seen live: with the machine and its connection heavily loaded, 2 of 175
real-time sessions sent 21–25 s of audio, never received a partial, and
ended with HTTP 500 on `/up`. A user would have lost everything they said.

| | Case | Test |
|---|---|---|
| [x] | `/down` silent after audio starts: restart within the limit and replay, every sample reaches the new session | E `silent_down_restarts_a_real_time_session_early` |
| [x] | `/down` dropped: restart at once; HTTP error on `/down`: carry on, result arrives on `/up` | E `dropped_down_restarts_at_once_but_an_http_error_on_down_does_not` |
| [x] | Server error (5xx) at the end with nothing delivered: replay the kept audio; 4xx and `retries: 0` unchanged | E `server_error_at_the_end_is_recovered_by_replaying_the_audio` |
| [x] | A healthy session is not restarted | E `silent_down_is_tolerated_within_the_limit_and_after_results` |
| [x] | Live: eight seconds of leading silence does not trigger a restart | L `live_long_leading_silence_does_not_trigger_a_restart` |
| [x] | Live: real-time run of a few hundred clips under load, zero lost sessions | 600 real-time sessions on 300 clips, eight at a time while the test suite ran on the same machine: 300 with retries off and 300 with the default, none lost, none retried, none empty; word error rate 5.66 %, the same as at full speed to the last count (`docs/evidence/librispeech-lost-sessions.jsonl`) |
| [x] | Session that stalls after partials were delivered (seen once: no final within the read timeout). A live session now goes on in a new upstream session from the audio not yet covered (rows below on lost connections and on results that stop). Where it cannot (one-shot recognition, retries or continuation off, results without positions) it stays an error (a partial is never passed off as the final text); the relay's error record carries the last partial shown as `partial`, the browser and Discourse clients put it on the error, the sample app and test page keep it on screen marked unconfirmed, and the C and Java docs say to do the same | relay `stall_after_partials_reports_the_last_partial_with_the_error`, `error_before_any_partial_has_no_partial_field` (fake upstream) |

### Speech that gets quieter during a session

Found 6 December with recordings joined into long ones: the service
leaves out much of what is said far below the loudest speech of a session.

| | Case | Test |
|---|---|---|
| [x] | Measured live: six FLEURS sentences of different speakers in a row keep 78 % of the words they get alone; sentences 12 dB or more below the one before keep 38 % | 106 recordings; docs/reliability.md |
| [x] | Hebrew, 24 long recordings of six FLEURS sentences with falls of 47 dB in the median: word error rate 48.5 % as they are, 37.5 % through the leveller (words left out 912 → 576 of 2,424); the quiet recordings raised by hand on their own: 35.5 → 33.7 %, so their own errors are not the level | live, at recording speed and at full speed |
| [x] | Measured live, one reader, second half turned down: 10 dB costs nothing (98.1 % of the words kept against 98.4 %), 20 dB one word in seven (85.2 %) | 30 recordings of six consecutive LibriSpeech utterances |
| [x] | Different voices at one level: 96.5 % kept (99.9 % for one reader), so it is mostly the level | 30 recordings of six readers |
| [x] | `Leveler`: speech more than 6 dB below the loudest so far is raised to 6 dB below it; steady audio passes sample for sample; never turned down, not moved in silence, back within milliseconds, no clipping | U `level::tests` (6) |
| [x] | Live through it: 20 dB fall 85.2 → 97.7 % kept; the FLEURS recordings 79 → 89 %; 2,017 single utterances: word error rate unchanged at 6.40 % (1,385 of them altered) | `level` example, then `bench` |
| [x] | In a session: by `Options::steady_level` or `steady_level = on` in a profile (profile wins); one-shot and live; odd pieces; a piece offered again after a full queue is levelled once; half a sample at the end still an error | T `steady_level_raises_what_falls_far_below_the_loudest` |
| [x] | CLI `--steady-level` (file, stdin, paced) and relay `--steady-level`; a bad profile value is refused before any connection | live through the CLI and through the relay's POST: 192 of 194 words against 181 |
| [x] | What it does to another voice in the speaker's pauses (the reason it is off by default): an utterance of another reader 25 dB down between a speaker's: 59 % of its words written without the leveller, 76 % with | 30 recordings made from LibriSpeech; docs/reliability.md |
| [ ] | The same with real room recordings (a television, people talking over the speaker) | no such recordings |

### Live behaviour against Google

| | Case | Test |
|---|---|---|
| [x] | Paced file, exact transcript, partials | L `live_paced_file` (11.5 s, 24 partials) |
| [x] | Unpaced file | L `live_unpaced_file` (2.5 s) |
| [x] | Two seconds of digital silence completes with empty text | L `live_silence_completes_with_empty_text` |
| [x] | No audio at all (header + end marker only): completes with empty text | L `live_no_audio_at_all` |
| [x] | Very short audio (20, 100, 300 ms cut from speech): completes, empty text | L `live_very_short_audio` |
| [x] | 33 s and 66 s of continuous audio, real time and at full speed: complete transcripts (one word heard differently at a splice; that is recognition, not transport) | CLI `transcribe --paced` on 3× and 6× the fixture; L `live_longer_than_30_and_60_seconds` |
| [x] | Recordings of 130 s and 199 s at full speed: complete (26 s and 69 s). Before the fix every recognition that needed more than 18 s failed: the answer on `/up` comes only when the service has worked through the audio. The wait now goes on while `/down` delivers | E `answer_on_up_may_take_longer_than_the_read_timeout_while_results_arrive`, `silence_on_both_connections_still_times_out`; CLI `transcribe` on EdAcc C34A-03312 and C25A-00888 |
| [x] | The service ends a session 300 s after it began, with no result (seen from the development machine twice, 299.9 s, and from a GitHub runner on a direct connection, 299.5 s; `long-session` workflow run 47478208415). A live session now goes on in a new upstream session at a pause once it is 240 s old (a pause of 0.7 s for the first 20 s, then any of 0.25 s; 45 s later without one): one growing text for the caller, counts and segment times carried on, every byte of audio in exactly one upstream session. Live, 330 s at recording speed (the JFK clip 30 times): run 1 crossed 300 s and then lost its second upstream session to a reset at about 312 s (and a late result of the first had shown the text twice for one partial: fixed); run 2 finished, exit 0, 658 of 660 words, no partial longer than the text. The two missing words were the first two of the new session, which began in mid-phrase (next row). Run 3: exit 0 but 489 words: its first upstream session stopped giving results at 156 s without any error (the row after next). On a GitHub runner (`long-session` run 47556749240, with silence in front of the new session): exit 0, the clip's last words 30 times, no partial longer than the text; and with `--no-continue` the service's limit again, 299.5 s. Run 4 on the development machine, with all of the above: exit 0, 660 of 660 words ("watch" for "what" twice), no partial longer than the text, never more than 2.2 s without a partial result, 5.7 MB peak memory and 1.8 s of CPU time for the 330 s | E `long_live_session_continues_in_a_new_upstream_session`, `continued_session_counts_from_its_beginning`, `continuation_can_be_turned_off` |
| [x] | A session that begins in mid-speech leaves out its first words (JFK clip from seven points near its end, at recording speed: words lost from five of them, up to nine); with 0.5 s of silence in front none are lost (three of the points run). Not general: 120 LibriSpeech utterances with the first 40 % cut away gave 1289 words without and 1288 with the silence; whole utterances at full speed 6.10 % word errors without, 6.05 % with (300 clips). Every upstream session after the first gets that silence; `Options::leading_silence` and `--leading-silence` give it to the first. Positions and times do not count it | E `leading_silence_goes_in_front_and_is_not_counted`; CLI `transcribe --paced` on cut recordings |
| [x] | Twenty minutes live at recording speed with punctuation (the JFK clip 110 times): exit 0, 2,420 of 2,420 words, five upstream sessions, never more than 2.2 s without a partial result, 9.2 MB peak, 1.3 % of one core | CLI `transcribe --paced --text-mode auto --stats` |
| [x] | Continuation through the relay, live: a WebSocket session of 33 s with the upstream made to continue after 6 s: all 66 words, 72 partial records whose positions never go back and reach the end, settled-word count carried on | relay `live_relay_session_continues_in_new_upstream_sessions` |
| [x] | Continuation with automatic punctuation and segment times, live: 66 s at recording speed with `--continue-after 20 --text-mode auto --details`: two continuations (at 22 s and 44 s, both between repetitions), all words, no mark taken back in 141 partial results, punctuation at the two joins no different from the other repetitions. The last segment before each join ended 0.3 s after the next began (the service counts the silence sent after the audio): an earlier part's times are now kept within its stretch of audio (run again: 3 upstream sessions by `--stats`, 132 of 132 words, 15 segments in order) | CLI `transcribe --paced --continue-after`; E `segments_of_a_continued_session_keep_their_order` |
| [x] | No network for a moment in the middle of a live session: the session keeps trying twice a second for 20 s (`reconnect_for`) and keeps the audio; the upstream session that works again gets all of it. Live through a proxy that cuts both tunnels and lets none be opened for 4 s, 5 s into 22 s of speech: all 44 words, three runs | E `live_session_waits_out_a_moment_without_network`, `live_session_gives_up_when_the_network_stays_away`; L `live_session_survives_four_seconds_without_network` |
| [x] | The browser's connection to the relay lost in mid-dictation: both browser clients go on in a new relay session (text shown stays, audio beyond the last result's position sent again, 20 s of trying); the relay's partial records carry `audio_seconds` for it. Chrome, live: connections cut 5 s into the recording, four runs, all 22 words each time, two connections to the relay | relay `live_dictation_in_chrome_survives_a_lost_relay_connection` (browser.rs), `reconnection_logic_in_node`, `discourse_client_has_the_relay_clients_reconnection` (clients.rs) |
| [x] | Results that stop coming while the connections stay open (seen live once: no result for 86 s of a 330 s run, 171 of 660 words lost): after 10 s without progress while speech is sent, a new upstream session takes over from the audio not covered; late results of the stalled one are not used; quiet audio never counts. Live through a proxy that mutes the open tunnels 5 s into 22 s of speech: all 44 words | E `live_session_whose_results_stop_is_taken_over`, `finish_does_not_wait_for_a_stalled_upstream_session`; L `live_session_survives_results_that_stop` |
| [x] | A connection lost after results had begun: what was shown stays, a new upstream session takes the audio no result had covered, `write`, `try_write` and `finish` succeed; with retries or continuation off the failed connection's error is returned (a new session that fails as well: two rows up). Live: both tunnels cut 5 s into the JFK recording at recording speed, six runs, each returned all 22 words (one heard differently where the new session began: "watch your country") | E `live_session_goes_on_after_its_upstream_session_is_lost`, `live_session_lost_before_finish_is_finished_by_a_new_one`, `try_write_after_a_lost_upstream_session_asks_for_the_piece_again`, `lost_live_session_is_an_error_when_it_cannot_go_on`; L `live_session_survives_a_cut_connection` |
| [x] | One-word recordings: 60 % came back empty when the audio stopped right after the word; 0.5 s of silence is now sent after the last audio (35 % empty) | E `trailing_silence_follows_the_last_audio`, `no_trailing_silence_without_audio`, `trailing_silence_is_replayed_once_after_a_dropped_start`; `bench` on Speech Commands |
| [x] | 8 s of silence between two utterances: both transcribed, session stays open | L `live_long_silence_in_the_middle_of_speech` |
| [x] | Several sessions in parallel | Java `LiveTest` (4 at once); `bench` runs 8 at once |
| [x] | 60 sessions back to back (30 with retry off: 0 dropped; 30 with retry on) | L `live_many_sessions_back_to_back` |
| [x] | Audio arriving at half real-time speed (22 s for 11 s of audio) | L `live_slow_uplink_half_real_time` |
| [x] | Whole recording in one write, then finish | L `live_one_big_write_then_finish` |
| [x] | Connection dropped mid-session: before any result the session starts again and replays all audio written so far (retry cause recorded in `Capture::retried_after`); after a partial it is an error and the app keeps the partial | E `connection_lost_partway_through_a_real_time_upload_is_recovered`, `no_retry_once_a_partial_was_delivered` (offline: Google's connection cannot be cut on demand) |

## 3. Speech corpus and accuracy measurement

Recognition quality is measured, per category, as word error rate against
reference transcripts, with every transcript retained as evidence.

- [~] Corpus assembled from public, licensed recordings with reference text,
      covering as many variables as possible (so far: LibriSpeech clean and
      other, FLEURS, EdAcc, Speech Commands, and 32 generated conditions of
      a 200-clip subset; `scripts/prepare-*.sh`, `scripts/make-variants.sh`):
  - speakers: many voices, male/female, age range
  - accents: US, UK, Australian, Indian, non-native English
  - speed: slow, normal, fast
  - length: single words, short commands, sentences, paragraphs, minutes
  - content: conversation, read prose, numbers, dates, times, money,
    addresses, emails/URLs, names, acronyms, technical terms, questions,
    contractions, slang and informal speech, filler words, spelled letters
  - audio conditions: clean, quiet, loud/clipped, background noise, music,
    reverb, phone-quality (8 kHz upsampled), compressed (MP3/Opus artifacts)
  - variations generated from each clip: gain levels, noise mixes at several
    SNRs, speed changes
- [x] `gtscribe bench` runs a corpus live (parallel, per-clip transcripts and
      timings) and `gtscribe score` reports WER by length, speaker or tag,
      the commonest differences and the worst clips (all Rust)
- [x] Baseline on the full LibriSpeech test-clean set, live: 2,620 clips,
      40 speakers, 5.4 h, **6.37 % WER**, 0 failed sessions. By speaker 2.1 %
      to 11.0 %. Report and raw results in [docs/accuracy.md](docs/accuracy.md)
- [x] FLEURS en_us test (read Wikipedia sentences): 647 clips, **9.85 %
      WER**, 0 failures
- [x] EdAcc test (conversation, 16 accent groups): 1,373 segments, **33.6 %
      WER**, two thirds of it words left out (fillers, repeats, false
      starts that the references keep); 8 long segments failed and exposed
      a client limit, fixed (section 2 and docs/reliability.md)
- [x] Speech Commands (single words, 1,022 clips): 39.8 % recognized as
      sent, **65.0 %** with 0.5 s of silence after the audio; 102 no-speech
      clips all empty
- [x] Client-side improvement kept: `trailing_silence` (default 0.5 s),
      chosen from 0.3 to 3 s measured on 204 clips; no change on sentences
      (6.54 → 6.45 % on 200 LibriSpeech clips)
- [x] Volume from +10 to −50 dB on 200 clips: flat (6.5 to 6.9 %) down to
      −40 dB, 9.3 % at −50 dB; amplifying the −50 dB files by 44 dB before
      sending gives 7.2 %. Not done automatically (a live stream would need
      the gain before the speech is heard); documented for applications
- [x] Noise, second talker, speed, telephone, codecs, echo: 24 conditions
      of the same 200 clips (4,800 sessions, 1 failed). Within a point of
      clean: telephone band, MP3 32k, Opus 12k, light echo, 8-bit, noise
      20 dB down (GSM, MP3 16k, Opus 6k: two to four points). Hard: second talker (19.6 % at −10 dB,
      84 % equally loud), noise as loud as speech (23 to 27 %), heavy echo
      (44 %), double speed (67 %). Table in docs/accuracy.md
- [x] LibriSpeech test-other: 2,581 clips, **14.55 % WER** (1 session failed
      on the development machine's proxy)
- [x] Chunk size measured against the baseline: 100, 50 and 20 ms chunks
      in real time give the same words (5.35 % on 65 clips) and the same
      number of partials (docs/performance.md)
- [x] Locale is honoured, probed live with the same English clip: `en_US`
      exact; `en_GB` and `en_AU` differ by one word; `en_IN` drops several;
      `es_ES` returns Spanish words; `fr_FR` returns nothing; an unknown
      locale (`xx_XX`) behaves like `en_US`
- [x] Accents under their own locale, live, EdAcc conversation: Scottish
      English 35.4 % → 33.0 % with `en_GB`, US English 35.5 % → 33.7 %
      with `en_GB`, Indian English 22.6 % → 68.2 % with `en_IN` (half the
      segments come back empty): `en_IN` is not to be used for Indian
      speakers of English ([docs/accuracy.md](docs/accuracy.md))
- [x] Which locales the service accepts, probed live with 112 codes: 103
      select their own language model, about 75 languages
      ([docs/languages.md](docs/languages.md))
- [x] Yiddish tried under seven more codes (`yi`, `yi_US`, `yi_IL`, `ji`,
      `ji_IL`, `yi_Hebr`, `yid`): all return the `en_US` text, so the
      service has no Yiddish (6 December, same recording, `he_IL` and
      `de_DE` load their own models)
- [x] Accuracy per locale with speech in that language: 20 languages, 120
      FLEURS dev clips each, from 4.7 % WER (Spanish) to 23 % (Dutch);
      Arabic 10.3 % once its spelling conventions are folded (40.1 % as
      written); by characters Thai 5.3 %, Japanese 6.1 %, Cantonese 10.6 %,
      Mandarin 18.0 %; table and caveats in
      [docs/languages.md](docs/languages.md)
- [x] Hebrew (`he_IL`) measured the same way, 120 FLEURS dev clips at
      full speed: WER 30.8 %, character error rate 17.0 %, 9.2 % of the
      sentences exactly right: the weakest of the 21 by characters (all
      328 clips at recording speed: 28.5 %, 16.0 %)
- [x] Scoring for other scripts: marks that belong to a word stay inside it
      (the Hindi joining sign cut words in two); `score --plain` reads
      nothing as English ("2" was scored as "two" in every language);
      `--fold` removes spelling that is not hearing (Arabic letter forms and
      vowel marks: 40.1 → 10.3 %; Russian ё: 8.2 → 7.5 %; Hindi nukta:
      20.2 → 19.0 %); `--chars` gives the character error rate (1.7 %
      Spanish to 11.6 % Swahili). All languages rescored from the stored
      results (docs/languages.md)
- [x] Languages written without spaces run and scored by characters:
      Thai, Japanese, Cantonese, Mandarin (120 FLEURS dev clips each, no
      failures)
- [x] Scoring that sets numbers aside (`score --numbers LANG`, nine
      languages: nl de fr es pt it id tr sw): a run of digits or number
      words counts as one token on both sides; compound words are cut into
      number pieces ("vierundzwanzigsten"), articles such as "een", "ein",
      "un" stay words (`numbers::tests`). It takes 0.2 to 1.5 points off
      the WER (Dutch 23.4 → 22.2 %, Turkish 10.0 → 8.5 %); the value of a
      number is not checked
- [x] Punctuation models for languages other than English: Spanish,
      German and French (`models/punct-{es,de,fr}.bin`, 0.61 MB each;
      Tatoeba, Common Voice's Wikipedia sentences and C4 web text through
      `scripts/prepare-text-other-language.sh`, two passes of the same
      trainer). Held-out text exactly right 27.8 / 48.2 / 41.3 %. Every
      FLEURS dev recording of the three recognized live (408 / 363 / 289,
      and 68 / 59 / 48 long ones of six in a row), scored as the live
      punctuator returns it: exactly right 34.8 / 52.1 / 37.4 %, sentence
      end F1 90.6 / 93.5 / 87.1 %, long 89.1 / 84.6 / 82.4 %
      (docs/text-quality.md, "Other languages"; 6 December)
- [x] Around the model: Spanish opening question marks, the French
      no-break space before "?" (not for fr_CA), no English word lists or
      comma rules, German with its own pause weights
      (`Language::from_model`; unit tests)
- [x] In every interface: `--punctuation-model FILE` in the CLI,
      `--punctuation-model LANG=FILE` on the relay (WebSocket and POST),
      `gts_live_new_with_model` in C, `new LivePunctuation(model, locale)`
      in Java. Live: CLI at speaking speed in the three languages (single
      recordings and dictations of 64 to 98 s), relay POST in Spanish and
      German (French without a model comes back capitalized only), the C
      test program (8 new checks, model refused when cut off or not a
      model) and the Java one under `-Xcheck:jni` (4 new checks)
- [x] Live, another language across the service's session limit: a
      Spanish dictation of 275 s at speaking speed with its model, two
      upstream sessions: 545 words for the reference's 543, 23 sentence
      ends for its 29, 2.9 s of processor time, 8.3 MB
- [x] Italian, Portuguese and Dutch the same way (`models/punct-it.bin`,
      `-pt`, `-nl`; held-out text exactly right 30.7 / 25.2 / 36.1 %).
      FLEURS dev recognized live (391 / 386 / 171 recordings, 63 / 64 /
      28 long): exactly right 34.3 / 41.2 / 43.3 %, sentence end F1 85.7 /
      91.8 / 86.5 %, long 84.2 / 85.4 / 73.1 %. Dutch with gentler pause
      weights of its own, and still below its words alone on single
      utterances (46.8 %). Unit tests on every model file
      (`gtscribe-auto/tests/languages.rs`)
- [x] Polish and Russian the same way (`-pl`, `-ru`; held-out text
      exactly right 21.2 / 36.1 %). FLEURS dev recognized live (338 / 356
      recordings, 55 / 56 long): exactly right 51.5 / 41.9 %, sentence
      end F1 91.1 / 88.7 %, long 83.1 / 82.3 %; both with the gentler
      pause weights of languages that put commas by the grammar. Unit
      tests on both model files
- [x] Indonesian (`-id`; held-out exactly right 17.8 %, the least text
      of the nine). FLEURS dev live (350 recordings, 58 long): exactly
      right 34.9 %, sentence end F1 82.6 %, long 74.4 %; stray capitals
      106 → 52
- [x] Turkish (`-tr`; held-out exactly right 49.3 %). FLEURS dev live
      (335 recordings, 53 long): exactly right 34.0 %, sentence end F1
      88.9 %, long 86.4 %; almost no commas. Sentence starts get the
      dotted capital ("İstanbul", "Ilık"), and the check that formatting
      changed no word treats the Turkish i letters as one (unit tests);
      stray capitals 193 → 79, the most of any language. Without a
      model too (plain sentence capitals in the CLI and on the relay,
      `gtscribe_text::format_as` with `Capitals::of_locale`). Live: a
      recording that begins "ilk başta" through the CLI in three text
      modes and the relay with and without the model, "İlk başta" in all
- [x] Ukrainian (`-uk`; held-out exactly right 26.1 %). FLEURS dev live
      (325 recordings, 53 long): exactly right 40.9 %, sentence end F1
      91.7 %, long 77.4 %; the German pause weights; stray capitals
      73 → 39
- [x] Vietnamese (`-vi`; held-out exactly right 14.4 %, the weakest).
      FLEURS dev live (360 recordings, 57 long): exactly right 35.3 %,
      sentence end F1 84.1 % (90.2 % from the words alone: pauses cost
      here), long 71.5 % (33.2 %); the German pause weights; stray
      capitals 139 → 82
- [x] Korean (`-ko`; held-out exactly right 23.4 %). FLEURS dev live
      (226 recordings, 37 long): exactly right 45.1 %, sentence end F1
      87.1 %, long 89.7 %; almost no commas; pauses add nothing
- [x] Marks of other scripts: the danda (Hindi) and the Arabic comma,
      semicolon and question mark are read as the plain marks in
      training text and references, the vowel signs of Indic scripts
      belong to their word, and `Language` writes the script's marks as
      the last output step (not in numbers or web addresses). Tests:
      offline and live punctuator with `hi_IN` and `ar-EG`
- [x] Hindi (`-hi`; 1.4 million sentences of text, most of them from
      eight files of C4's training part; held-out exactly right 34.6 %,
      sentence end F1 83.7 %, comma 77 % / 17 %). FLEURS dev live (236
      recordings, 21 long): exactly right 37.3 %, sentence end F1 91.1 %
      (91.7 % from the words alone), long 80.2 % (73.1 %); few commas
      (76 % / 12 %); the German pause weights. With the first model,
      trained on 240,000 sentences: 90.3 % and 78.3 % (figures first
      given here, 91.0 % and 82.3 %, came from evaluation files with the
      pauses placed 0.4 s late, rebuilt since). A word table four times
      the size (1.8 MB): held-out 84.9 %, live 91.0 % and 81.7 %; not
      worth three times the size here. Live through the
      CLI: a long recording of six sentences came out with five dandas
- [x] Hebrew (`-he`; 1.4 million sentences, most of them from eight
      files of C4's training part; points taken out; a word table four
      times the usual size, 1.8 MB, since Hebrew joins its prefixes to
      the word: held-out exactly right 22.6 %, sentence end F1 72.1 %
      against 21.4 % and 69.6 % with the usual one, comma 68 % / 10 %).
      FLEURS dev live (326 recordings): exactly right 32.2 %, sentence
      end F1 88.5 % (89.2 % with the usual table), next to no commas
      (54 % / 10 %); the English pause weights. Long (24 of six
      sentences): 77.6 % (73.0 % with the usual table), on text with 38 % of its words missing: a third of the Hebrew
      recordings are 45 dB quieter than the rest, and joined after a loud
      one they are left out (48.5 % → 37.5 % word error rate through the
      leveller). Live
      through the CLI under `he-IL` and `iw-IL`
- [x] Arabic (`-ar`; 1.3 million sentences; vowel marks taken out;
      held-out exactly right 19.9 %, sentence end F1 66.7 %). The
      recognizer's Egyptian spelling ("الساعه الان" for "الساعة الآن") is
      the same word to the model (`recurrent::spelled`; the Hindi nukta
      likewise). FLEURS dev live (294 recordings, 24 long): sentence end
      F1 85.3 % and 79.0 % with the Dutch pause weights (90.9 % and
      48.5 % from the words alone: its readers stop inside sentences,
      and the words say little in a long dictation; 81.3 % and 79.7 %
      with the English ones), commas 64 % / 13 %. (First given as 82.5 %
      and 77.0 %, then 84.5 % and 78.7 %: from evaluation files with the
      pauses placed 0.4 s late, then from an evaluation program built
      before the spelling fold that the model was trained with.) A word
      table four times the size, as for Hebrew: 84.3 % and 77.4 %, not
      taken
      Live through the CLI: a long recording of six sentences, every
      sentence end found and one too many, the comma written "،"
- [x] Arabic, Hindi and Hebrew through the relay, live: `POST
      /transcribe?locale=ar_EG` (and `hi_IN`, `he_IL`) with
      `--punctuation-model ar=... hi=... he=...` returns the text with
      the marks of each script
- [x] Swahili trained and left out: 25,000 sentences of text are too
      few (sentence end F1 58 % in long dictations)
- [x] What the voice does at a pause, besides its length: loudness of
      the speech before it against the speaker's median, and pitch after
      it against before it (`PauseDetector` cues, `LivePunctuator::cue_at`;
      CLI, relay, C, Java, .NET). Fitted on half the readers of the long
      LibriSpeech set, scored on the other half: sentence end F1 60.3 →
      63.4 % and 66.6 → 68.1 %; single sentences 88.5 → 88.7 % and FLEURS
      85.6 → 85.8 %. The detector's cues equal the measurement script's
      to the third decimal (unit test on the test recording, fed in three
      piece sizes); the test recording's text is unchanged, live. End to
      end, live through the CLI at speaking speed, 60 long recordings of
      the readers not fitted on, the build before against the build with
      it: sentence end F1 54.3 → 60.0 %, commas 44.3 → 45.0 %. Cost: a
      70 s recording as live input with punctuation took 620–710 ms of
      CPU before and 670–730 ms with it (two runs each), peak memory the
      same (10.7 MB). Full `ci-local.sh --live` passed with it (`c8ff54b`)
- [x] Stronger sentence-end weights, taken once spontaneous speech was
      measured (6 December, later): the end gains 6/s from 0.4 s to 1.35 s
      (was 4/s from 0.3 s to 2.0 s). With the voice cue: long read
      dictation 63.4 → 66.4 % and 68.1 → 71.0 % (readers not fitted on),
      832 earnings-call stretches 54.4 → 55.9 % at the same precision
      (72.9 / 72.8 %), single sentences 88.7 → 88.5 % (LibriSpeech), 85.8
      → 85.9 % (FLEURS), 89.9 → 89.5 % (VoxPopuli). The test recording
      now reads "And so my fellow Americans. Ask not. What your country
      can do for you. Ask what you can do for your country.": its pauses
      of 1.16 s and 1.12 s inside the sentence are rhetorical; the tests
      that pinned its comma accept either mark. Earlier the same day:
- [x] Tried and not adopted at first (6 December): stronger sentence-end weights
      together with the voice cue. 6/s from 0.3 to 1.25 s: long dictation
      of unseen readers 63.4 → 69.7 % and 68.1 → 74.3 %, single sentences
      88.7 → 87.6 % and 85.8 → 85.7 %; live through the CLI, 60 long
      recordings 60.0 → 64.2 %, and of 200 single LibriSpeech sentences
      39 instead of 32 broken by a false sentence end (FLEURS 32 and
      32). 6/s from 0.4 to 1.35 s: 66.4 % and 71.0 % long, 88.5 % and
      85.9 % single. Both turn the test recording's pauses of 1.16 s
      after "Americans" and 1.12 s after "ask not" into sentence ends
      ("And so my fellow Americans. Ask not. What your country ..."): in
      read speech a pause of more than a second is nearly always a
      sentence end, but people dictating stop in the middle of a
      sentence to think, and there is no punctuated spontaneous
      dictation here to measure that on. Kept as it was
- [x] Tried and not adopted (6 December): a second cue for commas at
      pauses of 0.15 to 0.5 s, where the pitch after the pause also tells
      a comma from no mark (AUC 0.68; pause length 0.75). Fitted on half
      the readers, comma F1 on the other half 45.1 → 45.4 % and 47.3 →
      48.1 %, sentence ends 63.2 → 63.1 % and 68.4 → 68.5 %: under a
      point, for pitch tracking at every short pause
- [x] Tried and not adopted (6 December): each pause measured against
      the speaker's own median pause in the recording, since readers
      differ in how long they stop. Sentence end F1 on the 299 long
      LibriSpeech recordings 62.7 % (63.8 % without), FLEURS long 60.7 %
      (61.1 %), single recordings +0.6 and +1.0; with a square root of
      the ratio 62.9 / 61.1 / +0.6 / +0.9. Where long dictation loses its
      sentence ends is a comma at a long pause: pauses of 0.8 s or more
      precede a sentence end in 56 % of cases and a comma in 19 %, yet
      the comma logit is the larger one up to 1.2 s. Stronger end weights
      move the balance (end 6/s to 1.25 s: long 70.3 %, single 86.9 %
      against 88.5 %); the choice between the two stands as before
- [x] Tried and not adopted: a model that takes the pause after each word
      as an input (format `GTSPUNR3`, `nn --pauses [--hesitation K]`,
      pauses drawn from the lengths measured in long dictation). Long
      LibriSpeech recordings 76.3 % sentence end F1 against 63.8 %, single
      utterances 83.4 % against 88.5 %, JFK with full stops at both of its
      rhetorical pauses; with hesitations drawn four times as often 73.9 /
      84.3 % and one of the two. The same trade as the weights, on the
      same line (docs/text-quality.md)
- [x] Found with the Polish model: every text mode gave the word "i" a
      capital, as the English pronoun, in any language ("dobrze I
      wszyscy", "spegnere I condizionatori"). `format_other_language`
      leaves it; used for another language by its model's steps, by the
      CLI and the relay from the session's locale, and as format mode 4
      in C and Java. The CLI with `--text-mode auto` and no model for the
      locale no longer runs the English model over the text ("rimanere
      in Casa ... del, rubinetto") and capitalizes sentence starts
      instead. Unit tests in the text and formatter crates, checks in the
      C and Java test programs, live through the CLI and the relay in
      Italian
- [x] Stray capitals in other languages: the recognizer capitalizes 1.3
      to 1.7 % of the words inside Italian, Portuguese, Dutch, Polish and
      Russian sentences. The language files now carry the words their
      language all but never capitalizes there (`case-words lower-any`,
      `language-file`; format `GTSLANG1`, model first), and such capitals
      are undone: 508 → 245 on the FLEURS results of those five, 57 → 49
      in Spanish and French, 20 more of the reference's own capitals lost
      in all. Not for German (nothing gained, nouns lost). Tests: a
      Polish sentence the recognizer produced, names kept, German nouns
      kept, damaged files refused, the model alone still read
- [x] Live punctuation in .NET, English and from a model file
      (`LivePunctuation`: `Partial`, `Partial(text, audioSeconds)`,
      `Audio`, `Finish`; format modes 4 and 5). `LiveTest` on Linux with
      the .NET 8 SDK, live: 44 of 44, among them a paced session whose
      partials are punctuated by audio position ("And so my fellow
      Americans, ask not what your country can do for you. Ask what you
      can do for your country."), the Spanish model file, a cut-off
      model refused, use after dispose. `ci-local.sh` builds and runs it
      where `dotnet` is installed: the full `ci-local.sh --live` passed
      with it on 6 December (after the level meter fix, `e321fa7`)

## 4. Automatic punctuation and grammar

Local, after recognition. Target: lowest measured error on the corpus, with
recognized words never changed by punctuation.

Must run on low-end phones and old desktops, so it is tiered:

- **Default:** a small model built for this project (budget 2 MB, a few
  milliseconds per sentence), in Rust with no runtime dependency.
- **Optional:** a large transformer model for capable devices and for the
  relay server, loaded only when the application asks for it.

- [x] Small punctuation model (`gtscribe-punct`), trained by a Rust trainer:
      three linear classifiers (sentence end, question, comma), **0.79 MB**,
      about **2 microseconds per word**, no dependencies. First trained on
      2.0 M Tatoeba sentences (on Tatoeba-style held-out text: period F1
      85.6 %, question 72.8 %, comma 46.1 %), which turned out not to carry
      over to dialogue and other text (comma F1 23 %, sentence end 72 %).
      Words are never changed (3,000 random inputs). Wired into the CLI as
      `--text-mode auto` and verified live
- [x] Retrained on conversational and read-aloud text (Schema-Guided
      Dialogue, Taskmaster, Topical-Chat, Common Voice sentences), starting
      from the Tatoeba weights (`--init`): better on both test sets. Category
      set 68 → 73 % exact, comma recall 27 → 47 % at precision 60 → 72 %;
      41,524 held-out utterances 23.5 → 36.5 % exact, comma F1 23 → 40 %,
      sentence end F1 72 → 82 %, question F1 59 → 74 %. Partials still never
      retract a mark; marks shown in partials that the final result
      contradicts went from 10 to 13 % (LibriSpeech). On every text source
      (CI run 47414288581, 85,493 utterances, including TinyStories and C4
      web text that it never trained on): 31.1 % exact, sentence end F1
      77.2 %, comma F1 32.4 %; web text and older novels are the hardest.
      Details and the variants tried in [docs/text-quality.md](docs/text-quality.md)
- [~] Commas: with the recurrent model 94 % precision and 76 % recall on
      the category set, 62.6 % and 35.1 % on held-out text (the linear
      model: 82 % / 73 % and 62.1 % / 28.1 %): still few on running text
- [x] Comma lean (6 December): a comma where no sentence end was chosen
      gets +0.75 on its logit in English, sentence ends untouched. Comma F1
      on speech recognized live: LibriSpeech 48.7 → 53.0 %, long dictation
      46.8 → 49.1 %, parliament 44.7 → 45.4 %, earnings calls 34.2 →
      40.1 %. Each other language has its own, measured the same way (up
      to +19 points; German and Ukrainian keep 0). On the preview relay
- [~] Commas taught by the large model (6 December): its commas added
      where ours put none would reach 61.1 / 56.6 / 55.0 / 47.4 % comma F1
      on the same four sets. Not shipped: our models stay the default.
      Instead the large model labels the training text (`teach.rs`, the
      `teach` workflow); our model is being trained on it
- [~] Training at scale (6 December): the large models run on an NVIDIA
      GPU through ONNX Runtime (`gtscribe-punct-large` feature `gpu`,
      `teach --gpu`), 11,600 lines a second against about 30 on one CPU
      core, labels the same as on the CPU for 2,993 of 3,000 lines. The
      whole English training text (10 million lines) is taught; the
      47-language model of the same kind (`--config`) teaches 14 of the 16
      other languages (not Hebrew or Vietnamese). One more pass of the
      shipped English model over 1.6 million taught lines was not better
      than the shipped model on live speech (it also moved its sentence
      ends); models trained from the start on all of it, at four sizes,
      are next. More speech to measure and fit on: LibriSpeech-PC
      train-clean-100, VoxPopuli in English, German, French, Spanish,
      Italian, Polish and Dutch, and all of Earnings-22, recognized live
- [x] The weight a pause gives a comma measured again with the recurrent
      model on two kinds of live clips (400 LibriSpeech, 647 FLEURS
      recognized live on 5 December): 16 per second, fitted for the linear
      model, wrote more wrong commas than right ones; 6 is the default now
      (about half right on both sets; docs/text-quality.md)
- [x] `gtscribe-tools pause-levels`: pause clips from any manifest of PCM
      recordings with punctuated references (run on FLEURS)
- [x] The service's own pauses (gaps between the segments of a result)
      measured as a punctuation signal: 374 gaps in 48,361 words; sentence
      end F1 73.3 → 75.6 %, comma F1 13.5 → 15.7 % on the held-out half.
      Too small, and it cost a correct sentence end on JFK: not used by the
      formatter (docs/text-quality.md)
- [x] Pauses matched to words by their place in the audio
      (`LivePunctuator::pause_at`, `partial_at`; the service's audio
      position of each partial), so recordings sent faster than they play
      are punctuated with their pauses too. Measured: the service sends
      the same partials with the same positions at full speed as in real
      time (27.9 per utterance); 400 LibriSpeech utterances at full speed,
      held-out half: comma F1 12.5 → 47.2 %, sentence end F1 73.0 → 83.3 %,
      exactly right 24.0 → 26.5 % (`pause-clips ... reach`, slack -0.2 s
      best of -0.3 to 0.1). In the CLI (`--text-mode auto`, files at any
      speed and stdin) and the relay (WebSocket at any speed, POST). JFK
      gives the same punctuated text at full speed and at speaking speed
- [x] The same in C (`gts_session_audio_seconds`, `gts_live_partial_at`)
      and Java (`Session.audioSeconds()`, `LivePunctuation.partial(text,
      audioSeconds)`); the older calls without a position keep working as
      before. Live in both: the whole JFK recording written to a session at
      once still gets "Americans, ask not, what ... you. Ask what ..."
      (partials reach up to 10.46 s into the audio). The Android sample
      uses it (compiled). .NET: `Session.AudioSeconds` written, first
      Windows run pending
- [x] A comma rule before "and", "but", "so", "or" measured and not built:
      on all held-out sources no context (conjunction, next word, length of
      the clause before) has a comma in more than 46 % of the places the
      model leaves empty, so a rule would cost precision
      (docs/text-quality.md)
- [x] Questions inside statements (`gtscribe_punct::embedded_questions`, a
      rule applied after the model): "I am not sure. Which one is better?"
      and "Tell me what you think?" become one statement each; anything in
      question order, said to "you", with a tag, or after a pause is left
      alone. JFK from text alone: "And so my fellow Americans ask not what
      your country can do for you. Ask what you can do for your country."
      Category set sentence ends 81 → 82 %, question precision 89 → 91 %;
      all held-out sources question F1 70.4 → 70.6 %, exact 32.8 → 32.9 %.
      200,000 random arrangements of its own vocabulary never panic
- [x] Commas in plain lists (`gtscribe_punct::list_commas`, a rule applied
      after the model): list category 1 of 11 → 10 of 11, category set 73 →
      79 % exact. The rule was written with those cases in view; on the
      85,493 held-out utterances comma precision 60.5 → 60.7 %, recall
      22.1 → 22.3 %
- [x] Use pauses between words from live partial timing as a sentence-end
      signal (not available to text-only models). Data: the `pauses`
      workflow sends LibriSpeech utterances with punctuated references
      (LibriSpeech-PC) at recording speed and records every partial with
      its time (`bench --partials`) and the audio level every 20 ms.
      `PauseDetector`, `LivePunctuator::pause` and fitted `PauseWeights`:
      on 200 held-out live utterances (run 47417318134) sentence end F1
      70.5 → 81.0 %, comma F1 11.7 → 41.3 %, exact 22.5 → 27.5 %. The CLI
      runs the detector in auto mode (stdin or `--paced`). The relay does
      with `--punctuate` when audio arrives as it is spoken (live test
      `live_punctuation_uses_pauses_when_audio_arrives_as_spoken`: comma
      after "Americans" on JFK). C: `gts_live_audio`; Java:
      `LivePunctuation.audio`; both checked in their test programs with a
      synthetic pause and a control without it; the Android sample app
      feeds its microphone audio (builds; not run on a device)
- [x] Punctuation test set by category (statements, questions, lists,
      numbers, names, slang, contractions, fragments): the 154 cases in 16
      categories of `tests/fixtures/punctuation-cases.tsv`, results in
      `docs/text-quality.md`
- [~] Capitals: the recognizer's stray capitals inside sentences are the
      bigger problem. `fix_capitals` lowers them from corpus word lists:
      with the longer list 2.78 → 1.37 % of words on 2,017 LibriSpeech
      transcripts recognized on 5 December (missing 1.27 → 1.32 %), 2.18 →
      1.22 % on FLEURS. What is left are words that are names as often as
      not ("Earth", "Army", "Rose", "Grace")
- [x] The list of words not capitalized inside a sentence made again
      from all eight text sources (21,346 → 39,695 words; months and days
      kept off it): wrong capitals on speech recognized live 415 → 358
      (FLEURS, 12,082 words) and 253 → 205 (LibriSpeech, 7,235 words);
      0.50 % of the words of correctly written text changed (0.24 %);
      library 0.09 MB larger (docs/text-quality.md)
- [~] Large model candidate (`punctuation_fullstop_truecase_english`, Apache
      2.0, 209 MB): runs in Rust (pure-Rust ONNX runtime). Scored on CI
      (run 47415921322) on the first 2,000 utterances of every source:
      32.5 % exact against 30.9 % for the built-in model, sentence end F1
      82.6 against 76.9 %, comma F1 55.1 against 31.5 %; category set 81 %
      exact against 73 %. 430 MB peak memory (5.5 GB before one plan
      served every input length) and about 17 ms per utterance. Since 5
      December the built-in model is ahead of it on all of these but commas
      (37.6 % exact, sentence end F1 84.8 %, comma F1 44.7 %, category set
      87 %). Our own models stay the default; the large one is used as a
      teacher for their commas (`examples/teach.rs`)

- [x] Deterministic formatter in Rust (`gtscribe-text`): capitalization,
      pronoun "I", spoken commands, literal-word prefix, protected spans
      (inline code, URLs, emails, decimals), abbreviations. Matches 1,930
      reference vectors from 386 inputs; 20,000 random inputs never panic;
      formatting without commands never changes the word sequence.
      Two deliberate differences from the reference, both documented in the
      tests: combining marks stay inside their word, and letters whose
      capital is several characters (ß) are left alone.
- [x] Formatter and automatic punctuation available in the CLI
      (`--text-mode`), C (`gts_format`) and Java (`Gtscribe.format`);
      each verified by its live test
- [x] Punctuation model in Rust: sherpa-onnx (C++) dropped for the
      Rust-only rule; the large model runs on a pure-Rust ONNX runtime, and
      our own models are Rust end to end
- [x] Punctuation test set: statements, questions, exclamations, lists,
      quotes, abbreviations (`i.e.`, `e.g.`, `Dr.`), numbers, run-ons,
      fragments, slang, contractions; scored per mark (precision/recall).
      176 cases, every category above included (6 December: 8
      exclamations, 6 quotes, 8 abbreviations). Abbreviations all right
      (a title's full stop no longer counts as a sentence end, in training
      text too); exclamations 7 of 8; quotes 1 of 6: the comma before
      quoted speech ("She said, "I'll call"") is missed
- [x] Compare candidate models and pick by score, not by assumption: on
      the same 16,000 held-out utterances the linear model 30.9 % exactly
      right, the large one 32.5 %, the recurrent one 37.6 % (sentence end
      F1 76.9 / 82.6 / 84.8 %, comma F1 31.5 / 55.1 / 44.7 %); on 2,017
      live clips linear 26.5 %, recurrent 30.9 %; each stage of training
      scored the same way before it was built in or dropped
- [x] Grammar correction in pure Rust (`crates/gtscribe-grammar`, no model,
      no data files): only certain fixes are applied, ambiguous ones are
      left alone. 296/296 rows of `tests/fixtures/grammar-cases.tsv` (159
      fixed, 122 correct and 15 ambiguous sentences unchanged); see
      `docs/grammar.md`
- [x] `--grammar` in the CLI and `auto_format_corrected` in `gtscribe-auto`
- [x] Cleanup, off unless asked for (`gtscribe_grammar::clean`, `--clean`,
      `clean=1`, `gts_clean` and the other bindings): stutters, restarts and
      "you know" or "I mean" as fillers left out of the final text. Against
      an open-weight model asked to do the same on 5,862 Earnings-22 clips,
      on the calls held out: 80 % of the words it leaves out are the model's,
      and it finds 60 % of the model's; most disagreements are the model's
      own inconsistencies ([docs/grammar.md](docs/grammar.md#cleanup)). On
      the public preview, with the words left out shown struck through
- [x] Grammar on unseen text: 2,620 real LibriSpeech transcripts (52,400
      words): 1 line changed, correctly; the 3 wrong changes of the first
      version were fixed and added as cases
- [x] Grammar on conversational transcripts: 1,373 EdAcc transcripts
      (16,864 words), 58 lines changed, none wrongly in English (3 wrong
      "a" to "an" changes at speech restarts found and fixed first)
- [x] Grammar compared with other checkers: LanguageTool 6.8 (grammar
      rules alone, and with its spelling and repetition rules), every
      first suggestion applied ([docs/grammar.md](docs/grammar.md)). Case
      file: gtscribe 159/159 fixed, 0 of 137 correct or ambiguous rows
      changed; LanguageTool 73 or 130 fixed, 16 or 25 changed. 2,620
      LibriSpeech transcripts: gtscribe changes 1 line, LanguageTool 91
      (72 of them away from the book's text) or 343. 981 EdAcc
      transcripts: besides repeated words, gtscribe 5 lines (none
      wrong), LanguageTool 82 or 142 (55 or 77 away from what was said)
- [x] Grammar in the C (`GTS_FORMAT_AUTO_GRAMMAR`), Java
      (`FORMAT_AUTO_GRAMMAR`) and relay (`--grammar`) interfaces: all three
      checked (C and Java in their live test programs on Linux, relay in
      unit tests)
- [x] Incremental punctuation for partials without flicker
      (`gtscribe_auto::LivePunctuator`: marks wait for four following words
      and are not taken back while the words stay). Retractions on 52,400
      simulated partials: 50,970 → 0; on the real JFK partials: 21 → 0
      (`docs/text-quality.md`). Used by the relay (`--punctuate`) and the
      CLI (`--text-mode auto`); relay test
      `punctuated_partials_settle_instead_of_flickering`
- [x] Long dictation: punctuating a partial result cost more the longer
      the text (1.6 ms at 500 words, 19.7 ms at 4,000). The beginning, up
      to a sentence end 48 words behind the newest, is now left alone:
      0.4 to 1.1 ms at every length up to 8,000 words, and no mark taken
      back in the simulated sequences, as before. Unit tests
      (`the_beginning_of_a_long_dictation_is_left_alone_and_nothing_changes_for_the_reader`,
      `a_change_in_the_part_left_alone_is_followed`,
      `pauses_survive_the_part_left_alone`); `examples/long.rs` measures it
- [x] Settling punctuation for partials in the C (`gts_live_new`,
      `gts_live_partial`, `gts_live_finish`, `gts_live_free`) and Java
      (`Gtscribe.LivePunctuation`) interfaces; the Android sample app uses
      it. Run offline here (C unit tests and a C program on the static
      library; Java under `-Xcheck:jni`); the checks in both live test
      programs pass on Linux
- [x] Numbers written with `.`, `,` or `:` (`3.50`, `3,000`, `6:00`) no
      longer make a transcript count as already punctuated (17 of the 2,620
      LibriSpeech transcripts were only capitalized because of one);
      `numbers_with_commas_or_colons_are_not_punctuation`
- [x] Results committed (`docs/text-quality.md`): small model, 154 cases,
      68% exactly right, sentence ends 94% precision / 91% recall, question
      marks 93 / 83, commas 60 / 27. Weak on commas, lists, long dictation
      and slang
- [x] A model that reads the whole utterance (`gtscribe_punct::recurrent`:
      two recurrent layers over hashed word and suffix vectors, a byte per
      weight, 0.61 MB; trained in Rust by `examples/nn.rs` with
      checkpoints) is the built-in model since 5 December. Verified: the
      gradients against loss differences, the written model against the
      trainer, loading, damaged files, prediction from a word on, pauses
      (unit tests, `nn --check`); a stopped and resumed two-thread run
      writes the same model file. One pass over 1.37 million utterances
      against the linear model it replaced: held-out exactly right 38.8 %
      against 35.4 %, sentence end F1 86.0 % against 81.2 %, comma 62.6 % /
      35.1 % against 62.1 % / 28.1 %, ahead on each of the five sources;
      category set 86 % against 79 %; live clips with pauses 29.8 % against
      24.5 % exactly right (LibriSpeech) and 32.3 % against 20.6 %
      (FLEURS); no mark taken back in partial results; 35 microseconds per
      word against 2.3; library 0.15 MB smaller (docs/text-quality.md).
      The linear model is kept as `model/en-linear.bin`
- [x] Found and fixed: a continued live session could show the new
      upstream session's first words in place of the old one's until the
      final result, when that result came before the session had noted the
      change (two edge tests failed now and then on a loaded machine: 20 of
      300 runs before, 0 of 200 after; live: 66 s in four upstream
      sessions, 132 of 132 words, no partial result shorter than the one
      before; docs/reliability.md)
- [x] Everything run again with the model and rules as they are at the end
      of 5 December (Linux x86-64): `scripts/ci-local.sh` all checks; live
      against the service: the library's 20 tests, the relay's 9, the
      browser clients' 6 in Chrome, the command line's, C's and Java's 9;
      a 20-minute and two 330 s real-time dictations
- [~] The recurrent model timed on ARM and on a phone. ARM64 (GitHub's
      `ubuntu-24.04-arm`, Arm Neoverse N2, 4 cores; run 47711607212): 35.5
      microseconds per word on the 49 test cases (1,132 words); a whole
      JFK session 4.5 MB peak memory, 40 ms of CPU for the 11 s recording
      sent at speaking speed, 6.3 MB with punctuation and grammar. All
      local checks pass there, live. A phone: still to do
- [x] Trained on with a wider mix (web text, novels and stories added,
      722,000 utterances) and built in: live clips with pauses 31.2 %
      exactly right (29.8 %) on LibriSpeech and 33.1 % (32.3 %) on FLEURS,
      sentence end F1 93.0 % and 87.8 % (91.5 %, 85.6 %); held-out stories
      54.2 % (35.6 %), web text 17.5 % (16.1 %); task dialogue two points
      lower (docs/text-quality.md)
- [x] Found and fixed: after one measured pause, a speaker who then
      dictates without a break got no sentence ends (every later gap
      counted as "no pause"). The lack of a pause now counts only within
      24 words of a measured one; live clip scores unchanged; unit test.
      Also measured and not adopted: a weaker no-pause weight, never
      turning a sentence end into a comma at a pause, and applying the
      rule only to speakers who pause often (docs/text-quality.md)
- [x] 40 FLEURS sentences live in real time, before and after the wider
      model: sentence ends written 55 → 48 where the references have 44,
      the right number of sentence ends in 28 → 32 of 40, commas 33 → 43
      (references 53)
- [x] Speech without a sentence end is settled too (at a comma, or
      anywhere, after 64 words with none): found in a 20-minute live run
      (2,420 of 2,420 words, five upstream sessions, 16.1 s CPU, 9.0 MB) in
      which nothing settled; unit test; 330 s live afterwards 3.6 s CPU
- [x] Marks shown while speaking, with pauses, scored on the live clips
      (`live_accuracy --clips`): sentence end F1 92.6 % (final text 93.0 %)
      on LibriSpeech, 88.2 % (87.8 %) on FLEURS
- [x] 2,017 more LibriSpeech recordings recognized live with partial
      results (5 December) as a check on speech nothing was fitted to: the
      built-in model 30.9 % exactly right and sentence end F1 92.6 % with
      pauses, the one-pass model 29.4 % / 91.4 %, the linear model 26.5 % /
      86.1 %; stray capitals 993 → 481 in 35,707 words. Comma weight set
      to 5 on all three clip sets (31.8 % of 3,064 clips exactly right)
- [x] Two rows of the word table per word tried (`GTSPUNR2`, `nn
      --two-rows`; gradient and model checks pass), against a one-row
      model trained the same way: 38.6 % against 38.3 % on held-out text,
      no consistent difference on the three sets of live clips; the
      library reads both, the built-in model stays
- [x] A larger model tried (192 units, twice the arithmetic): the same
      training loss and score as the 128-unit one after 800,000 utterances
      (0.1391 against 0.1396; 54.5 % against 54.9 %); stopped
- [x] A third training stage tried (889,000 utterances, more dialogue
      again): better on held-out text (38.4 % against 37.6 %), not on the
      live clips (30.2 % against 31.2 %, 31.8 % against 33.2 %); not built in
- [x] A second training pass tried: a third of the way through it is not
      ahead of the one-pass model on the category set or on live clips
      (docs/text-quality.md); stopped
- [x] Marks shown in partial results that the final text then changes
      (9.1 % in long dictation since the final text keeps the settled
      beginning, below; before that:
      with the recurrent model 11.1 % for single utterances (13.2 % with
      the linear one) but 18.3 % in long dictation (14.8 %), on all 2,620
      LibriSpeech transcripts); none is taken back while speaking. Holding
      back six or eight words instead of four does not lower it (measured)
- [x] The final text of a long dictation keeps the beginning that partial
      results had settled and reads only the rest again
      (`LivePunctuator::finish`): sentence end F1 against references 66.0 %
      (63.0 % read in one piece) on novels, 76.1 % (71.9 %) on chat, 78.9 %
      (80.3 %) on read sentences, and half as many marks changed at the
      end (`live_accuracy` example; unit test)
- [x] Long dictation recognized live, which single utterances could not
      show: 299 recordings of six consecutive LibriSpeech utterances and
      106 of six FLEURS sentences (and 68 / 59 / 48 in Spanish, German and
      French). Found with them: the pause weights fitted on single
      utterances turned the sentence ends of a long dictation into commas
      (sentence end F1 41.3 % with pauses against 56.2 % from the words
      alone; 71 s of read speech came out as one sentence of 179 words).
      Now a long pause speaks for a sentence end (`PauseWeights`: end 4/s
      from 0.3 to 2 s, comma 6/s up to 0.75 s, no pause −3): long
      recordings 63.8 %, single utterances 88.5 % (91.6 % before, 86.1 %
      from the words alone). JFK live at speaking speed and at full speed:
      "And so my fellow Americans, ask not what your country can do for
      you. Ask what you can do for your country." Unit tests for the
      weights and for a dictation with two-second stops
- [x] Found on the way: the files the pause figures of 5 December were
      scored from had each pause placed with a slack of +0.2 s where the
      library uses −0.2 s, so one pause in six stood one word late. The
      library was right; the figures were not (2,017 utterances with the
      weights of that day: 40 % of commas found, not 30 %; 31.8 % exactly
      right, not 31.2 %; sentence end F1 91.6 %, not 92.5 %). Corrected in
      docs/text-quality.md; slacks of −0.2, −0.1 and 0 score the same
- [x] Spontaneous speech to measure punctuation on (6 December): 836 stretches of 16 earnings calls (Earnings-22, 11.2
      hours, real pauses from the calls' own audio) and 1,646 VoxPopuli
      parliament segments (4.6 hours), being recognized live at speaking
      speed (docs/measuring.md). All 832 call stretches (word error rate
      31.3 %, nearly all of it fillers and repeats left out): sentence end
      F1 51.6 % from the words alone, 53.9 % with the pause weights as
      they are, 55.3 % with the end gaining 6/s from 0.4 s (precision the
      same, recall 43.9 → 45.8 %), 56.0 % from 0.3 s. First 92: a pause of 0.8 s or
      more comes before a sentence end 38 % of the time, a comma 31 %,
      nothing 31 % (read books: 56 / 19 / 25 %); sentence end F1 52.0 %
      from the words alone, 56.3 % with the pause weights as they are,
      58.7 % with the end gaining 6/s from 0.4 s. Also prepared: the
      transcripts of the other 109 calls, fillers and repeated words
      taken out (36,758 lines), as training text for the English model.
      VoxPopuli, all 1,645 segments recognized live (word error rate
      13.8 %): sentence end F1 87.2 % from the words alone, 89.0 % with
      the pause weights as they are, 88.1 % and 87.0 % with the end
      gaining 6/s from 0.4 s and from 0.3 s; commas 36.2 % from the words,
      45.1 % with pauses. The English model given one more pass with the
      call transcripts in its mix: held-out text 37.1 % exactly right
      (36.8 %), VoxPopuli 88.1 % (89.0 %), long LibriSpeech readers +0.8
      and +1.5, single sentences −0.7 and −0.3: not better. The voice
      cue, fitted on read books, on VoxPopuli: 89.0 → 89.9 % (precision
      84.7 → 86.5 %), commas 45.1 → 45.4 %
- [ ] Punctuation good enough to call finished: in long read speech half
      of the sentence ends are still missed or written as commas (recall
      53 %), and a speaker's long stop in the middle of a sentence can
      get a full stop; no punctuated recordings of spontaneous dictation
      to measure on

## 5. Speed

Measured live, reported as median and worst case over repeated runs.

- [x] Time to first partial measured by `bench`/`score` (median, 90th
      percentile, max)
- [x] Lag of each partial behind the audio it covers, in real time: median
      0.09 s, 90 % within 0.12 s, longest 0.19 s (1,862 partials of 65 clips,
      4 at once; `bench --paced --partials`, `score`)
- [x] Delay from the end of real-time audio to the final result over the same
      65 clips: median 0.26 s, 90 % within 0.34 s, longest 0.51 s. It was
      0.71 s while the trailing silence was paced like the audio; the silence
      now goes out at once (`trailing_silence_is_not_paced`)
- [x] Connection set-up alone (`examples/connect_time`): through the
      development machine's proxy 0.17 to 0.20 s for the pair with full
      handshakes, median 0.19 s resumed (22 rounds); direct from GitHub
      runners 17 to 49 ms (`live_preconnect`)
- [x] Lints (`cargo clippy -D warnings` over all targets) clean and part of
      `scripts/ci-local.sh`
- [x] Baseline numbers in [docs/performance.md](docs/performance.md)
- [x] Both connections opened in parallel: first partial 0.55 s → 0.41 s
      median over 40 live sessions each
- [x] Pre-connect (`preconnect`, `gts_preconnect`, `Gtscribe.preconnect`):
      opens the next session's two connections (TCP, proxy tunnel, TLS)
      ahead of time; the next session to the same endpoint and proxy takes
      them if they are open and under 20 s old (`PRECONNECT_MAX_IDLE`),
      else connects as usual; `Capture` records `down_preconnected` and
      `up_preconnected`. Offline (`crates/gtscribe-core/tests/preconnect.rs`,
      5 tests, and E `preconnected_tls_connections_are_used`): the session
      opens no new connection, at most two are kept, connections the server
      closed are replaced, another server's are not used, a failure is
      reported and harmless, and TLS 1.3 session tickets waiting on a
      pre-opened connection do not make it look used. Live
      (run 47409778147, direct connection): every session used the
      pre-opened pair; opening it took 17–20 ms on the Windows runner and
      36–49 ms on the Android emulator, which is what a session saves (too
      little to show in whole-session times there; more over a mobile
      network or a proxy, where each handshake round trip costs more). The C
      and Java live checks passed on Windows. The Android sample pre-connects when shown and after each
      session
- [x] TLS session resumption between sessions: one shared TLS config (and
      session cache) per set of trusted roots; `Capture` records whether
      each connection resumed. Offline: TLS 1.2 and 1.3 sessions after the
      first resume both connections (E `later_sessions_resume_the_tls_session`).
      Live (`live_tls_resumption_between_sessions`, run 47409778147): on
      the Windows runner Google resumed all 10 connections after the first
      session; from the Android emulator 5 of 10 (the service does not
      always resume, perhaps depending on which front end answers)
- [x] Chunk size (20/50/100 ms) measured for latency and accuracy
      (`bench --chunk-ms`): partials are 0.12 / 0.10 / 0.09 s behind the
      audio, the final result 0.27 / 0.27 / 0.26 s after it, WER identical.
      Smaller chunks gain nothing; 100 ms stays
- [x] No per-chunk allocations: `wire::audio_frame_into` frames into one
      reused buffer (same bytes as before for 14 lengths around the points
      where a length prefix grows), the connection reuses its chunk buffer
- [x] Footprint measured live on x86-64 (remeasured after the text
      features grew it): 4.8 to 5.3 MB peak memory for the whole CLI
      process (7.0 MB with punctuation and grammar), 30 ms of CPU for an
      11 s real-time session, 3 threads
- [x] Built for size (`opt-level = "s"`, symbols stripped): the Linux C
      library went from 3.2 to 2.8 MB, back under the 3 MB budget, with the
      same 10 ms of CPU per session; Android libraries 2.6 MB (arm64-v8a)
      and 2.0 MB (armeabi-v7a)
- [~] Low-end device budgets (docs/performance.md): met on x86-64 and on
      ARM64 Linux (run 47442226527, Neoverse N2: library 2.6 MB, session
      4.3 MB at full speed and 4.1 MB in real time with 20 ms of CPU for
      11 s of audio, 6.0 MB with punctuation and grammar, punctuation 2.3
      microseconds per word); to be confirmed on a low-end ARM phone
- [x] End-of-speech detector (`SilenceDetector`): fires two seconds after
      real speech ends, never during the recording, never on silence or
      steady noise alone, works over background hiss (5 tests on the real
      fixture)
- [x] The level meter of both detectors no longer gets stuck. Seen
      live: the test recording, 25 s of digital silence, the recording
      again, in one session: the second reading came out without a mark
      ("And so my fellow Americans ask not what your country can do for
      you ask what you can do for your country."). Through the zeros the
      background level fell to nothing; the room then counted as speech,
      and since the level only moves on quiet frames, for good: no pause
      and no end of speech after it. The same happened when the room
      grew louder than three times its level. Now the room's level comes
      back with the sound after half a second of digital silence, and
      three seconds without one quiet frame set the level to the
      quietest of them (that run is not counted as speech). Live after:
      "... for your country. And so my fellow Americans. Ask not what
      your country can do for you. Ask what you can do for your
      country." Tests: pauses after 25 s of zeros as in the recording
      alone, pauses and the end of speech under a hiss that starts at
      four times the starting level. Pauses found in the 304 long
      LibriSpeech recordings change in 64 (28,073 pauses → 28,429; of 0.75 s
      or more 1,707 → 1,806), sentence end F1 63.8 → 63.6 and
      FLEURS 61.1 → 61.1
- [x] End-of-speech detection in the streaming session
      (`detect_end_of_speech`), verified live: a microphone left running
      after the 11 s recording is noticed at 12.15 s and the final text
      arrives at 12.29 s (L `live_end_of_speech_detection_stops_the_session`)
- [x] End-of-speech stop in the CLI (`--auto-stop`), relay, C and Java:
      each run live on the JFK recording (the C and Java checks use 2 s of
      quiet; the recording has a pause longer than 1 s at about 3 s)

## 6. CLI (`gtscribe`)

Verified live on Linux with the release binary, 2026-12-04:

- [x] `decode` of the saved fixture; `build-request` (353,897 bytes, correct
      prefix and end marker)
- [x] `transcribe` file unpaced (2.5 s), paced with `--times` (first partial
      at 1.46 s, final at 11.47 s), stdin pipe (24 partials)
- [x] `--timeout` on a paced file (exit 1) and on a stalled stdin pipe that
      never sends audio (exit 1 after 2 s)
- [x] Ctrl-C during a live session exits 130
- [x] Missing file, odd-length PCM (exit 1), bad arguments (exit 2)
- [x] `bench` (many clips in parallel, timings, JSONL) — several hundred
      LibriSpeech clips run live
- [x] Live via CLI on Windows (GitHub run 47399749620: file and stdin; core
      live suite 15 of 15 on `windows-latest`, direct connection)
- [x] Files in other formats are refused by name instead of being sent as
      noise: real MP3 (with and without a tag), Ogg, FLAC and M4A files made with ffmpeg
      each end with "this is an MP3 file; only WAV and raw PCM are read
      (convert it first: ffmpeg -i FILE -f wav -)"; WebM, AIFF, AU and
      non-WAV RIFF by their first bytes (`tests/audio.rs`). The relay's
      POST answers 400 with the same text
- [x] `transcribe --text`: only the final text as one plain line (as
      formatted by `--text-mode`), for shell pipelines; run live with and
      without formatting, exit 1 with the error on stderr for a missing file
- [x] WAV input (`gtscribe_core::Audio`, used by `transcribe`,
      `build-request` and `bench`; raw PCM passes through): 8, 16, 24 and
      32-bit integer, 32 and 64-bit float, A-law, mu-law; any channel count;
      4 to 384 kHz; streamed files without a size; odd chunks skipped.
      Offline: `tests/audio.rs` (exact samples at 16 kHz, each encoding,
      G.711 known values, tones at six rates within 0.4 % of the ideal,
      12 kHz in a 48 kHz file removed instead of folded to 4 kHz,
      one-byte reads identical, unreadable files say why, 3,000 damaged
      files never panic)
- [x] WAV input live: the JFK recording as 44.1 kHz stereo, 48 kHz float,
      8 kHz mu-law and A-law, 22.05 kHz 24-bit, 11.025 kHz 8-bit, 16 kHz and
      96 kHz six-channel 32-bit WAV all give the exact text; so do a WAV on
      stdin, ffmpeg's streamed WAV and an MP3 piped through ffmpeg
- [x] WAV buffers in the one-shot calls of the C, Java and .NET libraries
      (`gts_recognize`, `recognize`, `Recognize` and their details forms):
      a stereo WAV built in memory gives the exact text live in C (shared
      and static) and Java, and on Windows in C, Java and .NET (run 47471191693); an
      unreadable WAV fails with its reason
- [x] Uploads have the same 100 ms chunks through `Audio` as from a plain
      file (`reads_fill_the_buffer`; `build-request` output byte-identical,
      checked in `ci-local.sh`)
- [x] Resampler checked on wide-band speech: 357 EdAcc segments at their
      original 32 kHz score 30.0 % through `Audio`, 29.7 % through ffmpeg
      and 30.0 % with every second sample taken unfiltered (1,937 / 1,918 /
      1,941 word errors of 6,466): about as good as ffmpeg, and ordinary speech
      does not need the filter; loud sound above 8 kHz does (the Chrome
      test). Results in `docs/evidence/edacc-32k-*.jsonl`
- [x] Resampler checked on speech: 65 LibriSpeech clips as 44.1 kHz stereo
      WAV score 5.49 % WER against 5.35 % for the 16 kHz originals in the
      same hour (74 and 72 word errors of 1,347). Converting 11 s of
      44.1 kHz stereo takes 12 ms (the filter for each position between
      samples is made once and kept: 0.2 s before that); rates with no
      short cycle of positions (44,056 Hz, 47,999 Hz) are covered by the
      tone tests

## 7. Bindings

- [x] C ABI + header, shared and static library — live on Linux
      (`bindings/c/live_test.c`: 18 checks incl. one-shot, session, deadline,
      cancel, locale, text formatting and automatic punctuation,
      NULL/odd/bad-proxy errors; 2026-12-04)
- [x] Windows: native build, offline suite and release build pass on
      `windows-latest` (run 47399749620)
- [x] C ABI live on Windows: all checks passed (run 47401738185,
      `windows-latest`, direct connection)
- [x] Java binding live on Windows: run 47406704189 failed one check:
      a cancel during `finish` returned after 4.5 s (limit 3 s; code
      CANCELLED as expected). `finish` waited for the session thread, which
      was held in a socket call that closing the socket did not interrupt.
      Now `finish` waits at most 0.5 s after a cancel or the deadline and
      then returns without it (section 2). Run 47409778147: all checks
      passed, the cancel returned in 632 ms
- [x] Java binding live on Windows: all checks passed in run 47404457253
      (`windows-latest`, direct connection). The first run (47401738185)
      had two failures, both in the test: the non-ASCII check used literal
      characters, which `javac` on Windows reads in the ANSI code page (now
      Unicode escapes), and the cancel-during-finish check gave a fast
      direct connection time to return the result before the cancel (now
      the whole recording with a 100 ms cancel; it prints its outcome)
- [x] Java/Kotlin binding over JNI (`gtscribe_jni`, no Java dependencies) —
      live on a desktop JVM with `-Xcheck:jni` (`bindings/java/LiveTest.java`:
      28 checks incl. real-time session, cancel from another thread during
      finish, listener exception, locale, text formatting and automatic
      punctuation, 4 parallel recognitions; Linux, 2026-12-04). One run in
      three had the 4-parallel check fail while five other live jobs shared
      the connection; the test now prints the results so the next such
      failure can be explained
- [x] Android native builds for arm64-v8a, armeabi-v7a, x86_64 (compile and
      link with NDK r27c; about 2 MB each): run in the emulator (x86_64)
      and on a real phone (the sample app, below)
- [x] Android: live in an x86_64 emulator, API 30 (run 47399749620): CLI
      from a file and from stdin, and the core live suite 15 of 15. The job
      itself was marked failed by a stale pass-count check (fixed since);
      the job passed in full in run 47401738185
- [x] Android AAR and sample app (`android/`): both build here and on
      CI (`gtscribe-release.aar` 4.4 MB with arm64-v8a, armeabi-v7a and
      x86_64; `sample-debug.apk` 4.9 MB). Run 47406704189: installed on the
      x86_64 API 30 emulator, the app's self-test (`Gtscribe.recognize` on
      the bundled recording) PASSED in 3.9 s with the exact transcript
- [x] The sample APK (arm64, armv7, x86_64) and the AAR are kept by every
      `platforms` run as the artifact `gtscribe-android`, ready for `adb
      install` (run 47478113706: 9.9 MB)
- [x] Sample app on a real phone (microphone path), 11 December: the
      debug APK from the platforms run, dictated into the phone's
      microphone: live partials with punctuation as they came, then the
      final text, "Custom testing 1 2 3. How are you doing today? What's
      up? What's going on?", in about eight seconds
- [x] C# / .NET wrapper over the C ABI (`bindings/dotnet/Gtscribe.cs`,
      live test program `bindings/dotnet/LiveTest`): not compiled on the dev
      machine (no .NET there). Run 47440697426 on `windows-latest`: built
      with no warnings, 25 of 25 checks passed live (formatting, automatic
      punctuation, grammar, errors, one-shot, details, session, settled
      words, locale, cancel from another thread, end of speech, use after
      dispose); 26 of 26 with the WAV buffer check in run 47471191693

## 8. Web

A browser page cannot call the Google endpoint itself (cross-origin rules),
so the web path is a relay built from the same core.

- [x] `gtscribe-server`: WebSocket relay in pure Rust (own WebSocket and
      SHA-1, no dependencies). Binary PCM in, partial/final JSON out; origin
      allow-list, session limit, idle and maximum duration, optional
      sentence formatting. Offline: handshake known answers, frame codec at
      every length class, fragments, pings, masking and size errors, origin
      403, session limit 503 and slot release. **Live through a real
      WebSocket client:** real-time session (24 partials, exact final), three
      parallel clients with formatting, client disconnect releases the
      upstream session, punctuated final result with `--punctuate`
      (`crates/gtscribe-server/tests/relay.rs`)
- [x] Browser client `gtscribe.js` and the test page, **verified in real
      Chrome**: Chrome's microphone plays the JFK recording, the page captures
      and resamples it in an AudioWorklet, streams to the relay, and shows 19
      live updates and then the exact final text
      (`crates/gtscribe-server/tests/browser.rs`, Chrome driven from Rust
      over DevTools)
- [x] Language per session and by default: `gtscribe-server --locale`, and
      `/ws?locale=es_ES` (the browser client's `locale` option, the
      Discourse component's `locale` setting); punctuation and grammar only
      for English sessions. Relay tests
      `locale_per_session_and_text_options_for_english_only` (also refuses
      malformed locales) and, live,
      `live_locale_asked_by_the_client_reaches_the_service` (JFK as es_ES
      comes back as Spanish words, as en-GB nearly unchanged)
- [x] `gtscribe-server --profile FILE` (request profile and fallbacks, as in
      the CLI): run by hand against Google: a profile with `locale = es_ES`
      gives Spanish words, `/ws?locale=en_US` on the same relay the English
      transcript; a malformed or missing file ends with an error and exit 2
- [x] The fallback capture path (no AudioWorklet), in real Chrome with the
      worklet taken away: 20 live updates and the exact final text, one
      main-thread capture node created (0 in the normal run)
      (`live_dictation_in_chrome_without_audio_worklet`)
- [x] Browser capture filters before it reduces the rate
      (`makeResampler` in `gtscribe.js`, used by the worklet and the
      fallback). Before, samples were picked by straight-line interpolation,
      and sound above 8 kHz landed inside the speech band: with a warbling
      9 to 15 kHz sound added to the fake microphone, real Chrome gave "And
      stole my fellow America ASK not..." (worklet) and lost "ask not"
      altogether (fallback). Now both give the exact text
      (`live_dictation_in_chrome_with_sound_above_the_speech_band`, and
      `..._without_audio_worklet`); the two plain runs are unchanged. In
      numbers (Node, 48 / 44.1 / 96 kHz in): a 12 kHz tone comes out at
      0.0001 of full scale, 440 Hz and 3 kHz within 0.2 % of the ideal,
      the same samples whatever the block size; the worklet code of both
      clients run as a whole with a 440 Hz tone plus 12 kHz gives the
      clean tone in 802-sample messages
- [x] Pages may post recordings too: the relay answers the browser's
      OPTIONS question and marks its answers readable for origins on the
      list, and for none else (`post_from_a_page`)
- [x] `POST /transcribe[?locale=L]` on the relay: a whole recording (WAV
      of any usual kind or raw PCM) in, the final record as JSON out, with
      the relay's punctuation, grammar, origin list, session limit and
      `--max-upload-mb` (default 64). Offline
      (`post_a_recording_and_get_the_final_record`): raw and WAV bodies,
      punctuated, other language, and refusals with their reason (400 bad
      locale, unreadable WAV, half a sample; 403 origin; 411 no length; 413
      too large; 502 service failure; 405 elsewhere), and a caller that
      stalls is ended by the idle limit and one that hangs up early is
      told how much arrived, not given half a transcript
      (`post_that_stops_sending`). Live
      (`live_post_a_recording`): the JFK recording as raw PCM and as stereo
      WAV, exact words, punctuated, with confidence, in 2.0 to 2.4 s; and
      by hand with `curl --data-binary @a-44k-stereo.wav`
- [x] A recording instead of the microphone in the browser
      (`Gtscribe.transcribeFile(file, options)`; file field on the test
      page): decoded by the browser (any format it reads), mixed to one
      channel, brought to 16 kHz a second at a time, sent ahead of real
      time with back-pressure. In Node with stand-ins: 2.5 s of 44.1 kHz
      stereo gives exactly 40,000 samples in 3,200-byte messages, then
      "finish". In real Chrome, a WAV put into the page's
      file field gives the exact JFK text 2.0 s after it was chosen (the
      recording lasts 11 s), and a text file gives "this file is not audio
      the browser can read" (`live_file_in_chrome`)
- [x] The same in Firefox (`tests/firefox.rs`, driven through
      geckodriver's HTTP interface by the test itself). Firefox has no
      file-fed fake microphone, so the page's `getUserMedia` is replaced by
      a stream that plays the recording through Web Audio; capture, rate
      conversion, WebSocket and page are the real ones. Firefox 161 on
      GitHub's Linux runner with PulseAudio (run 47478113706): 19 live
      updates and the exact final text, on the AudioWorklet path, from a
      44.1 kHz context. Not runnable on the development machine: without
      an audio server Firefox never starts an AudioContext
- [x] Discourse theme component (`discourse-gtscribe/`): mic button in the
      composer, live text at the cursor, relay URL and group settings.
      Its capture code is the relay client's (same filtering resampler,
      checked identical by `tests/clients.rs`; both name the function
      inside the worklet so that a minifier cannot break the call)
- [x] Discourse component live in a real Discourse instance (Discourse
      2026.12.0-latest, development container, Chrome with the JFK
      recording as its microphone; `tests/discourse.rs`, run with
      `GTSCRIBE_DISCOURSE_URL`, `_USER` and `_PASSWORD`). The test signs in,
      points the component at its own relay through the admin API, opens a
      new topic, types "Quoting Kennedy:", dictates, stops, posts the topic
      and reads the post back. First run found a real break: Discourse's
      composer now defaults to a rich editor, where `.d-editor-input` is an
      editable div, not a text box, so every partial failed with
      `setRangeText is not a function` and nothing appeared. The component
      now writes through the toolbar event's `addText` in the rich editor
      (Markdown-escaped, the separating space as `&#32;` so Markdown keeps
      it) and keeps the text-box path for the Markdown editor. Both
      editors, live: 20 and 21 distinct partials in the composer, final
      text and posted text "Quoting Kennedy: And so my fellow Americans.
      Ask not what your country can do for you. Ask what you can do for
      your country."
- [x] Installing the component from git: Discourse reads `about.json` from
      the repository root only, so installing `main` failed on a real forum
      ("about.json does not exist"). The `discourse-component` branch holds
      the folder at its root, kept equal to it by the `discourse-branch`
      workflow; installed from GitHub into the test forum with that branch:
      no errors. Now published, only after the Discourse tests pass, to its
      own repository, `alltechdev/discourse-gtscribe` (installed with a plain
      URL, as Discourse components usually are), and to the branch
- [x] Limits per visitor for a relay open to the public:
      `--max-sessions-per-visitor`, `--minutes-per-visitor-per-hour` (a
      session is cut to the time left), `--behind-proxy` (visitors told
      apart by `X-Forwarded-For` from a proxy on this machine or a private
      address, such as a tunnel in Docker). A visitor is an IPv4 address or
      an IPv6 /64. Refused WebSocket sessions get an error record a page can
      show; `POST /transcribe` gets 429 (relay
      `one_visitor_may_hold_only_so_many_sessions_at_once`,
      `one_visitor_has_so_many_seconds_an_hour`,
      `behind_a_proxy_visitors_are_told_apart_by_forwarded_address`; unit
      `visitors_are_addresses_and_ipv6_networks`)
- [x] Public preview at https://gtscribe.alltech.dev (behind a Cloudflare
      tunnel, with the limits above). Live through the public address: JFK
      posted to `/transcribe` came back with all 22 words (confidence
      0.957); the WebSocket opens for the preview's own page and for
      jtechforums.org and is refused (403) for another origin
- [x] API documented: [docs/relay-api.md](docs/relay-api.md)
- [x] Punctuation sooner while dictating: marks on partial results wait
      for two words after them instead of four (measured on 2,620
      LibriSpeech utterances: none taken back; 17.8 % of the marks shown
      differ in the final text, against 11.1 % with four), and after 0.8 s
      of quiet following speech the relay sends the text with its last
      sentence ended, a question mark included, without waiting for the
      final result (`LivePunctuator::at_rest`; relay test
      `a_question_gets_its_mark_once_the_speaker_stops`)
- [x] Settings per session: `/ws` and `/transcribe` take `punctuate`,
      `grammar`, `format`, `auto_stop` and `steady_level` in the query
      string, over the relay's defaults; malformed values are refused with
      400 (relay `each_session_may_choose_its_own_text_settings`). The
      browser client passes them as `settings`; the relay's page has a
      language picker (23 locales) and a switch for each, kept between
      visits. The preview runs with all 17 punctuation models

## 9. CI

- [x] Since the repository is public (Actions without a minutes cap): the
      platform checks (Linux with Firefox, Windows, macOS, Android) run on
      every push and pull request that changes code; the Discourse
      component in a real, current Discourse on every change to it or the
      relay and every Monday (`discourse.yml`, `scripts/discourse-test.sh`);
      the startup-drop measurement on a direct connection (`drops.yml`).
      The ARM, canary and long-session runs that the billing cap had
      stopped were started again. First results: Discourse on the runner
      (2026.12.0-latest, run 47712122109) both editors pass, 20 and 19
      live updates in the composer, posted text exact; ARM, canary and
      drops pass. On 11 December every platform job passed live (run
      48843390482: Linux, Windows, macOS, the iPhone simulator, Android),
      with each live check run once more before a failure counts

- [x] `scripts/ci-local.sh`: offline part passes (tests, release build, CLI,
      header as C99 and C++, C test builds shared + static)
- [x] `scripts/ci-local.sh --live` end to end on a GitHub Linux runner
      (run 47401738185: offline suite, release build, live core 15 of 15,
      live CLI, live C shared and static)
- [x] The Chrome tests (dictation on both capture paths, with sound above
      the speech band, and a recording) are part of `ci-local.sh --live`
      where Chrome is installed; run 47473517659 ran all five on GitHub's
      Linux runner (passed, 112 s), with Windows, Android and ARM64
      (47473517644) green in the same round
- [x] The relay's live tests are part of `ci-local.sh --live` (16 of 16).
      Four of them had gone stale unnoticed since the final record gained
      `confidence` and partials gained punctuation; brought up to date
- [x] ARM64 Linux, native (`arm.yml`, runs when `.github/run-arm` changes;
      `ubuntu-24.04-arm`): run 47442226527 passed `ci-local.sh --live` in
      full (offline suite, release build, live core, live CLI, live C
      shared and static)
- [x] GitHub Actions `platforms.yml` (runs when `.github/run-platforms`
      changes): Linux (`ci-local.sh --live`), Windows (offline + live
      core/CLI/C/Java/.NET) and the Android emulator (live CLI, live test
      binary, sample app). All three jobs green in run 47471191693; the
      history of earlier runs follows. Run 47399749620 (Windows, Android): everything
      live passed except two wrong C checks and a stale count check in the
      workflow; both fixed. Run 47401738185: Linux and Android passed;
      Windows passed everything except two wrong Java checks (section 7),
      fixed. Run 47404457253: Linux and Windows passed in full; the
      Android job's new AAR step failed before the emulator because the
      runner's default JDK 25 is too new for Gradle 8.14 (now JDK 21).
      Run 47406704189: Linux passed in full (live core 15 of 15, C with
      profiles and fallback); Android passed in full (AAR and app built,
      live CLI, live core 15 of 15, sample app self-test); Windows passed
      everything except the Java cancel timing (section 7), fixed.
      Run 47409778147: Windows and Android passed in full (live core 17 of
      17, C and Java with pre-connect, sample app self-test); Linux stopped
      at an offline pre-connect test that read the fake server's accept
      count too early (fixed: it now waits for the count to settle).
      Run 47412923887: Linux and Windows passed in full; on Android the
      first live request failed to look up the host right after the
      emulator booted (fixed twice over: the job now waits for the
      emulator's network, and a session whose connection cannot be made
      at all is retried after a pause). Run 47414843494: Linux and Android
      passed in full (on the emulator live core 17 of 17, every TLS
      connection resumed, sample app self-test in 2,414 ms); Windows stopped
      at the new connect-retry test, because Windows itself retries a
      refused local connect for about two seconds (the test now allows
      for it; a unit test covers the retry on every platform). Run
      47417239544: Linux, Windows and Android all passed in full. Run
      47425011889: all passed again, with the CLI's auto mode at speaking
      speed checked live on Windows: "And so my fellow Americans, ask not,
      what your country can do for you? Ask what you can do for your
      country." (commas from the pauses after "Americans" and "not"). Run
      47440697426 (size-optimized build, trailing silence sent at once):
      Windows passed in full including the .NET binding (25 of 25) and
      Android passed in full; Linux stopped at the new lint step, because
      the runner's newer toolchain deprecates an atomic call used in a test
      (the call is gone, and lints from a newer toolchain are now reported
      without failing the run). Run 47471191693 (WAV input,
      the rule for questions inside statements, relay live tests in the
      script): Linux passed in full, lints clean on the runner's toolchain,
      core live 17 of 17, relay live 16 of 16, C with the WAV checks;
      Windows passed in full (C, Java and .NET each with the WAV buffer
      check), Android passed in full; ARM64 (run 47471192734) passed in
      full as well. Run 47478113706 (pauses by position, POST
      endpoint, other formats refused, Firefox): Linux passed in full with
      the Firefox step, Android passed and left the artifact
      `gtscribe-android` (sample APK and AAR, 9.9 MB), ARM64 (47478113840)
      passed; Windows stopped in the offline tests at
      `later_sessions_resume_the_tls_session`: of a session's two
      connections, opened together, one had finished its handshake before
      the other began, which then resumed. The test now allows that. Run 47556749298
      (continuation, recovery after a lost connection, silence in front
      of later sessions): Windows passed in full (with that test), Android
      passed, ARM64 (47556749290) passed; Linux failed in the live Chrome
      tests: the two that run without AudioWorklet saw no text at all in
      the page (the three with it passed; all five pass on the
      development machine with Chrome 158 on the same commit and on the
      later ones). Not explained yet: the tests now print the browser's
      version. The round after it (b6e578c) did not run: GitHub started
      no job, for a billing reason on the account. Until it runs
      again, on the development machine: `scripts/ci-local.sh --live`
      passed in full on 5 December with the recovery and stall handling
      in (offline tests, lints, C header and builds, live core with the
      two proxy tests, live relay, live Chrome 5 of 5, live CLI, live C),
      and the C and Java live tests passed against the newest libraries.
      The whole workspace with its tests type-checks for Windows and
      Android there as well (`scripts/typecheck-targets.sh`, part of the
      local run): it compiles; nothing is run.
      Again in full on the tree with the outage handling and the browser
      clients' reconnection (live core with the three proxy tests, live
      Chrome 6 of 6, Java live)

## 10. Handling changes to the undocumented API

Google can change or remove these endpoints without notice. Detect it
quickly, capture evidence, and make most fixes shippable as data.

- [x] Failure classification in the core (`Error::drift_class`):
      `http-status`, `framing`, `protobuf`, `rejected-status`,
      `no-completion` point at the service; `network`, `cancelled`, `local`
      do not
- [x] Evidence capture (`Options::capture`): the exact `/up` request, both
      HTTP statuses and both raw response bodies. Verified live: the captured
      `/down` body replays through `gtscribe decode` to the same transcript
- [x] Unused-field tracking: the decoder records every response field it
      does not use, by nesting level. Today's baseline (11 kinds) is in
      `docs/evidence/known-response-fields.txt`
- [x] `gtscribe canary`: live known-audio check. Verified live in three
      situations: healthy (exit 0), transcript differs (class
      `wrong-transcript`, exit 3), service unreachable (class `network`,
      exit 4). `--known` reports response fields not seen before
- [x] Request profile (`wire::Profile`, `Options::profile`, CLI `--profile`
      and `--locale`): locale, client values, settings integers and both
      paths as data; the default reproduces the recovered bytes exactly.
      Verified live: a profile file changing the locale changes the result
- [x] Locale exposed in the C and Java interfaces (verified live with
      `en_GB` and `en_AU`)
- [x] Full profile override (client values, settings, paths) in the C
      (`gts_options.profile`) and Java (`profile` argument) interfaces, same
      text as the CLI's `--profile`. Offline: parsing, locale precedence and
      rejection before any connection (`crates/gtscribe-ffi` unit tests and
      a JNI check). Live checks added to both test programs (full profile
      gives the exact transcript, a wrong upload path fails, a fallback
      profile is used after a rejected one): pass live in C and in Java
      (local runs of `ci-local.sh --live` and `LiveTest`)
- [x] Canary workflow (`canary.yml`, daily, about two runner minutes): first
      run on GitHub healthy, no new response fields
- [x] Its issue handling exercised with a drill (the marker file starting
      with "drill" makes the canary expect the wrong text). Run 47435172637
      found a bug: the issue text was pasted into the script, and the quotes
      in a new-field list ended its string. Fixed (values come through the
      environment); run 47435900014 opened issue 1 with the class and the
      record and kept the raw exchange; healthy run 47436597397 closed it.
- [x] The same check without GitHub (`scripts/canary.sh`, for cron or
      another scheduler; it tries once more on a network problem): live,
      exit 0 with the record `"class": "ok"`, no new fields; and the
      canary given a text the service never returns exits 3 with
      `"class": "wrong-transcript"`
      The drill also showed a response field not seen before (level 2,
      field 20: a label after the last segment), now listed as known
- [x] Fallback profiles tried in order (`Options::fallback_profiles`;
      `---` between profiles in the CLI's `--profile` file, C `profile` and
      Java `profile`): switch only on HTTP 4xx, rejected status, framing or
      protobuf errors, and only before anything reached the app; audio is
      replayed; the result names the profile used. Offline:
      `crates/gtscribe-core/tests/fallback.rs` (8 tests: order, full audio
      replayed in one-shot and streaming sessions, 5xx does not switch, no
      switch after a partial, last error reported, list parsing) and the C
      layer's unit tests
- [x] Runbook [docs/api-drift.md](docs/api-drift.md)
- [~] History of past changes: [docs/api-history.md](docs/api-history.md).
      First finding: paths, framing and field numbers match a March 2016
      capture, so the protocol has been stable for 10+ years with only
      additive changes. More dated data points still to collect.

## 11. More platforms, packaging and housekeeping

- [x] macOS: CLI, C ABI (dynamic and static), Java, .NET, relay and Chrome,
      live, in the `macos` job of `platforms.yml`; all of it passed in run
      47722314680 (6 December), with Linux, Windows, iOS and Android
- [x] iOS: XCFramework (`scripts/build-apple.sh`: iPhone, iPhone simulator
      arm64 + x86_64, macOS arm64 + x86_64) and a Swift package
      (`bindings/swift`: recordings, live sessions, settling punctuation,
      formatting), tested live by the `ios` job. First run (47712889363):
      the XCFramework built for all five targets; on macOS all 6 Swift
      tests passed live (a recording, a session at speaking speed with 24
      partial results and settled punctuation, cancel, formatting); in the
      iPhone 17 Pro simulator (iOS 26.4.1) the tests passed, with the
      per-test output now printed and live tests required to have run;
      passed again in run 47722314680. A real iPhone: still to do
- [x] Microphone capture helper (6 December): `gtscribe_core::Microphone`
      behind the optional `mic` feature (cpal), any device format converted
      on the fly to 16 kHz mono; `gtscribe transcribe --mic` in the CLI.
      Tested live on Linux CI: the test recording played into a virtual
      microphone (PulseAudio null sink) and transcribed; opens a laptop's
      own microphone (Intel HDA, ALSA)
- [x] Minimum Rust version checked: the workspace builds with Rust 1.85
      (`cargo +1.85.0 check --workspace`; 1.75, declared before, fails on a
      dependency that needs the 2024 edition). The tests need 1.88 (a test
      dependency). Built again with 1.85 at the end of 4 December
      (`cargo +1.85.0 build --workspace`), after WAV input, the relay's
      POST endpoint and the scorer's additions
- [~] Packaging: crates.io, Maven/AAR, Swift Package. crates.io ready (6
      December): all nine crates package and build on their own
      (`cargo publish --workspace --dry-run`); the `publish` workflow
      uploads them once the repository has a CARGO_REGISTRY_TOKEN secret.
      The `release` workflow (by hand, with a version) builds the CLI and
      relay for Linux, Windows and macOS, the C library, the Android AAR
      and the XCFramework zip with its SwiftPM checksum, into a draft
      GitHub release. Still to do: Maven Central, and a root Package.swift
      pointing at the released XCFramework
- [x] Licence texts in the repository (`LICENSE-APACHE`, `LICENSE-MIT`), as
      the manifests say (MIT OR Apache-2.0), and a `NOTICE` that every crate
      and release archive carries
- [x] The relay as one static binary (musl), in releases and from
      `scripts/deploy-relay.sh HOST`, which also puts it on a server and
      puts the previous one back if the new one does not start; the
      public preview is deployed this way
- [x] Live checks on CI run once more before a failure counts
      (`scripts/twice.sh`), so a network blip on a runner does not fail a
      build and a real fault, which fails twice, still does
