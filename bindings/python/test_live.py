"""Live test of the Python binding (sends the public JFK recording to Google).

    GTSCRIBE_LIB=target/release/libgtscribe.so python3 bindings/python/test_live.py
"""
import os
import sys
import threading
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gtscribe  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
PCM = open(os.path.join(ROOT, "tests/fixtures/public-jfk.pcm"), "rb").read()
EXPECTED = ("and so my fellow Americans ask not what your country can do for you ask "
            "what you can do for your country")


class Live(unittest.TestCase):
    def test_version(self):
        self.assertRegex(gtscribe.version(), r"^\d+\.\d+\.\d+")

    def test_recognize_with_partials(self):
        partials = []
        self.assertEqual(gtscribe.recognize(PCM, timeout=60, on_partial=partials.append), EXPECTED)
        self.assertGreater(len(partials), 5)
        self.assertEqual(partials[-1], EXPECTED)
        self.assertTrue(all(isinstance(p, str) for p in partials))

    def test_bytearray_and_memoryview_input(self):
        self.assertEqual(gtscribe.recognize(memoryview(bytearray(PCM)), timeout=60), EXPECTED)

    def test_session_realtime(self):
        partials = []
        with gtscribe.Session(timeout=60, on_partial=partials.append) as session:
            start = time.monotonic()
            for i in range(0, len(PCM), 3200):
                time.sleep(max(0, start + i / 32000 - time.monotonic()))
                session.write(PCM[i:i + 3200])
            self.assertEqual(session.finish(), EXPECTED)
        self.assertGreater(len(partials), 5)

    def test_deadline(self):
        start = time.monotonic()
        with self.assertRaises(gtscribe.DeadlineExceeded):
            gtscribe.recognize(PCM, paced=True, timeout=2)
        self.assertLess(time.monotonic() - start, 4)

    def test_cancel_from_another_thread(self):
        session = gtscribe.Session(timeout=60)
        session.write(PCM[:64000])
        threading.Timer(0.5, session.cancel).start()
        start = time.monotonic()
        with self.assertRaises(gtscribe.Cancelled):
            # finish() blocks waiting for more results; cancel interrupts it.
            for i in range(64000, len(PCM), 3200):
                time.sleep(0.1)
                session.write(PCM[i:i + 3200])
            session.finish()
        self.assertLess(time.monotonic() - start, 3)
        session.close()

    def test_callback_exception_propagates(self):
        def boom(_text):
            raise RuntimeError("callback bug")
        with self.assertRaisesRegex(RuntimeError, "callback bug"):
            gtscribe.recognize(PCM, timeout=60, on_partial=boom)

    def test_errors(self):
        with self.assertRaises(gtscribe.GtscribeError) as ctx:
            gtscribe.recognize(b"\0\0\0")
        self.assertEqual(ctx.exception.code, 1)
        with self.assertRaises(gtscribe.GtscribeError) as ctx:
            gtscribe.recognize(b"\0\0", proxy="socks5://nope")
        self.assertEqual(ctx.exception.code, 3)
        with self.assertRaises(ValueError):
            gtscribe.recognize(b"\0\0", timeout=0)
        session = gtscribe.Session()
        session.close()
        session.close()
        with self.assertRaises(gtscribe.GtscribeError):
            session.write(b"\0\0")

    def test_silence_is_empty(self):
        self.assertEqual(gtscribe.recognize(bytes(64000), paced=True, timeout=60), "")

    def test_parallel_sessions(self):
        results = []
        threads = [threading.Thread(target=lambda: results.append(gtscribe.recognize(PCM, timeout=60))) for _ in range(4)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(results, [EXPECTED] * 4)


if __name__ == "__main__":
    unittest.main(verbosity=2)
