//! JNI entry points for `dev.alltech.gtscribe.Gtscribe`. No Java
//! dependencies are needed on either Android or a desktop JVM.

use gtscribe_core::{CancelToken, Error, Options, Proxy, StreamingSession};
use jni::objects::{JByteArray, JClass, JObject, JString, JThrowable, JValue};
use jni::sys::{jboolean, jdouble, jint, jlong, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::time::Duration;

const EXCEPTION: &str = "dev/alltech/gtscribe/GtscribeException";
const ERR_ARGUMENT: i32 = 9;

fn code(e: &Error) -> i32 {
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

fn throw(env: &mut JNIEnv, code: i32, message: &str) {
    if env.exception_check().unwrap_or(false) {
        return; // a Java exception is already pending; keep it
    }
    let thrown = (|| -> jni::errors::Result<()> {
        let msg = env.new_string(message)?;
        let obj = env.new_object(
            EXCEPTION,
            "(ILjava/lang/String;)V",
            &[JValue::Int(code), JValue::Object(&msg)],
        )?;
        env.throw(JThrowable::from(obj))
    })();
    if thrown.is_err() && !env.exception_check().unwrap_or(false) {
        let _ = env.throw_new("java/lang/RuntimeException", message);
    }
}

enum Failure {
    Core(Error),
    Argument(String),
    Jni,
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        Failure::Core(e)
    }
}

impl From<jni::errors::Error> for Failure {
    fn from(_: jni::errors::Error) -> Self {
        Failure::Jni
    }
}

/// Run `f`; on failure throw the matching Java exception and return `default`.
fn run<T>(env: &mut JNIEnv, default: T, f: impl FnOnce(&mut JNIEnv) -> Result<T, Failure>) -> T {
    match catch_unwind(AssertUnwindSafe(|| f(env))) {
        Ok(Ok(v)) => v,
        Ok(Err(Failure::Core(e))) => {
            throw(env, code(&e), &e.to_string());
            default
        }
        Ok(Err(Failure::Argument(m))) => {
            throw(env, ERR_ARGUMENT, &m);
            default
        }
        Ok(Err(Failure::Jni)) => {
            throw(env, 1, "JNI call failed");
            default
        }
        Err(_) => {
            throw(env, 1, "internal error");
            default
        }
    }
}

fn options(
    env: &mut JNIEnv,
    timeout: jdouble,
    proxy: &JString,
    locale: &JString,
    profile: &JString,
) -> Result<Options, Failure> {
    let mut out = Options::default();
    if timeout.is_nan() || timeout < 0.0 || timeout.is_infinite() {
        return Err(Failure::Argument(
            "timeoutSeconds must be zero or a positive finite number".into(),
        ));
    }
    if timeout > 0.0 {
        out.timeout = Some(Duration::from_secs_f64(timeout));
    }
    if !proxy.is_null() {
        let p: String = env.get_string(proxy)?.into();
        out.proxy = if p.is_empty() {
            Proxy::Direct
        } else {
            Proxy::Url(p)
        };
    }
    if !profile.is_null() {
        let p: String = env.get_string(profile)?.into();
        let mut list = gtscribe_core::wire::Profile::parse_list(&p)
            .map_err(|e| Failure::Argument(format!("profile: {e}")))?;
        out.profile = list.remove(0);
        out.fallback_profiles = list;
    }
    if !locale.is_null() {
        let l: String = env.get_string(locale)?.into();
        if !l.is_empty() {
            for p in std::iter::once(&mut out.profile).chain(out.fallback_profiles.iter_mut()) {
                p.locale = l.clone();
            }
        }
    }
    Ok(out)
}

/// Wrap a Java `PartialListener` as the core callback. The callback runs on
/// library threads, which attach to the JVM for the duration of each call.
type Listener = Box<dyn FnMut(&str) + Send>;

fn listener(env: &mut JNIEnv, l: &JObject) -> Result<Listener, Failure> {
    if l.is_null() {
        return Ok(Box::new(|_| {}));
    }
    let vm = env.get_java_vm()?;
    let global = env.new_global_ref(l)?;
    Ok(Box::new(move |text: &str| {
        let mut env = vm.attach_current_thread().expect("attach thread to JVM");
        let s = env.new_string(text).expect("allocate Java string");
        let called = env.call_method(
            &global,
            "onPartial",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&s)],
        );
        let _ = env.delete_local_ref(s);
        if called.is_err() || env.exception_check().unwrap_or(true) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
            // Unwind quietly; the core turns this into Error::Callback and
            // aborts the session. The Java stack trace was printed above.
            std::panic::resume_unwind(Box::new("PartialListener threw an exception"));
        }
    }))
}

fn bytes(
    env: &mut JNIEnv,
    pcm: &JByteArray,
    offset: jint,
    length: jint,
) -> Result<Vec<u8>, Failure> {
    if pcm.is_null() {
        return Err(Failure::Argument("pcm is null".into()));
    }
    let total = env.get_array_length(pcm)?;
    if offset < 0 || length < 0 || offset.checked_add(length).is_none_or(|end| end > total) {
        return Err(Failure::Argument("offset/length outside the array".into()));
    }
    let mut buf = vec![0i8; length as usize];
    env.get_byte_array_region(pcm, offset, &mut buf)?;
    Ok(buf.into_iter().map(|b| b as u8).collect())
}

struct Session {
    cancel: CancelToken,
    inner: Mutex<Option<StreamingSession>>,
    settled: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    reach: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeAudioSeconds<'l>(
    _: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
) -> jdouble {
    match unsafe { (handle as *const Session).as_ref() } {
        Some(s) => s.reach.load(std::sync::atomic::Ordering::SeqCst) as f64 / 1e6,
        None => 0.0,
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeSettledWords<'l>(
    _: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
) -> jint {
    match unsafe { (handle as *const Session).as_ref() } {
        Some(s) => s
            .settled
            .load(std::sync::atomic::Ordering::SeqCst)
            .min(jint::MAX as usize) as jint,
        None => 0,
    }
}

unsafe fn session<'a>(handle: jlong) -> Result<&'a Session, Failure> {
    (handle as *const Session)
        .as_ref()
        .ok_or_else(|| Failure::Argument("session is closed".into()))
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeVersion<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
) -> jstring {
    run(&mut env, std::ptr::null_mut(), |env| {
        Ok(env.new_string(env!("CARGO_PKG_VERSION"))?.into_raw())
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeRecognize<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    pcm: JByteArray<'l>,
    paced: jboolean,
    timeout: jdouble,
    proxy: JString<'l>,
    locale: JString<'l>,
    profile: JString<'l>,
    on_partial: JObject<'l>,
    details: jboolean,
) -> jstring {
    run(&mut env, std::ptr::null_mut(), |env| {
        let opts = options(env, timeout, &proxy, &locale, &profile)?;
        let len = if pcm.is_null() {
            0
        } else {
            env.get_array_length(&pcm)?
        };
        let data = bytes(env, &pcm, 0, len)?;
        let cb = listener(env, &on_partial)?;
        let result = gtscribe_core::recognize(
            gtscribe_core::Audio::new(&data[..]),
            paced != JNI_FALSE,
            &opts,
            cb,
        )?;
        let out = if details != JNI_FALSE {
            result.to_json()
        } else {
            result.text
        };
        Ok(env.new_string(out)?.into_raw())
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativePreconnect<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    proxy: JString<'l>,
) {
    run(&mut env, (), |env| {
        let none = JString::from(JObject::null());
        let opts = options(env, 0.0, &proxy, &none, &none)?;
        gtscribe_core::preconnect(&opts)?;
        Ok(())
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeStart<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    timeout: jdouble,
    proxy: JString<'l>,
    locale: JString<'l>,
    profile: JString<'l>,
    on_partial: JObject<'l>,
) -> jlong {
    run(&mut env, 0, |env| {
        let mut opts = options(env, timeout, &proxy, &locale, &profile)?;
        let cancel = opts.cancel.clone();
        let settled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        opts.settled_words = Some(settled.clone());
        let reach = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        opts.audio_micros = Some(reach.clone());
        let cb = listener(env, &on_partial)?;
        let s = StreamingSession::start(opts, cb)?;
        Ok(Box::into_raw(Box::new(Session {
            cancel,
            inner: Mutex::new(Some(s)),
            settled,
            reach,
        })) as jlong)
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeWrite<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
    pcm: JByteArray<'l>,
    offset: jint,
    length: jint,
    blocking: jboolean,
) -> jboolean {
    run(&mut env, JNI_FALSE, |env| {
        let data = bytes(env, &pcm, offset, length)?;
        let session = unsafe { session(handle)? };
        let mut inner = session.inner.lock().unwrap_or_else(|p| p.into_inner());
        let s = inner
            .as_mut()
            .ok_or_else(|| Failure::Argument("session already finished".into()))?;
        let queued = if blocking != JNI_FALSE {
            s.write(&data)?;
            true
        } else {
            s.try_write(&data)?
        };
        Ok(if queued { JNI_TRUE } else { JNI_FALSE })
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeDetectEndOfSpeech<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
    quiet_seconds: jdouble,
) {
    run(&mut env, (), |_| {
        if !(quiet_seconds.is_finite() && quiet_seconds >= 0.2) {
            return Err(Failure::Argument("quietSeconds must be 0.2 or more".into()));
        }
        let session = unsafe { session(handle)? };
        let mut inner = session.inner.lock().unwrap_or_else(|p| p.into_inner());
        let s = inner
            .as_mut()
            .ok_or_else(|| Failure::Argument("session already finished".into()))?;
        s.detect_end_of_speech(Duration::from_secs_f64(quiet_seconds));
        Ok(())
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeSpeechEnded<'l>(
    _: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
) -> jboolean {
    let Some(session) = (unsafe { (handle as *const Session).as_ref() }) else {
        return JNI_FALSE;
    };
    let inner = session.inner.lock().unwrap_or_else(|p| p.into_inner());
    if inner.as_ref().is_some_and(|s| s.speech_ended()) {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeFinish<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
    details: jboolean,
) -> jstring {
    run(&mut env, std::ptr::null_mut(), |env| {
        let session = unsafe { session(handle)? };
        // Take the session out so cancel() never waits for this lock.
        let taken = session
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let s = taken.ok_or_else(|| Failure::Argument("session already finished".into()))?;
        let result = s.finish()?;
        let out = if details != JNI_FALSE {
            result.to_json()
        } else {
            result.text
        };
        Ok(env.new_string(out)?.into_raw())
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeCancel<'l>(
    _: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
) {
    if let Some(s) = unsafe { (handle as *const Session).as_ref() } {
        s.cancel.cancel();
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeFree<'l>(
    _: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
) {
    if handle != 0 {
        let s = unsafe { Box::from_raw(handle as *mut Session) };
        s.cancel.cancel();
        let _ = catch_unwind(AssertUnwindSafe(|| drop(s)));
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeFormat<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    text: JString<'l>,
    mode: jint,
    sentence_start: jboolean,
) -> jstring {
    run(&mut env, std::ptr::null_mut(), |env| {
        if text.is_null() {
            return Err(Failure::Argument("text is null".into()));
        }
        let raw: String = env.get_string(&text)?.into();
        let out = match mode {
            2 => gtscribe_auto::auto_format(&raw),
            3 => gtscribe_auto::auto_format_corrected(&raw),
            4 | 5 => gtscribe_text::format_as(
                &raw,
                gtscribe_text::Format {
                    commands: false,
                    identifier: false,
                    sentence_start: sentence_start != JNI_FALSE,
                },
                if mode == 5 {
                    gtscribe_text::Capitals::Dotted
                } else {
                    gtscribe_text::Capitals::Plain
                },
            ),
            0 | 1 => gtscribe_text::format(
                &raw,
                gtscribe_text::Format {
                    commands: mode == 1,
                    identifier: false,
                    sentence_start: sentence_start != JNI_FALSE,
                },
            ),
            _ => return Err(Failure::Argument("unknown format mode".into())),
        };
        Ok(env.new_string(out)?.into_raw())
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeClean<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    text: JString<'l>,
) -> jstring {
    run(&mut env, std::ptr::null_mut(), |env| {
        if text.is_null() {
            return Err(Failure::Argument("text is null".into()));
        }
        let raw: String = env.get_string(&text)?.into();
        Ok(env.new_string(gtscribe_grammar::clean(&raw))?.into_raw())
    })
}

// ---- settling punctuation for partial results (Gtscribe.LivePunctuation)

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeLiveNew<'l>(
    _: JNIEnv<'l>,
    _: JClass<'l>,
) -> jlong {
    Box::into_raw(Box::new(Live {
        punctuator: Mutex::new(gtscribe_auto::LivePunctuator::new()),
        detector: Mutex::new(gtscribe_core::PauseDetector::new()),
    })) as jlong
}

/// Live punctuation for another language from its model file.
#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeLiveNewWithModel<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    model: JByteArray<'l>,
    locale: JString<'l>,
) -> jlong {
    run(&mut env, 0, |env| {
        if model.is_null() {
            return Err(Failure::Argument("model is null".into()));
        }
        let data = env.convert_byte_array(&model)?;
        let locale: String = if locale.is_null() {
            String::new()
        } else {
            env.get_string(&locale)?.into()
        };
        let language = gtscribe_auto::Language::from_model(&data, &locale)
            .map_err(|e| Failure::Argument(format!("punctuation model: {e}")))?;
        Ok(Box::into_raw(Box::new(Live {
            punctuator: Mutex::new(
                gtscribe_auto::LivePunctuator::new().in_language(std::sync::Arc::new(language)),
            ),
            detector: Mutex::new(gtscribe_core::PauseDetector::new()),
        })) as jlong)
    })
}

/// The punctuator and, for pauses, a detector fed the session's audio.
struct Live {
    punctuator: Mutex<gtscribe_auto::LivePunctuator>,
    detector: Mutex<gtscribe_core::PauseDetector>,
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeLiveAudio<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
    pcm: JByteArray<'l>,
    offset: jint,
    length: jint,
) {
    run(&mut env, (), |env| {
        if handle == 0 {
            return Err(Failure::Argument("punctuator is closed".into()));
        }
        let data = bytes(env, &pcm, offset, length)?;
        // The Java class never passes a freed handle.
        let live = unsafe { &*(handle as *const Live) };
        let pauses = live
            .detector
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(&data);
        if !pauses.is_empty() {
            let mut p = live.punctuator.lock().unwrap_or_else(|p| p.into_inner());
            for pause in pauses {
                p.pause_at(
                    pause.length.as_secs_f32(),
                    (pause.start + pause.length).as_secs_f64(),
                );
            }
        }
        Ok(())
    })
}

fn live_text(env: &mut JNIEnv, handle: jlong, text: &JString, finish: bool, reach: f64) -> jstring {
    run(env, std::ptr::null_mut(), |env| {
        if handle == 0 {
            return Err(Failure::Argument("punctuator is closed".into()));
        }
        if text.is_null() {
            return Err(Failure::Argument("text is null".into()));
        }
        let raw: String = env.get_string(text)?.into();
        // The Java class synchronizes and never passes a freed handle.
        let live = unsafe { &*(handle as *const Live) };
        let mut p = live.punctuator.lock().unwrap_or_else(|p| p.into_inner());
        let out = if finish {
            *live.detector.lock().unwrap_or_else(|p| p.into_inner()) =
                gtscribe_core::PauseDetector::new();
            p.finish(&raw)
        } else if reach.is_finite() {
            p.partial_at(&raw, reach)
        } else {
            p.partial(&raw)
        };
        Ok(env.new_string(out)?.into_raw())
    })
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeLivePartial<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
    text: JString<'l>,
    audio_seconds: jdouble,
) -> jstring {
    live_text(&mut env, handle, &text, false, audio_seconds)
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeLiveFinish<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
    text: JString<'l>,
) -> jstring {
    live_text(&mut env, handle, &text, true, f64::NAN)
}

#[no_mangle]
pub extern "system" fn Java_dev_alltech_gtscribe_Gtscribe_nativeLiveFree<'l>(
    _: JNIEnv<'l>,
    _: JClass<'l>,
    handle: jlong,
) {
    if handle != 0 {
        drop(unsafe { Box::from_raw(handle as *mut Live) });
    }
}
