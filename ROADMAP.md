# Roadmap

Goal: one Rust implementation of the Google paired `/down` + `/up` speech
protocol that runs on Windows, macOS, Linux, Android and iOS, with native
bindings for each platform.

**Rule for this checklist:** an item is ticked only after it has been run for
real. For anything that talks to Google, that means a live transcription of
the public JFK fixture returning the expected text, on that platform. Each
ticked item says where it was verified. Compiling is not verification.

Status key: `[x]` verified live · `[~]` built, not yet verified live ·
`[ ]` not started

## 1. Core protocol (`gvoi-core`)

- [x] Upload encoding: preamble, 225-byte header, audio frames, end marker,
      byte-identical to `tests/fixtures/wire-vectors.json`
      (offline; `cargo test`, Linux, 2026-12-04)
- [x] Response decoding: framing, protobuf, committed segments, partial
      drafts, completion/rejection status, all limits from `docs/protocol.md`
      (offline; 21 tests, Linux, 2026-12-04)
- [x] Decode the saved JFK response fixture offline (43 partials + expected
      final; `cargo test`, Linux, 2026-12-04)
- [x] HTTP/1.1 over rustls: `/down` empty POST, chunked `/up` upload,
      response body decoding, no redirects (live against Google, Linux,
      2026-12-04)
- [x] HTTPS proxy via `HTTPS_PROXY` CONNECT (live: the Linux test machine
      reaches Google only through a proxy, 2026-12-04)
- [~] Direct connection without a proxy (not yet run live anywhere)
- [~] Proxy basic auth (written; no authenticated proxy to test against yet)
- [~] Result channel selection: `/down` route observed live; `/up` route and
      failure cases need the local fake-server tests
- [~] Cancellation (immediate socket shutdown) and overall deadline
- [~] Push-style streaming session (write PCM chunks, finish, cancel)
- [x] Live JFK transcription, Linux x86_64 (paced, 23 partials, exact
      expected final on `/down`, 11.6 s; `examples/live.rs`, 2026-12-04)

## 2. CLI (`gvoi`)

- [ ] `decode`, `build-request`, `transcribe` (file, stdin, `--paced`,
      `--timeout`), JSON output, exit codes 0 / 1 / 130
- [ ] Live JFK transcription via CLI, Linux
- [ ] Live JFK transcription via CLI, macOS
- [ ] Live JFK transcription via CLI, Windows

## 3. Bindings

- [ ] C ABI + header — live test on Linux, macOS, Windows
- [ ] Python (UniFFI) — live test on Linux, macOS, Windows
- [ ] Kotlin/JVM (UniFFI) — live test on desktop JVM
- [ ] Kotlin/Android (UniFFI + JNA) — live test in Android emulator
- [ ] Swift (UniFFI) — live test on macOS
- [ ] Swift/iOS (XCFramework) — live test in iOS simulator

## 4. CI

- [ ] `scripts/ci-local.sh`: every check that can run on this Linux machine
      (offline tests, live tests, bindings, cross-builds), run before each push
- [ ] GitHub Actions, used sparingly (private-repo minutes): only for what
      cannot run locally — macOS, iOS simulator, Windows, Android emulator

## 5. Handling changes to the undocumented API

Google can change or remove these endpoints without notice. The plan is to
detect that quickly, capture enough evidence to fix it, and make most fixes
shippable without a new binary.

- [ ] Drift classification in the core: every failure is reported as one of
      `http-status`, `framing`, `protobuf`, `rejected-status`, `no-completion`,
      `empty-transcript-for-known-audio`, `tls/network` (not API drift)
- [ ] Evidence capture: optional recording of the raw `/up` request and both
      raw response bodies for a session, so a failing exchange can be replayed
      offline through `gvoi decode`
- [ ] Unknown-field telemetry: the decoder counts response fields it does not
      understand, so a new/renamed field is visible before it breaks anything
- [ ] Request profile file: header field values (client metadata, locale,
      settings integers, endpoint paths) loadable from JSON at runtime, with
      the recovered revision12 values as the built-in default; bindings expose
      the same override so apps can ship a fix as data
- [ ] `gvoi canary`: transcribes the bundled JFK fixture live, compares with
      the expected text, exits non-zero with the classification and writes an
      evidence bundle
- [ ] Scheduled canary (GitHub Actions cron, a few seconds per run): on
      failure, opens or updates one GitHub issue with the classification and
      attaches the evidence bundle; closes it automatically when green again
- [ ] Fallback profiles: canary tries each known profile in order and reports
      which ones still work, so the fix is often "switch default profile"
- [ ] Runbook in `docs/api-drift.md`: how to re-derive fields from a newer APK
      and add a profile + regression fixture

## 6. Later

- [ ] Microphone capture helper (optional `cpal` feature)
- [ ] Optional local punctuation (sherpa-onnx C API)
- [ ] Packaging: crates.io, Maven/AAR, Swift Package, PyPI wheels
