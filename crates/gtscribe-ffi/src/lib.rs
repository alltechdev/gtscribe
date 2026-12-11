//! C ABI. See `include/gtscribe.h` for the contract.

use gtscribe_core::{CancelToken, Error, Options, Proxy, StreamingSession};
use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::time::Duration;

pub type PartialCb = Option<unsafe extern "C" fn(text: *const c_char, user: *mut c_void)>;

#[repr(C)]
pub struct GtsOptions {
    pub timeout_seconds: c_double,
    pub proxy: *const c_char,
    pub locale: *const c_char,
    pub profile: *const c_char,
    pub trailing_silence_seconds: c_double,
}

const OK: c_int = 0;
const ERR_ARGUMENT: c_int = 9;

fn code(e: &Error) -> c_int {
    match e {
        Error::Protocol(_) => 1,
        Error::Http { .. } => 2,
        Error::Proxy(_) => 3,
        Error::Tls(_) => 4,
        Error::Io(_) => 5,
        Error::Timeout(_) => 6,
        Error::Cancelled => 7,
        Error::Callback => 8,
    }
}

fn c_string(s: &str) -> *mut c_char {
    // Interior NULs cannot occur in valid transcripts; strip them defensively.
    CString::new(s.replace('\0', ""))
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

unsafe fn set(out: *mut *mut c_char, s: &str) {
    if !out.is_null() {
        *out = c_string(s);
    }
}

unsafe fn clear(out: *mut *mut c_char) {
    if !out.is_null() {
        *out = std::ptr::null_mut();
    }
}

unsafe fn fail(e: &Error, error: *mut *mut c_char) -> c_int {
    set(error, &e.to_string());
    code(e)
}

unsafe fn bad(msg: &str, error: *mut *mut c_char) -> c_int {
    set(error, msg);
    ERR_ARGUMENT
}

/// The user pointer is handed back to the caller's callback on a library
/// thread; the C contract makes the caller responsible for its thread safety.
struct User(*mut c_void);
unsafe impl Send for User {}

fn callback(cb: PartialCb, user: *mut c_void) -> impl FnMut(&str) + Send + 'static {
    let user = User(user);
    move |text: &str| {
        let user = &user;
        if let (Some(f), Ok(c)) = (cb, CString::new(text.replace('\0', ""))) {
            unsafe { f(c.as_ptr(), user.0) }
        }
    }
}

unsafe fn options(o: *const GtsOptions) -> Result<Options, String> {
    let mut out = Options::default();
    let Some(o) = o.as_ref() else { return Ok(out) };
    if o.timeout_seconds.is_nan() || o.timeout_seconds < 0.0 || o.timeout_seconds.is_infinite() {
        return Err("timeout_seconds must be zero or a positive finite number".into());
    }
    if o.timeout_seconds > 0.0 {
        out.timeout = Some(Duration::from_secs_f64(o.timeout_seconds));
    }
    if o.trailing_silence_seconds.is_nan() || o.trailing_silence_seconds > 30.0 {
        return Err("trailing_silence_seconds must be at most 30".into());
    }
    if o.trailing_silence_seconds < 0.0 {
        out.trailing_silence = Duration::ZERO;
    } else if o.trailing_silence_seconds > 0.0 {
        out.trailing_silence = Duration::from_secs_f64(o.trailing_silence_seconds);
    }
    if !o.proxy.is_null() {
        let p = CStr::from_ptr(o.proxy)
            .to_str()
            .map_err(|_| "proxy is not valid UTF-8".to_string())?;
        out.proxy = if p.is_empty() {
            Proxy::Direct
        } else {
            Proxy::Url(p.to_owned())
        };
    }
    if !o.profile.is_null() {
        let p = CStr::from_ptr(o.profile)
            .to_str()
            .map_err(|_| "profile is not valid UTF-8".to_string())?;
        let mut list =
            gtscribe_core::wire::Profile::parse_list(p).map_err(|e| format!("profile: {e}"))?;
        out.profile = list.remove(0);
        out.fallback_profiles = list;
    }
    if !o.locale.is_null() {
        let l = CStr::from_ptr(o.locale)
            .to_str()
            .map_err(|_| "locale is not valid UTF-8".to_string())?;
        if !l.is_empty() {
            for p in std::iter::once(&mut out.profile).chain(out.fallback_profiles.iter_mut()) {
                p.locale = l.to_owned();
            }
        }
    }
    Ok(out)
}

unsafe fn slice<'a>(pcm: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        Some(&[])
    } else if pcm.is_null() {
        None
    } else {
        Some(std::slice::from_raw_parts(pcm, len))
    }
}

/// Run `f`, turning a panic into an error code instead of unwinding into C.
unsafe fn guard(error: *mut *mut c_char, f: impl FnOnce() -> c_int) -> c_int {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(c) => c,
        Err(_) => {
            set(error, "internal error");
            1
        }
    }
}

#[no_mangle]
pub extern "C" fn gts_options_default() -> GtsOptions {
    GtsOptions {
        timeout_seconds: 0.0,
        proxy: std::ptr::null(),
        locale: std::ptr::null(),
        profile: std::ptr::null(),
        trailing_silence_seconds: 0.0,
    }
}

#[no_mangle]
pub extern "C" fn gts_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// # Safety
/// Pointers must follow the contract in `gtscribe.h`.
#[no_mangle]
pub unsafe extern "C" fn gts_recognize(
    pcm: *const u8,
    len: usize,
    paced: c_int,
    opts: *const GtsOptions,
    on_partial: PartialCb,
    user: *mut c_void,
    text: *mut *mut c_char,
    error: *mut *mut c_char,
) -> c_int {
    recognize(pcm, len, paced, opts, on_partial, user, text, error, false)
}

/// As [`gts_recognize`], giving the whole result as JSON; see `gtscribe.h`.
///
/// # Safety
/// Pointers must follow the contract in `gtscribe.h`.
#[no_mangle]
pub unsafe extern "C" fn gts_recognize_details(
    pcm: *const u8,
    len: usize,
    paced: c_int,
    opts: *const GtsOptions,
    on_partial: PartialCb,
    user: *mut c_void,
    json: *mut *mut c_char,
    error: *mut *mut c_char,
) -> c_int {
    recognize(pcm, len, paced, opts, on_partial, user, json, error, true)
}

#[allow(clippy::too_many_arguments)]
unsafe fn recognize(
    pcm: *const u8,
    len: usize,
    paced: c_int,
    opts: *const GtsOptions,
    on_partial: PartialCb,
    user: *mut c_void,
    text: *mut *mut c_char,
    error: *mut *mut c_char,
    details: bool,
) -> c_int {
    clear(text);
    clear(error);
    guard(error, || {
        if text.is_null() {
            return bad("text must not be NULL", error);
        }
        let Some(pcm) = slice(pcm, len) else {
            return bad("pcm is NULL", error);
        };
        let opts = match options(opts) {
            Ok(o) => o,
            Err(m) => return bad(&m, error),
        };
        // A buffer that starts with a WAV header is converted; raw PCM
        // passes through.
        match gtscribe_core::recognize(
            gtscribe_core::Audio::new(pcm),
            paced != 0,
            &opts,
            callback(on_partial, user),
        ) {
            Ok(t) => {
                set(text, &if details { t.to_json() } else { t.text });
                OK
            }
            Err(e) => fail(&e, error),
        }
    })
}

/// # Safety
/// Pointers must follow the contract in `gtscribe.h`.
#[no_mangle]
pub unsafe extern "C" fn gts_preconnect(opts: *const GtsOptions, error: *mut *mut c_char) -> c_int {
    clear(error);
    guard(error, || {
        let opts = match options(opts) {
            Ok(o) => o,
            Err(m) => return bad(&m, error),
        };
        match gtscribe_core::preconnect(&opts) {
            Ok(()) => OK,
            Err(e) => fail(&e, error),
        }
    })
}

pub struct GtsSession {
    cancel: CancelToken,
    inner: Mutex<Option<StreamingSession>>,
    settled: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    reach: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// How many words at the start of the latest partial are settled; see
/// `gtscribe.h`.
///
/// # Safety
/// `session` must be a live session pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_session_settled_words(session: *mut GtsSession) -> c_int {
    match session.as_ref() {
        Some(s) => s
            .settled
            .load(std::sync::atomic::Ordering::SeqCst)
            .min(c_int::MAX as usize) as c_int,
        None => -1,
    }
}

/// How far into the audio, in seconds, the latest partial result reaches;
/// see `gtscribe.h`. -1 for NULL.
///
/// # Safety
/// `session` must be a live session pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_session_audio_seconds(session: *mut GtsSession) -> f64 {
    match session.as_ref() {
        Some(s) => s.reach.load(std::sync::atomic::Ordering::SeqCst) as f64 / 1e6,
        None => -1.0,
    }
}

/// # Safety
/// Pointers must follow the contract in `gtscribe.h`.
#[no_mangle]
pub unsafe extern "C" fn gts_session_start(
    opts: *const GtsOptions,
    on_partial: PartialCb,
    user: *mut c_void,
    error: *mut *mut c_char,
) -> *mut GtsSession {
    clear(error);
    let mut out = std::ptr::null_mut();
    guard(error, || {
        let mut opts = match options(opts) {
            Ok(o) => o,
            Err(m) => return bad(&m, error),
        };
        let cancel = opts.cancel.clone();
        let settled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        opts.settled_words = Some(settled.clone());
        let reach = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        opts.audio_micros = Some(reach.clone());
        match StreamingSession::start(opts, callback(on_partial, user)) {
            Ok(s) => {
                out = Box::into_raw(Box::new(GtsSession {
                    cancel,
                    inner: Mutex::new(Some(s)),
                    settled,
                    reach,
                }));
                OK
            }
            Err(e) => fail(&e, error),
        }
    });
    out
}

unsafe fn with_session(
    session: *mut GtsSession,
    error: *mut *mut c_char,
    f: impl FnOnce(&mut StreamingSession) -> Result<c_int, Error>,
) -> c_int {
    clear(error);
    guard(error, || {
        let Some(session) = session.as_ref() else {
            return bad("session is NULL", error);
        };
        let mut inner = session.inner.lock().unwrap_or_else(|p| p.into_inner());
        match inner.as_mut() {
            None => bad("session already finished", error),
            Some(s) => match f(s) {
                Ok(c) => c,
                Err(e) => fail(&e, error),
            },
        }
    })
}

/// # Safety
/// Pointers must follow the contract in `gtscribe.h`.
#[no_mangle]
pub unsafe extern "C" fn gts_session_write(
    session: *mut GtsSession,
    pcm: *const u8,
    len: usize,
    error: *mut *mut c_char,
) -> c_int {
    let Some(pcm) = slice(pcm, len) else {
        clear(error);
        return bad("pcm is NULL", error);
    };
    with_session(session, error, |s| s.write(pcm).map(|()| OK))
}

/// # Safety
/// Pointers must follow the contract in `gtscribe.h`.
#[no_mangle]
pub unsafe extern "C" fn gts_session_try_write(
    session: *mut GtsSession,
    pcm: *const u8,
    len: usize,
    queued: *mut c_int,
    error: *mut *mut c_char,
) -> c_int {
    let Some(pcm) = slice(pcm, len) else {
        clear(error);
        return bad("pcm is NULL", error);
    };
    with_session(session, error, |s| {
        let q = s.try_write(pcm)?;
        if !queued.is_null() {
            *queued = c_int::from(q);
        }
        Ok(OK)
    })
}

/// # Safety
/// Pointers must follow the contract in `gtscribe.h`.
#[no_mangle]
pub unsafe extern "C" fn gts_session_finish(
    session: *mut GtsSession,
    text: *mut *mut c_char,
    error: *mut *mut c_char,
) -> c_int {
    finish(session, text, error, false)
}

/// As [`gts_session_finish`], giving the whole result as JSON; see `gtscribe.h`.
///
/// # Safety
/// Pointers must follow the contract in `gtscribe.h`.
#[no_mangle]
pub unsafe extern "C" fn gts_session_finish_details(
    session: *mut GtsSession,
    json: *mut *mut c_char,
    error: *mut *mut c_char,
) -> c_int {
    finish(session, json, error, true)
}

unsafe fn finish(
    session: *mut GtsSession,
    text: *mut *mut c_char,
    error: *mut *mut c_char,
    details: bool,
) -> c_int {
    clear(text);
    clear(error);
    guard(error, || {
        if text.is_null() {
            return bad("text must not be NULL", error);
        }
        let Some(session) = session.as_ref() else {
            return bad("session is NULL", error);
        };
        // Take the session out so cancel() never has to wait for this lock.
        let taken = session
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        match taken {
            None => bad("session already finished", error),
            Some(s) => match s.finish() {
                Ok(t) => {
                    set(text, &if details { t.to_json() } else { t.text });
                    OK
                }
                Err(e) => fail(&e, error),
            },
        }
    })
}

/// # Safety
/// `session` must be a live session pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_session_detect_end_of_speech(
    session: *mut GtsSession,
    quiet_seconds: c_double,
) -> c_int {
    if !(quiet_seconds.is_finite() && quiet_seconds >= 0.2) {
        return ERR_ARGUMENT;
    }
    with_session(session, std::ptr::null_mut(), |s| {
        s.detect_end_of_speech(Duration::from_secs_f64(quiet_seconds));
        Ok(OK)
    })
}

/// 1 once the speaker has stopped, 0 otherwise (also for NULL or a
/// finished session).
///
/// # Safety
/// `session` must be a live session pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_session_speech_ended(session: *mut GtsSession) -> c_int {
    let Some(session) = session.as_ref() else {
        return 0;
    };
    let inner = session.inner.lock().unwrap_or_else(|p| p.into_inner());
    c_int::from(inner.as_ref().is_some_and(|s| s.speech_ended()))
}

/// # Safety
/// `session` must be a live session pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_session_cancel(session: *mut GtsSession) {
    if let Some(s) = session.as_ref() {
        s.cancel.cancel();
    }
}

/// # Safety
/// `session` must come from `gts_session_start` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn gts_session_free(session: *mut GtsSession) {
    if !session.is_null() {
        let s = Box::from_raw(session);
        s.cancel.cancel();
        let _ = catch_unwind(AssertUnwindSafe(|| drop(s)));
    }
}

/// # Safety
/// `s` must come from this library and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn gts_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

/// Text formatting modes for [`gts_format`].
const FORMAT_SENTENCES: c_int = 0;
const FORMAT_COMMANDS: c_int = 1;
const FORMAT_AUTO: c_int = 2;
const FORMAT_AUTO_GRAMMAR: c_int = 3;
const FORMAT_SENTENCES_OTHER_LANGUAGE: c_int = 4;
const FORMAT_SENTENCES_TURKISH: c_int = 5;

#[cfg(feature = "punctuation")]
fn auto_punctuate(raw: &str) -> String {
    gtscribe_auto::auto_format(raw)
}

#[cfg(not(feature = "punctuation"))]
fn auto_punctuate(raw: &str) -> String {
    gtscribe_text::format(raw, gtscribe_text::Format::default())
}

/// Settling punctuation for partial results; see `gtscribe.h`.
pub struct GtsLive {
    #[cfg(feature = "punctuation")]
    inner: Mutex<gtscribe_auto::LivePunctuator>,
    #[cfg(feature = "punctuation")]
    detector: Mutex<gtscribe_core::PauseDetector>,
}

#[no_mangle]
pub extern "C" fn gts_live_new() -> *mut GtsLive {
    Box::into_raw(Box::new(GtsLive {
        #[cfg(feature = "punctuation")]
        inner: Mutex::new(gtscribe_auto::LivePunctuator::new()),
        #[cfg(feature = "punctuation")]
        detector: Mutex::new(gtscribe_core::PauseDetector::new()),
    }))
}

/// Live punctuation for another language from its model file; see
/// `gtscribe.h`. NULL if the model cannot be read.
///
/// # Safety
/// `model` valid for `len` bytes or NULL; `locale` NUL-terminated or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_live_new_with_model(
    model: *const u8,
    len: usize,
    locale: *const c_char,
) -> *mut GtsLive {
    if model.is_null() {
        return std::ptr::null_mut();
    }
    let locale = if locale.is_null() {
        ""
    } else {
        CStr::from_ptr(locale).to_str().unwrap_or("")
    };
    let data = std::slice::from_raw_parts(model, len);
    #[cfg(feature = "punctuation")]
    {
        let made = catch_unwind(AssertUnwindSafe(|| {
            gtscribe_auto::Language::from_model(data, locale).ok()
        }));
        match made {
            Ok(Some(language)) => Box::into_raw(Box::new(GtsLive {
                inner: Mutex::new(
                    gtscribe_auto::LivePunctuator::new().in_language(std::sync::Arc::new(language)),
                ),
                detector: Mutex::new(gtscribe_core::PauseDetector::new()),
            })),
            _ => std::ptr::null_mut(),
        }
    }
    #[cfg(not(feature = "punctuation"))]
    {
        let _ = (data, locale);
        std::ptr::null_mut()
    }
}

/// Audio as it is captured, for pauses; see `gtscribe.h`.
///
/// # Safety
/// `live` from [`gts_live_new`] (or NULL); `pcm` valid for `len` bytes or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_live_audio(live: *mut GtsLive, pcm: *const u8, len: usize) {
    let (Some(live), false) = (live.as_ref(), pcm.is_null()) else {
        return;
    };
    let data = std::slice::from_raw_parts(pcm, len);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        #[cfg(feature = "punctuation")]
        {
            let (pauses, cues) = {
                let mut detector = live.detector.lock().unwrap_or_else(|p| p.into_inner());
                let pauses = detector.push(data);
                (pauses, detector.take_cues())
            };
            if !pauses.is_empty() || !cues.is_empty() {
                let mut p = live.inner.lock().unwrap_or_else(|p| p.into_inner());
                for pause in pauses {
                    p.pause_at(
                        pause.length.as_secs_f32(),
                        (pause.start + pause.length).as_secs_f64(),
                    );
                }
                for c in cues {
                    p.cue_at(c.end.as_secs_f64(), c.value);
                }
            }
        }
        #[cfg(not(feature = "punctuation"))]
        let _ = (live, data);
    }));
}

unsafe fn live_text(
    live: *mut GtsLive,
    text: *const c_char,
    finish: bool,
    reach: Option<f64>,
) -> *mut c_char {
    let (Some(live), false) = (live.as_ref(), text.is_null()) else {
        return std::ptr::null_mut();
    };
    let Ok(raw) = CStr::from_ptr(text).to_str() else {
        return std::ptr::null_mut();
    };
    let out = catch_unwind(AssertUnwindSafe(|| {
        #[cfg(feature = "punctuation")]
        {
            let mut p = live.inner.lock().unwrap_or_else(|p| p.into_inner());
            if finish {
                *live.detector.lock().unwrap_or_else(|p| p.into_inner()) =
                    gtscribe_core::PauseDetector::new();
                p.finish(raw)
            } else {
                match reach {
                    Some(seconds) => p.partial_at(raw, seconds),
                    None => p.partial(raw),
                }
            }
        }
        #[cfg(not(feature = "punctuation"))]
        {
            let _ = (live, finish, reach);
            gtscribe_text::format(raw, gtscribe_text::Format::default())
        }
    }));
    match out {
        Ok(s) => c_string(&s),
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `live` from [`gts_live_new`] (or NULL); `text` NUL-terminated or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_live_partial(live: *mut GtsLive, text: *const c_char) -> *mut c_char {
    live_text(live, text, false, None)
}

/// # Safety
/// As [`gts_live_partial`].
#[no_mangle]
pub unsafe extern "C" fn gts_live_partial_at(
    live: *mut GtsLive,
    text: *const c_char,
    audio_seconds: f64,
) -> *mut c_char {
    live_text(
        live,
        text,
        false,
        audio_seconds.is_finite().then_some(audio_seconds),
    )
}

/// # Safety
/// As [`gts_live_partial`].
#[no_mangle]
pub unsafe extern "C" fn gts_live_finish(live: *mut GtsLive, text: *const c_char) -> *mut c_char {
    live_text(live, text, true, None)
}

/// # Safety
/// `live` from [`gts_live_new`], not used afterwards, or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_live_free(live: *mut GtsLive) {
    if !live.is_null() {
        drop(Box::from_raw(live));
    }
}

/// Format recognized text; see `gtscribe.h`.
///
/// # Safety
/// `text` must be a NUL-terminated string or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_format(
    text: *const c_char,
    mode: c_int,
    sentence_start: c_int,
) -> *mut c_char {
    if text.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(raw) = CStr::from_ptr(text).to_str() else {
        return std::ptr::null_mut();
    };
    let formatted = catch_unwind(|| match mode {
        FORMAT_AUTO => auto_punctuate(raw),
        FORMAT_AUTO_GRAMMAR => gtscribe_grammar::correct(&auto_punctuate(raw)).0,
        FORMAT_SENTENCES_OTHER_LANGUAGE | FORMAT_SENTENCES_TURKISH => gtscribe_text::format_as(
            raw,
            gtscribe_text::Format {
                commands: false,
                identifier: false,
                sentence_start: sentence_start != 0,
            },
            if mode == FORMAT_SENTENCES_TURKISH {
                gtscribe_text::Capitals::Dotted
            } else {
                gtscribe_text::Capitals::Plain
            },
        ),
        FORMAT_COMMANDS | FORMAT_SENTENCES => gtscribe_text::format(
            raw,
            gtscribe_text::Format {
                commands: mode == FORMAT_COMMANDS,
                identifier: false,
                sentence_start: sentence_start != 0,
            },
        ),
        _ => raw.to_owned(),
    });
    match formatted {
        Ok(s) => c_string(&s),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Leave out words said but not meant; see `gtscribe.h`.
///
/// # Safety
/// `text` must be a NUL-terminated string or NULL.
#[no_mangle]
pub unsafe extern "C" fn gts_clean(text: *const c_char) -> *mut c_char {
    if text.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(raw) = CStr::from_ptr(text).to_str() else {
        return std::ptr::null_mut();
    };
    match catch_unwind(|| gtscribe_grammar::clean(raw)) {
        Ok(s) => c_string(&s),
        Err(_) => std::ptr::null_mut(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_leaves_out_unmeant_words() {
        let text = CString::new("So, you know, we we sold it.").unwrap();
        let out = unsafe { gts_clean(text.as_ptr()) };
        assert_eq!(
            unsafe { CStr::from_ptr(out) }.to_str().unwrap(),
            "So, we sold it."
        );
        unsafe { gts_string_free(out) };
        assert!(unsafe { gts_clean(std::ptr::null()) }.is_null());
    }

    #[test]
    fn profile_is_parsed_and_locale_overrides_it() {
        let mut o = gts_options_default();
        let profile =
            CString::new("locale = en_AU\nup_path = /x/up # comment\nsettings = 3:7").unwrap();
        o.profile = profile.as_ptr();
        let out = unsafe { options(&o) }.unwrap();
        assert_eq!(out.profile.locale, "en_AU");
        assert_eq!(out.profile.up_path, "/x/up");
        assert_eq!(out.profile.settings, vec![(3, 7)]);
        assert_eq!(
            out.profile.down_path,
            gtscribe_core::wire::Profile::default().down_path
        );

        let locale = CString::new("en_GB").unwrap();
        o.locale = locale.as_ptr();
        assert_eq!(unsafe { options(&o) }.unwrap().profile.locale, "en_GB");
        let empty = CString::new("").unwrap();
        o.locale = empty.as_ptr();
        assert_eq!(unsafe { options(&o) }.unwrap().profile.locale, "en_AU");
        o.profile = empty.as_ptr();
        assert_eq!(
            unsafe { options(&o) }.unwrap().profile,
            gtscribe_core::wire::Profile::default()
        );
    }

    #[test]
    fn fallback_profiles_follow_dashes_and_take_the_locale() {
        let mut o = gts_options_default();
        let profile =
            CString::new("up_path = /a/up\n---\nup_path = /b/up\nlocale = en_AU\n---\n").unwrap();
        o.profile = profile.as_ptr();
        let out = unsafe { options(&o) }.unwrap();
        assert_eq!(out.profile.up_path, "/a/up");
        let paths: Vec<&str> = out
            .fallback_profiles
            .iter()
            .map(|p| p.up_path.as_str())
            .collect();
        assert_eq!(paths, ["/b/up", "/m/voice-search/up"]);
        assert_eq!(out.fallback_profiles[0].locale, "en_AU");
        let locale = CString::new("en_GB").unwrap();
        o.locale = locale.as_ptr();
        let out = unsafe { options(&o) }.unwrap();
        assert!(std::iter::once(&out.profile)
            .chain(&out.fallback_profiles)
            .all(|p| p.locale == "en_GB"));
        let bad = CString::new("locale = en_GB\n---\ncolour = blue").unwrap();
        o.profile = bad.as_ptr();
        assert_eq!(
            unsafe { options(&o) }.unwrap_err(),
            "profile: line 3: unknown key \"colour\""
        );
    }

    #[test]
    fn live_punctuation_settles_and_handles_bad_arguments() {
        let live = gts_live_new();
        let words = "what time is it i think we should leave now";
        let mut last = String::new();
        let w: Vec<&str> = words.split(' ').collect();
        for n in 1..=w.len() {
            let text = CString::new(w[..n].join(" ")).unwrap();
            let out = unsafe { gts_live_partial(live, text.as_ptr()) };
            last = unsafe { CStr::from_ptr(out) }.to_str().unwrap().to_owned();
            unsafe { gts_string_free(out) };
            assert!(!last.ends_with(['.', '?', ',']), "{last}");
        }
        assert_eq!(last, "What time is it? I think we should leave now");
        let text = CString::new(words).unwrap();
        let out = unsafe { gts_live_finish(live, text.as_ptr()) };
        assert_eq!(
            unsafe { CStr::from_ptr(out) }.to_str().unwrap(),
            "What time is it? I think we should leave now."
        );
        unsafe { gts_string_free(out) };
        let bad = [0xffu8, 0];
        assert!(unsafe { gts_live_partial(live, bad.as_ptr() as *const c_char) }.is_null());
        assert!(unsafe { gts_live_partial(live, std::ptr::null()) }.is_null());
        assert!(unsafe { gts_live_finish(std::ptr::null_mut(), text.as_ptr()) }.is_null());
        unsafe { gts_live_free(live) };
        unsafe { gts_live_free(std::ptr::null_mut()) };
    }

    #[test]
    fn invalid_profile_is_an_argument_error_before_any_connection() {
        for bad in [
            "colour = blue",
            "up_path = no-slash",
            "settings = 3",
            "just words",
        ] {
            let text = CString::new(bad).unwrap();
            let mut o = gts_options_default();
            o.profile = text.as_ptr();
            o.proxy = c"http://127.0.0.1:1".as_ptr(); // would fail differently if it connected
            let mut out: *mut c_char = std::ptr::null_mut();
            let mut err: *mut c_char = std::ptr::null_mut();
            let rc = unsafe {
                gts_recognize(
                    std::ptr::null(),
                    0,
                    0,
                    &o,
                    None,
                    std::ptr::null_mut(),
                    &mut out,
                    &mut err,
                )
            };
            assert_eq!(rc, ERR_ARGUMENT, "{bad}");
            assert!(out.is_null());
            let msg = unsafe { CStr::from_ptr(err) }.to_str().unwrap().to_owned();
            assert!(msg.starts_with("profile: line 1"), "{bad}: {msg}");
            unsafe { gts_string_free(err) };
            let s = unsafe { gts_session_start(&o, None, std::ptr::null_mut(), &mut err) };
            assert!(s.is_null() && !err.is_null(), "{bad}");
            unsafe { gts_string_free(err) };
        }
        let bytes = [b'u', b'p', b'_', 0xff, 0];
        let mut o = gts_options_default();
        o.profile = bytes.as_ptr() as *const c_char;
        assert_eq!(
            unsafe { options(&o) }.unwrap_err(),
            "profile is not valid UTF-8"
        );
    }
}
