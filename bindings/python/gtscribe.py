"""Python binding for gtscribe (ctypes over the C library; no dependencies).

    import gtscribe
    text = gtscribe.recognize(open("audio.pcm", "rb").read(), on_partial=print)

    with gtscribe.Session(on_partial=print) as session:
        session.write(chunk)          # raw s16le 16 kHz mono
        text = session.finish()

The shared library is looked up in $GTSCRIBE_LIB, next to this file, then on
the system library path.
"""
import ctypes
import ctypes.util
import os
import sys

__all__ = ["recognize", "Session", "GtscribeError", "Cancelled", "DeadlineExceeded", "version"]


class GtscribeError(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


class Cancelled(GtscribeError):
    pass


class DeadlineExceeded(GtscribeError, TimeoutError):
    pass


_CODES = {1: "protocol", 2: "http", 3: "proxy", 4: "tls", 5: "io", 6: "timeout",
          7: "cancelled", 8: "callback", 9: "argument"}


def _load():
    name = {"win32": "gtscribe.dll", "darwin": "libgtscribe.dylib"}.get(sys.platform, "libgtscribe.so")
    here = os.path.dirname(os.path.abspath(__file__))
    for path in (os.environ.get("GTSCRIBE_LIB"), os.path.join(here, name), ctypes.util.find_library("gtscribe"), name):
        if path and (os.path.sep not in path or os.path.exists(path)):
            try:
                return ctypes.CDLL(path)
            except OSError:
                continue
    raise OSError("gtscribe shared library not found; set GTSCRIBE_LIB")


class _Options(ctypes.Structure):
    _fields_ = [("timeout_seconds", ctypes.c_double), ("proxy", ctypes.c_char_p)]


_CB = ctypes.CFUNCTYPE(None, ctypes.c_char_p, ctypes.c_void_p)
_lib = _load()
_P = ctypes.POINTER
_lib.gts_version.restype = ctypes.c_char_p
_lib.gts_string_free.argtypes = [ctypes.c_void_p]
_lib.gts_recognize.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_int, _P(_Options), _CB,
                               ctypes.c_void_p, _P(ctypes.c_void_p), _P(ctypes.c_void_p)]
_lib.gts_session_start.restype = ctypes.c_void_p
_lib.gts_session_start.argtypes = [_P(_Options), _CB, ctypes.c_void_p, _P(ctypes.c_void_p)]
_lib.gts_session_write.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t, _P(ctypes.c_void_p)]
_lib.gts_session_try_write.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_size_t,
                                       _P(ctypes.c_int), _P(ctypes.c_void_p)]
_lib.gts_session_finish.argtypes = [ctypes.c_void_p, _P(ctypes.c_void_p), _P(ctypes.c_void_p)]
_lib.gts_session_cancel.argtypes = [ctypes.c_void_p]
_lib.gts_session_free.argtypes = [ctypes.c_void_p]


def version():
    return _lib.gts_version().decode()


def _take(pointer):
    """Copy and free a library-owned string."""
    if not pointer.value:
        return None
    try:
        return ctypes.string_at(pointer.value).decode("utf-8")
    finally:
        _lib.gts_string_free(pointer.value)


def _check(code, error):
    message = _take(error)
    if code == 0:
        return
    kind = {6: DeadlineExceeded, 7: Cancelled}.get(code, GtscribeError)
    raise kind(code, message or _CODES.get(code, "error"))


def _options(timeout, proxy):
    if timeout is not None and not timeout > 0:
        raise ValueError("timeout must be positive")
    return _Options(timeout or 0.0, None if proxy is None else proxy.encode())


def _callback(on_partial):
    errors = []

    def call(text, _user):
        if on_partial is None or errors:
            return
        try:
            on_partial(text.decode("utf-8"))
        except BaseException as exc:  # never unwind into native code
            errors.append(exc)

    return _CB(call), errors


def recognize(pcm, *, paced=False, timeout=None, proxy=None, on_partial=None):
    """Transcribe a complete PCM buffer. Returns the final text.

    `proxy`: None uses HTTPS_PROXY from the environment, "" forces a direct
    connection, otherwise an http://host:port CONNECT proxy URL.
    """
    pcm = bytes(pcm)
    cb, errors = _callback(on_partial)
    text, error = ctypes.c_void_p(), ctypes.c_void_p()
    code = _lib.gts_recognize(pcm, len(pcm), int(paced), ctypes.byref(_options(timeout, proxy)), cb, None,
                              ctypes.byref(text), ctypes.byref(error))
    result = _take(text)
    if errors:
        _take(error)
        raise errors[0]
    _check(code, error)
    return result


class Session:
    """Live session: write PCM as it is captured, then finish() or cancel()."""

    def __init__(self, *, timeout=None, proxy=None, on_partial=None):
        self._cb, self._errors = _callback(on_partial)
        error = ctypes.c_void_p()
        self._handle = _lib.gts_session_start(ctypes.byref(_options(timeout, proxy)), self._cb, None,
                                              ctypes.byref(error))
        if not self._handle:
            _check(1, error)

    def _live(self):
        if not self._handle:
            raise GtscribeError(9, "session is closed")
        if self._errors:
            self.cancel()
            raise self._errors[0]

    def write(self, pcm):
        """Queue audio; blocks while the queue is full."""
        self._live()
        pcm = bytes(pcm)
        error = ctypes.c_void_p()
        _check(_lib.gts_session_write(self._handle, pcm, len(pcm), ctypes.byref(error)), error)

    def try_write(self, pcm):
        """Queue audio without blocking; False if the queue is full."""
        self._live()
        pcm = bytes(pcm)
        error, queued = ctypes.c_void_p(), ctypes.c_int()
        _check(_lib.gts_session_try_write(self._handle, pcm, len(pcm), ctypes.byref(queued), ctypes.byref(error)), error)
        return bool(queued.value)

    def finish(self):
        """Normal stop: returns the final text."""
        self._live()
        text, error = ctypes.c_void_p(), ctypes.c_void_p()
        code = _lib.gts_session_finish(self._handle, ctypes.byref(text), ctypes.byref(error))
        result = _take(text)
        if self._errors:
            _take(error)
            raise self._errors[0]
        _check(code, error)
        return result

    def cancel(self):
        """Abort from any thread."""
        if self._handle:
            _lib.gts_session_cancel(self._handle)

    def close(self):
        if self._handle:
            handle, self._handle = self._handle, None
            _lib.gts_session_free(handle)

    def __enter__(self):
        return self

    def __exit__(self, *_exc):
        self.close()

    def __del__(self):
        self.close()
