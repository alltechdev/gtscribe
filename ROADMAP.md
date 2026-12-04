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
- [ ] HTTP/1.1 over rustls: `/down` empty POST, chunked `/up` upload,
      chunked/length/close response bodies, no redirects
- [ ] HTTPS proxy (`HTTPS_PROXY` CONNECT, optional basic auth)
- [ ] Result channel selection (`/up` body if non-empty, else `/down`)
- [ ] Cancellation (immediate socket shutdown) and overall deadline
- [ ] Push-style streaming session (write PCM chunks, finish, cancel)
- [ ] Live JFK transcription, Linux x86_64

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

## 5. Later

- [ ] Microphone capture helper (optional `cpal` feature)
- [ ] Optional local punctuation (sherpa-onnx C API)
- [ ] Packaging: crates.io, Maven/AAR, Swift Package, PyPI wheels
