// Swift API over the gtscribe C library (crates/gtscribe-ffi/include/gtscribe.h).
//
// Audio is raw signed 16-bit little-endian PCM, 16 kHz, mono.
//
//   let text = try Gtscribe.recognize(pcm, onPartial: { print($0) })
//
//   let session = try Gtscribe.Session(onPartial: { text in ... })
//   try session.write(chunk)            // as the microphone delivers it
//   let final = try session.finish()
//
// Partial results arrive on a library thread: hop to the main thread before
// touching the interface.
import Foundation
import GtscribeFFI

public enum Gtscribe {
    /// The library's version.
    public static var version: String { String(cString: gts_version()) }

    /// Settings for a recognition session.
    public struct Options {
        /// Overall deadline in seconds; 0 for none.
        public var timeoutSeconds: Double
        /// nil: HTTPS_PROXY from the environment if set; "": connect directly;
        /// else "http://[user:pass@]host:port".
        public var proxy: String?
        /// Recognition locale such as "en_GB"; nil means en_US.
        public var locale: String?
        /// A request profile (docs/api-drift.md); nil for the built-in one.
        public var profile: String?
        /// Silence sent after the last audio, in seconds; 0 for the default.
        public var trailingSilenceSeconds: Double

        public init(timeoutSeconds: Double = 0, proxy: String? = nil, locale: String? = nil,
                    profile: String? = nil, trailingSilenceSeconds: Double = 0) {
            self.timeoutSeconds = timeoutSeconds
            self.proxy = proxy
            self.locale = locale
            self.profile = profile
            self.trailingSilenceSeconds = trailingSilenceSeconds
        }
    }

    /// A failure, with the library's result code (GTS_ERR_* in gtscribe.h).
    public struct Failure: Error, CustomStringConvertible {
        public let code: Int32
        public let message: String
        public var description: String { "gtscribe error \(code): \(message)" }
    }

    /// Text formatting; none of the modes changes which words were recognized,
    /// except `autoGrammar`.
    public enum FormatMode: Int32 {
        case sentences = 0
        case commands = 1
        case auto = 2
        case autoGrammar = 3
        case sentencesOtherLanguage = 4
        case sentencesTurkish = 5
    }

    /// Recognize a whole recording: raw PCM, or the contents of a WAV file.
    /// `paced` sends it at recording speed.
    public static func recognize(_ audio: Data, paced: Bool = false, options: Options = Options(),
                                 onPartial: ((String) -> Void)? = nil) throws -> String {
        let box = onPartial.map(PartialBox.init)
        var text: UnsafeMutablePointer<CChar>?
        var error: UnsafeMutablePointer<CChar>?
        let code = withCOptions(options) { opts in
            audio.withUnsafeBytes { raw in
                gts_recognize(raw.bindMemory(to: UInt8.self).baseAddress, raw.count, paced ? 1 : 0, opts,
                              box == nil ? nil : partialTrampoline, box?.pointer, &text, &error)
            }
        }
        withExtendedLifetime(box) {}
        if code != GTS_OK {
            _ = take(text)
            throw Failure(code: code, message: take(error) ?? "unknown error")
        }
        return take(text) ?? ""
    }

    /// Format recognized text. Returns the text unchanged if it cannot be formatted.
    public static func format(_ text: String, mode: FormatMode = .sentences, sentenceStart: Bool = true) -> String {
        take(gts_format(text, mode.rawValue, sentenceStart ? 1 : 0)) ?? text
    }

    /// Leave out words said but not meant (English): stutters, restarts, and
    /// "you know" or "I mean" as fillers. Changes words; use on the final text.
    public static func clean(_ text: String) -> String {
        take(gts_clean(text)) ?? text
    }

    /// A live session: write audio as it is captured, read partial results in
    /// `onPartial`, then `finish` for the final text.
    public final class Session {
        private let handle: OpaquePointer
        private let box: PartialBox?

        public init(options: Options = Options(), onPartial: ((String) -> Void)? = nil) throws {
            let box = onPartial.map(PartialBox.init)
            var error: UnsafeMutablePointer<CChar>?
            let handle = withCOptions(options) { opts in
                gts_session_start(opts, box == nil ? nil : partialTrampoline, box?.pointer, &error)
            }
            guard let handle else {
                throw Failure(code: GTS_ERR_ARGUMENT, message: take(error) ?? "the session could not start")
            }
            self.handle = handle
            self.box = box
        }

        deinit { gts_session_free(handle) }

        /// Queue audio of any length; blocks while the queue is full.
        public func write(_ pcm: Data) throws {
            var error: UnsafeMutablePointer<CChar>?
            let code = pcm.withUnsafeBytes { raw in
                gts_session_write(handle, raw.bindMemory(to: UInt8.self).baseAddress, raw.count, &error)
            }
            if code != GTS_OK { throw Failure(code: code, message: take(error) ?? "write failed") }
        }

        /// Send the end of the audio and wait for the final text.
        public func finish() throws -> String {
            var text: UnsafeMutablePointer<CChar>?
            var error: UnsafeMutablePointer<CChar>?
            let code = gts_session_finish(handle, &text, &error)
            if code != GTS_OK {
                _ = take(text)
                throw Failure(code: code, message: take(error) ?? "finish failed")
            }
            return take(text) ?? ""
        }

        /// Stop at once, from any thread.
        public func cancel() { gts_session_cancel(handle) }

        /// Watch the audio level: once speech was heard and `quietSeconds` of
        /// quiet follow, `speechEnded` becomes true.
        public func detectEndOfSpeech(quietSeconds: Double = 2) {
            _ = gts_session_detect_end_of_speech(handle, quietSeconds)
        }
        public var speechEnded: Bool { gts_session_speech_ended(handle) == 1 }

        /// Words at the start of the latest partial result that rarely change
        /// again; read in `onPartial`.
        public var settledWords: Int { Int(gts_session_settled_words(handle)) }

        /// How far into the audio the latest partial result reaches, in seconds.
        public var audioSeconds: Double { gts_session_audio_seconds(handle) }
    }

    /// Punctuation for partial results that settles instead of flickering.
    /// One per session; its calls must not overlap.
    public final class LivePunctuation {
        private let handle: OpaquePointer

        /// English.
        public init() {
            handle = gts_live_new()!
        }

        /// Another language, from a punctuation model file's content
        /// (models/punct-es.bin and the like) and the session's locale.
        public init?(model: Data, locale: String) {
            let made = model.withUnsafeBytes { raw in
                gts_live_new_with_model(raw.bindMemory(to: UInt8.self).baseAddress, raw.count, locale)
            }
            guard let made else { return nil }
            handle = made
        }

        deinit { gts_live_free(handle) }

        /// Text to show for a partial result; with `audioSeconds` (from
        /// `Session.audioSeconds`), pauses given through `audio` are matched
        /// to the words by their place in the audio.
        public func partial(_ text: String, audioSeconds: Double? = nil) -> String {
            let out = audioSeconds.map { gts_live_partial_at(handle, text, $0) } ?? gts_live_partial(handle, text)
            return take(out) ?? text
        }

        /// The session's audio, so that pauses help place sentence ends and commas.
        public func audio(_ pcm: Data) {
            pcm.withUnsafeBytes { raw in
                gts_live_audio(handle, raw.bindMemory(to: UInt8.self).baseAddress, raw.count)
            }
        }

        /// Text to show for the final result; ready for the next utterance after.
        public func finish(_ text: String) -> String {
            take(gts_live_finish(handle, text)) ?? text
        }
    }
}

/// The partial-result closure, passed to C as the callback's user pointer.
private final class PartialBox {
    let call: (String) -> Void
    init(_ call: @escaping (String) -> Void) { self.call = call }
    var pointer: UnsafeMutableRawPointer { Unmanaged.passUnretained(self).toOpaque() }
}

private let partialTrampoline: gts_partial_cb = { text, user in
    guard let text, let user else { return }
    Unmanaged<PartialBox>.fromOpaque(user).takeUnretainedValue().call(String(cString: text))
}

/// A string from the library, released after it is copied.
private func take(_ p: UnsafeMutablePointer<CChar>?) -> String? {
    guard let p else { return nil }
    defer { gts_string_free(p) }
    return String(cString: p)
}

private func withOptionalCString<R>(_ s: String?, _ body: (UnsafePointer<CChar>?) -> R) -> R {
    guard let s else { return body(nil) }
    return s.withCString { body($0) }
}

/// The options as the C library takes them, valid during `body`.
private func withCOptions<R>(_ o: Gtscribe.Options, _ body: (UnsafePointer<gts_options>) -> R) -> R {
    var c = gts_options_default()
    c.timeout_seconds = o.timeoutSeconds
    c.trailing_silence_seconds = o.trailingSilenceSeconds
    return withOptionalCString(o.proxy) { proxy in
        withOptionalCString(o.locale) { locale in
            withOptionalCString(o.profile) { profile in
                c.proxy = proxy
                c.locale = locale
                c.profile = profile
                return withUnsafePointer(to: &c) { body($0) }
            }
        }
    }
}
