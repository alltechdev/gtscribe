// The Swift package's tests. The live ones (GTSCRIBE_LIVE=1; in the iOS
// simulator TEST_RUNNER_GTSCRIBE_LIVE=1) send the public JFK recording to
// Google from wherever the tests run: the Mac, or the iPhone simulator.
import Foundation
import XCTest
@testable import Gtscribe

final class GtscribeTests: XCTestCase {
    static let words = "and so my fellow americans ask not what your country can do for you ask what you can do for your country"

    var live: Bool { ProcessInfo.processInfo.environment["GTSCRIBE_LIVE"] == "1" }

    func recording() throws -> Data {
        let url = try XCTUnwrap(Bundle.module.url(forResource: "public-jfk", withExtension: "pcm"))
        return try Data(contentsOf: url)
    }

    func wordsOf(_ text: String) -> [String] {
        text.lowercased().split(whereSeparator: { !$0.isLetter }).map(String.init)
    }

    func testVersion() {
        XCTAssertFalse(Gtscribe.version.isEmpty)
    }

    func testFormatting() {
        XCTAssertEqual(Gtscribe.format("hello there. i am here"), "Hello there. I am here")
        XCTAssertEqual(Gtscribe.clean("So, you know, we we sold it."), "So, we sold it.")
        let punctuated = Gtscribe.format(Self.words, mode: .auto)
        XCTAssertTrue(punctuated.hasPrefix("And so my fellow Americans"), punctuated)
        XCTAssertTrue(punctuated.hasSuffix("."), punctuated)
        XCTAssertEqual(wordsOf(punctuated), wordsOf(Self.words))
    }

    func testLivePunctuationSettlesAndFinishes() {
        let live = Gtscribe.LivePunctuation()
        let shown = live.partial("and so my fellow americans ask not what your country")
        XCTAssertEqual(wordsOf(shown), wordsOf("and so my fellow americans ask not what your country"))
        let final = live.finish(Self.words)
        XCTAssertTrue(final.hasPrefix("And so"), final)
        XCTAssertTrue(final.hasSuffix("country."), final)
        XCTAssertNil(Gtscribe.LivePunctuation(model: Data([1, 2, 3]), locale: "es_ES"))
    }

    func testRecognizeARecording() throws {
        try XCTSkipUnless(live, "set GTSCRIBE_LIVE=1")
        var partials = 0
        let text = try Gtscribe.recognize(try recording(), onPartial: { _ in partials += 1 })
        print("recognized: \(text) (\(partials) partial results)")
        XCTAssertEqual(wordsOf(text), wordsOf(Self.words))
        XCTAssertGreaterThan(partials, 0)
    }

    func testLiveSessionAtSpeakingSpeed() throws {
        try XCTSkipUnless(live, "set GTSCRIBE_LIVE=1")
        let lock = NSLock()
        var seen: [String] = []
        let punctuation = Gtscribe.LivePunctuation()
        var session: Gtscribe.Session!
        session = try Gtscribe.Session(onPartial: { text in
            let shown = punctuation.partial(text, audioSeconds: session.audioSeconds)
            lock.lock(); seen.append(shown); lock.unlock()
        })
        let pcm = try recording()
        let chunk = 3200  // 100 ms
        var at = 0
        while at < pcm.count {
            let end = min(at + chunk, pcm.count)
            let piece = pcm.subdata(in: at..<end)
            punctuation.audio(piece)
            try session.write(piece)
            Thread.sleep(forTimeInterval: 0.1)
            at = end
        }
        let raw = try session.finish()
        let final = punctuation.finish(raw)
        lock.lock(); let count = seen.count; lock.unlock()
        print("final: \(final) (\(count) partial results)")
        XCTAssertEqual(wordsOf(final), wordsOf(Self.words))
        XCTAssertGreaterThanOrEqual(count, 5)
        XCTAssertTrue(final.hasSuffix("country."), final)
    }

    func testCancelReturnsPromptly() throws {
        try XCTSkipUnless(live, "set GTSCRIBE_LIVE=1")
        let session = try Gtscribe.Session()
        try session.write(try recording().prefix(32000))
        let started = Date()
        session.cancel()
        XCTAssertThrowsError(try session.finish())
        XCTAssertLessThan(Date().timeIntervalSince(started), 3)
    }
}
