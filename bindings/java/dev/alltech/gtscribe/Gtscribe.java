package dev.alltech.gtscribe;

/**
 * Speech-to-text through Google's paired voice-search endpoints.
 *
 * <p>Audio is raw signed 16-bit little-endian PCM, 16,000 Hz, mono. On
 * Android that is {@code AudioRecord} with {@code CHANNEL_IN_MONO} and
 * {@code ENCODING_PCM_16BIT}, read into a {@code byte[]}.
 *
 * <p>Works on Android and on a desktop JVM. The native library
 * {@code gtscribe_jni} must be loadable ({@code jniLibs/} on Android,
 * {@code java.library.path} on desktop).
 */
public final class Gtscribe {
    static {
        System.loadLibrary("gtscribe_jni");
    }

    private Gtscribe() {}

    /**
     * Receives each full replacement hypothesis. Replace the previous text;
     * do not append. Called on a background thread, one call at a time.
     * If the session then fails (for example the connection stalls before
     * the final result), the last partial was never confirmed; keep it on
     * screen marked as unconfirmed rather than clearing it.
     */
    public interface PartialListener {
        void onPartial(String text);
    }

    public static String version() {
        return nativeVersion();
    }

    /** Capitalize sentence starts and the pronoun "I". Cheap; fine for every partial. */
    public static final int FORMAT_SENTENCES = 0;
    /** Also turn spoken "comma", "question mark", "new line"... into symbols. */
    public static final int FORMAT_COMMANDS = 1;
    /** Add punctuation automatically (English). Use on the final text. */
    public static final int FORMAT_AUTO = 2;
    /** FORMAT_AUTO, then certain grammar fixes ("they was" becomes "they were"). Can change words. */
    public static final int FORMAT_AUTO_GRAMMAR = 3;
    /** Capitalize sentence starts only: for text that is not English, where a word "i" is not the pronoun. */
    public static final int FORMAT_SENTENCES_OTHER_LANGUAGE = 4;
    /** The same with the dotted capital of Turkish and Azerbaijani: "istanbul" becomes "İstanbul". */
    public static final int FORMAT_SENTENCES_TURKISH = 5;

    /**
     * Format recognized text. Only FORMAT_AUTO_GRAMMAR changes which words were recognized.
     *
     * @param mode one of the FORMAT_ constants
     * @param sentenceStart whether the text begins a sentence
     */
    public static String format(String text, int mode, boolean sentenceStart) throws GtscribeException {
        return nativeFormat(text, mode, sentenceStart);
    }

    /**
     * Leave out words said but not meant (English): stutters ("the the"), restarts
     * ("that you that you") and "you know" or "I mean" as fillers. Changes words, so only
     * for those who ask for it; use on the final text, after {@link #format}.
     */
    public static String clean(String text) throws GtscribeException {
        return nativeClean(text);
    }

    /**
     * Open the next session's two connections ahead of time (TCP, proxy and
     * TLS), for example when the microphone button is pressed, so that the
     * session sends audio at once. Blocks until they are open (connect
     * timeout 8 s): call it off the main thread. The next {@link #recognize}
     * or {@link Session} with the same proxy uses them if they are still open
     * and less than 20 s old, else connects as usual, so it is never required
     * and a failure here does not affect later sessions.
     *
     * @param proxy as for {@link #recognize(byte[], boolean, double, String, PartialListener)}
     */
    public static void preconnect(String proxy) throws GtscribeException {
        nativePreconnect(proxy);
    }

    /**
     * Transcribe a complete buffer as fast as the network allows. The buffer
     * is raw PCM (16 kHz, mono, 16-bit little-endian) or the contents of a
     * WAV file of any usual kind, which is converted; the same holds for
     * every {@code recognize} and {@code recognizeDetails} call. Sessions
     * take raw PCM only.
     */
    public static String recognize(byte[] pcm, PartialListener onPartial) throws GtscribeException {
        return nativeRecognize(pcm, false, 0, null, null, null, onPartial, false);
    }

    /**
     * Transcribe a complete buffer.
     *
     * @param paced send at recording speed instead of as fast as possible
     * @param timeoutSeconds overall deadline; 0 for none
     * @param proxy null: use HTTPS_PROXY from the environment if set;
     *     "": always connect directly; otherwise {@code http://host:port}
     */
    public static String recognize(byte[] pcm, boolean paced, double timeoutSeconds, String proxy,
            PartialListener onPartial) throws GtscribeException {
        return nativeRecognize(pcm, paced, timeoutSeconds, proxy, null, null, onPartial, false);
    }

    /** As above, with a recognition locale such as {@code en_GB} (null for en_US). */
    public static String recognize(byte[] pcm, boolean paced, double timeoutSeconds, String proxy, String locale,
            PartialListener onPartial) throws GtscribeException {
        return nativeRecognize(pcm, paced, timeoutSeconds, proxy, locale, null, onPartial, false);
    }

    /**
     * As above, with a request profile: the same text as a
     * {@code gtscribe --profile} file ({@code key = value} lines; keys
     * locale, client, os, device, model, application, settings, up_path,
     * down_path, trailing_silence (seconds of silence after the last audio,
     * default 0.5); keys not given keep their default). Null or "" for the
     * built-in profile. Lines holding only {@code ---} separate fallback
     * profiles, tried in order when the service rejects the one before
     * (HTTP 4xx, rejected or malformed responses) before any partial was
     * delivered; the audio is replayed. A non-empty {@code locale} overrides
     * every profile's locale.
     * An invalid profile throws with code ARGUMENT before any connection.
     */
    public static String recognize(byte[] pcm, boolean paced, double timeoutSeconds, String proxy, String locale,
            String profile, PartialListener onPartial) throws GtscribeException {
        return nativeRecognize(pcm, paced, timeoutSeconds, proxy, locale, profile, onPartial, false);
    }

    /**
     * As {@link #recognize(byte[], boolean, double, String, String, String, PartialListener)},
     * returning the whole result as a JSON object:
     * {@code {"text": "...", "confidence": 0.957, "channel": "down", "segments":
     * [{"start_s": 0.17, "end_s": 2.69, "confidence": 0.936, "text": "...",
     * "alternatives": [{"text": "...", "confidence": 0.864}]}]}}.
     * A segment is one stretch of speech between pauses, with its place in
     * the audio, the service's confidence (0 to 1) and the other readings
     * it considered; a value the service did not give is null. On Android,
     * {@code new org.json.JSONObject(details)} reads it.
     */
    public static String recognizeDetails(byte[] pcm, boolean paced, double timeoutSeconds, String proxy,
            String locale, String profile, PartialListener onPartial) throws GtscribeException {
        return nativeRecognize(pcm, paced, timeoutSeconds, proxy, locale, profile, onPartial, true);
    }

    /**
     * Punctuation for partial results that settles instead of flickering
     * (English): give it every partial, then the final text. A mark is shown
     * once two words follow it and is not taken back while the recognizer
     * keeps the words around it. Words are never changed. One per session;
     * safe to call from the listener thread.
     */
    public static final class LivePunctuation implements AutoCloseable {
        private long handle;

        /** English, with the model that is built in. */
        public LivePunctuation() {
            handle = nativeLiveNew();
        }

        /**
         * Another language: {@code model} is the content of a punctuation
         * model file for it ({@code models/punct-es.bin} and the like),
         * {@code locale} the locale the session recognizes ({@code "es_ES"}).
         * The steps that are about English are left out; Spanish gets its
         * opening question and exclamation marks.
         *
         * @throws GtscribeException if the model cannot be read
         */
        public LivePunctuation(byte[] model, String locale) throws GtscribeException {
            handle = nativeLiveNewWithModel(model, locale);
        }

        /** Text to show for this partial result. */
        public synchronized String partial(String text) throws GtscribeException {
            return nativeLivePartial(handle, text, Double.NaN);
        }

        /**
         * As {@link #partial(String)}, for a partial result that reaches
         * {@code audioSeconds} into the audio ({@link Session#audioSeconds()},
         * read in the partial listener). Pauses from {@link #audio} are then
         * matched to the words by their place in the audio, however fast the
         * audio was sent and however late the result arrives.
         */
        public synchronized String partial(String text, double audioSeconds) throws GtscribeException {
            return nativeLivePartial(handle, text, audioSeconds);
        }

        /**
         * Optional: the audio as it is captured (the same PCM that goes to the
         * session), so that pauses in the speech help place sentence ends and
         * commas. With {@link #partial(String)} the audio must be given as it
         * is spoken; with {@link #partial(String, double)} at any speed. May
         * be called from the audio thread.
         */
        public synchronized void audio(byte[] pcm, int offset, int length) throws GtscribeException {
            nativeLiveAudio(handle, pcm, offset, length);
        }

        /** Text to show for the final result (as FORMAT_AUTO); then ready for the next utterance. */
        public synchronized String finish(String text) throws GtscribeException {
            return nativeLiveFinish(handle, text);
        }

        @Override
        public synchronized void close() {
            if (handle != 0) {
                long h = handle;
                handle = 0;
                nativeLiveFree(h);
            }
        }
    }

    /**
     * A live session: write audio as it is captured, then finish or cancel.
     * It may last as long as needed: the service ends a session after five
     * minutes, so a long one goes on in a new one at a pause, unnoticed by
     * the caller. Likewise when its connections are lost after results have
     * begun: the text so far stays and a new one takes over.
     */
    public static final class Session implements AutoCloseable {
        private long handle;

        public Session(PartialListener onPartial) throws GtscribeException {
            this(0, null, onPartial);
        }

        public Session(double timeoutSeconds, String proxy, PartialListener onPartial) throws GtscribeException {
            this(timeoutSeconds, proxy, null, onPartial);
        }

        /** With a recognition locale such as {@code en_GB} (null for en_US). */
        public Session(double timeoutSeconds, String proxy, String locale, PartialListener onPartial)
                throws GtscribeException {
            this(timeoutSeconds, proxy, locale, null, onPartial);
        }

        /** With a request profile (see {@link Gtscribe#recognize(byte[], boolean, double, String, String, String, PartialListener)}). */
        public Session(double timeoutSeconds, String proxy, String locale, String profile, PartialListener onPartial)
                throws GtscribeException {
            handle = nativeStart(timeoutSeconds, proxy, locale, profile, onPartial);
        }

        private synchronized long live() throws GtscribeException {
            if (handle == 0) {
                throw new GtscribeException(GtscribeException.ARGUMENT, "session is closed");
            }
            return handle;
        }

        /** Queue audio; blocks while the queue is full. */
        public void write(byte[] pcm, int offset, int length) throws GtscribeException {
            nativeWrite(live(), pcm, offset, length, true);
        }

        public void write(byte[] pcm) throws GtscribeException {
            write(pcm, 0, pcm.length);
        }

        /** Queue audio without blocking. Returns false if the queue is full. */
        public boolean tryWrite(byte[] pcm, int offset, int length) throws GtscribeException {
            return nativeWrite(live(), pcm, offset, length, false);
        }

        /**
         * Watch the audio level so the app can stop by itself: once speech
         * has been heard and {@code quietSeconds} of quiet follow (0.2 or
         * more; 2 is a good value), {@link #speechEnded()} returns true.
         * Check it after each write, then call {@link #finish()}.
         */
        public void detectEndOfSpeech(double quietSeconds) throws GtscribeException {
            nativeDetectEndOfSpeech(live(), quietSeconds);
        }

        /** True once the speaker has stopped (needs {@link #detectEndOfSpeech}). */
        public synchronized boolean speechEnded() {
            return handle != 0 && nativeSpeechEnded(handle);
        }

        /**
         * How many words at the start of the latest partial result the
         * service marks as settled: they rarely change again, the words
         * after them often do, so the two parts can be shown differently.
         * Meant to be called from the partial listener; 0 once closed.
         */
        public synchronized int settledWords() {
            return handle == 0 ? 0 : nativeSettledWords(handle);
        }

        /**
         * How far into the audio, in seconds, the latest partial result
         * reaches. Meant to be called from the partial listener and passed
         * to {@link LivePunctuation#partial(String, double)}; 0 once closed.
         */
        public synchronized double audioSeconds() {
            return handle == 0 ? 0 : nativeAudioSeconds(handle);
        }

        /** Normal stop: waits for and returns the final transcript. */
        public String finish() throws GtscribeException {
            return nativeFinish(live(), false);
        }

        /** As {@link #finish()}, returning the whole result as JSON (see {@link Gtscribe#recognizeDetails}). */
        public String finishDetails() throws GtscribeException {
            return nativeFinish(live(), true);
        }

        /** Abort from any thread, including while another thread is in write or finish. */
        public synchronized void cancel() {
            if (handle != 0) {
                nativeCancel(handle);
            }
        }

        /** Release the session. Cancels it if still running. */
        @Override
        public synchronized void close() {
            if (handle != 0) {
                long h = handle;
                handle = 0;
                nativeFree(h);
            }
        }
    }

    private static native String nativeVersion();

    private static native long nativeLiveNew();

    private static native long nativeLiveNewWithModel(byte[] model, String locale) throws GtscribeException;

    private static native void nativeLiveAudio(long handle, byte[] pcm, int offset, int length) throws GtscribeException;

    private static native String nativeLivePartial(long handle, String text, double audioSeconds) throws GtscribeException;

    private static native String nativeLiveFinish(long handle, String text) throws GtscribeException;

    private static native void nativeLiveFree(long handle);

    private static native String nativeFormat(String text, int mode, boolean sentenceStart) throws GtscribeException;
    private static native String nativeClean(String text) throws GtscribeException;

    private static native String nativeRecognize(byte[] pcm, boolean paced, double timeoutSeconds, String proxy,
            String locale, String profile, PartialListener onPartial, boolean details) throws GtscribeException;

    private static native void nativePreconnect(String proxy) throws GtscribeException;

    private static native long nativeStart(double timeoutSeconds, String proxy, String locale, String profile,
            PartialListener onPartial) throws GtscribeException;

    private static native boolean nativeWrite(long handle, byte[] pcm, int offset, int length, boolean blocking)
            throws GtscribeException;

    private static native void nativeDetectEndOfSpeech(long handle, double quietSeconds) throws GtscribeException;

    private static native boolean nativeSpeechEnded(long handle);

    private static native String nativeFinish(long handle, boolean details) throws GtscribeException;

    private static native int nativeSettledWords(long handle);

    private static native double nativeAudioSeconds(long handle);

    private static native void nativeCancel(long handle);

    private static native void nativeFree(long handle);
}
