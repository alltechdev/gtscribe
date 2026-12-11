/* gtscribe C API.
 *
 * Audio is raw signed 16-bit little-endian PCM, 16,000 Hz, mono.
 * All functions are thread-safe. Strings are UTF-8, NUL-terminated.
 * Strings returned through `char **` must be released with gts_string_free.
 */
#ifndef GTSCRIBE_H
#define GTSCRIBE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Result codes. */
#define GTS_OK 0
#define GTS_ERR_PROTOCOL 1  /* malformed data or server rejected the session */
#define GTS_ERR_HTTP 2      /* non-200 HTTP status */
#define GTS_ERR_PROXY 3
#define GTS_ERR_TLS 4
#define GTS_ERR_IO 5        /* network failure */
#define GTS_ERR_TIMEOUT 6   /* network wait or session deadline */
#define GTS_ERR_CANCELLED 7
#define GTS_ERR_CALLBACK 8
#define GTS_ERR_ARGUMENT 9  /* NULL or invalid argument */

/* Called with each full replacement hypothesis. Replace the previous text;
 * do not append. Called from a library thread, one call at a time. The
 * pointer is valid only during the call. Keep it quick.
 * If the session then fails (for example the connection stalls before the
 * final result), the last partial was never confirmed and is not returned
 * as text; it is still what the speaker saw, so keep it on screen marked as
 * unconfirmed rather than clearing it. */
typedef void (*gts_partial_cb)(const char *text, void *user);

typedef struct gts_session gts_session;

/* Session settings. Initialise with gts_options_default(). */
typedef struct gts_options {
  /* Overall deadline in seconds; 0 = none. */
  double timeout_seconds;
  /* NULL: use HTTPS_PROXY from the environment if set.
   * "":   always connect directly.
   * else: "http://[user:pass@]host:port" of an HTTP CONNECT proxy. */
  const char *proxy;
  /* Recognition locale such as "en_GB". NULL or "" means en_US. */
  const char *locale;
  /* Request profile, NULL or "" for the built-in one. The same text as a
   * `gtscribe --profile` file: `key = value` lines, `#` starts a comment,
   * keys locale, client, os, device, model, application, settings (such as
   * "3:5 5:1 7:0"), up_path, down_path and trailing_silence (seconds; wins
   * over trailing_silence_seconds below). Keys not given keep their
   * default. Lines holding only --- separate fallback profiles, tried in
   * order when the service rejects the one before (HTTP 4xx, rejected or
   * malformed responses) before any partial was delivered; the audio is
   * replayed. A non-empty `locale` above overrides every profile's locale.
   * An invalid profile fails with GTS_ERR_ARGUMENT before any connection.
   * See docs/api-drift.md for when to use it. */
  const char *profile;
  /* Silence sent after the last audio, in seconds: a word right before the
   * end is otherwise often lost. 0 = the default (0.5); negative = none;
   * at most 30. */
  double trailing_silence_seconds;
} gts_options;

gts_options gts_options_default(void);

/* Library version, static string. */
const char *gts_version(void);

/* Recognize a complete PCM buffer. `paced` != 0 sends at recording speed.
 * The buffer may also be the contents of a WAV file (8 to 32-bit integer,
 * float, A-law or mu-law samples, any channels, 4 to 384 kHz): it is
 * converted to what the service takes. A buffer that is an MP3, Ogg, FLAC,
 * MP4 or WebM file fails with an error that says so. Sessions take raw PCM
 * only.
 * On GTS_OK, *text receives the transcript (may be empty). On failure,
 * *error (if not NULL) receives a message. */
int gts_recognize(const uint8_t *pcm, size_t len, int paced,
                  const gts_options *options, gts_partial_cb on_partial,
                  void *user, char **text, char **error);

/* As gts_recognize, but *json receives the whole result as a JSON object
 * (release with gts_string_free):
 *   {"text": "...", "confidence": 0.957, "channel": "down", "segments": [
 *     {"start_s": 0.17, "end_s": 2.69, "confidence": 0.936, "text": "...",
 *      "alternatives": [{"text": "...", "confidence": 0.864}]}]}
 * A segment is one stretch of speech between pauses, with its place in the
 * audio, the service's confidence (0 to 1) and the other readings it
 * considered. A value the service did not give is null. */
int gts_recognize_details(const uint8_t *pcm, size_t len, int paced,
                          const gts_options *options, gts_partial_cb on_partial,
                          void *user, char **json, char **error);

/* Open the next session's two connections ahead of time (TCP, proxy and
 * TLS), e.g. when the microphone button is pressed, so it sends audio at
 * once. Blocks until they are open (connect timeout 8 s). The next
 * gts_recognize or gts_session_start with the same endpoint and proxy uses
 * them if they are still open and less than 20 s old, else connects as
 * usual: never required, and an error here does not affect later sessions. */
int gts_preconnect(const gts_options *options, char **error);

/* Start a live session. Returns NULL on failure (see *error). A session may
 * last as long as needed: the service ends one after five minutes, so a
 * long session goes on in a new one at a pause, unnoticed by the caller
 * (partial results, the settled-word count, the audio position and the
 * final text cover the whole session). The same when its connections are
 * lost after results have begun: the text so far stays, and a new one
 * takes over from the audio not yet recognized. */
gts_session *gts_session_start(const gts_options *options,
                               gts_partial_cb on_partial, void *user,
                               char **error);

/* Queue PCM of any length. Blocks while the queue is full. */
int gts_session_write(gts_session *session, const uint8_t *pcm, size_t len,
                      char **error);

/* Queue PCM without blocking. *queued is set to 1, or 0 if the queue is
 * full (nothing was queued). */
int gts_session_try_write(gts_session *session, const uint8_t *pcm, size_t len,
                          int *queued, char **error);

/* Watch the audio level so the application can stop by itself: once speech
 * has been heard and `quiet_seconds` (0.2 or more; 2 is a good value) of
 * quiet follow, gts_session_speech_ended returns 1. Check it after each
 * write and then call gts_session_finish. */
int gts_session_detect_end_of_speech(gts_session *session, double quiet_seconds);
int gts_session_speech_ended(gts_session *session);

/* Normal stop: send the end marker and wait for the final transcript.
 * May be called once; the session must still be freed afterwards. */
int gts_session_finish(gts_session *session, char **text, char **error);

/* How many words at the start of the latest partial result the service
 * marks as settled: they rarely change again, the words after them often
 * do, so an application can show the two parts differently. Meant to be
 * called from the partial callback. Returns -1 for NULL. */
int gts_session_settled_words(gts_session *session);

/* How far into the audio, in seconds, the latest partial result reaches
 * (0 before the first one, -1 for NULL). Read it in the partial callback
 * and pass it to gts_live_partial_at. */
double gts_session_audio_seconds(gts_session *session);

/* As gts_session_finish, with the result as JSON (see gts_recognize_details). */
int gts_session_finish_details(gts_session *session, char **json, char **error);

/* Abort from any thread, including while another thread is in write/finish. */
void gts_session_cancel(gts_session *session);

/* Release the session. Cancels it if still running. NULL is ignored. */
void gts_session_free(gts_session *session);

/* Text formatting. None of the modes changes which words were recognized. */
#define GTS_FORMAT_SENTENCES 0 /* capitalize sentence starts and "I" */
#define GTS_FORMAT_COMMANDS 1  /* also turn spoken "comma", "new line"... into symbols */
#define GTS_FORMAT_AUTO 2      /* add punctuation automatically (English; other languages: gts_live_new_with_model) */
#define GTS_FORMAT_AUTO_GRAMMAR 3 /* GTS_FORMAT_AUTO, then certain grammar fixes; can change words */
#define GTS_FORMAT_SENTENCES_TURKISH 5 /* the same with the dotted capital of Turkish and Azerbaijani: "istanbul" becomes "İstanbul" */
#define GTS_FORMAT_SENTENCES_OTHER_LANGUAGE 4 /* capitalize sentence starts only: for text that is not English, where a word "i" is not the pronoun */

/* Format recognized text. Cheap enough to call on every partial with
 * GTS_FORMAT_SENTENCES; use GTS_FORMAT_AUTO on the final text, or
 * gts_live_* below for punctuated partials.
 * `sentence_start` != 0 if the text begins a sentence. Returns a new string
 * (release with gts_string_free) or NULL if `text` is NULL or not UTF-8. */
char *gts_format(const char *text, int mode, int sentence_start);

/* Leave out words said but not meant (English): stutters ("the the"),
 * restarts ("that you that you"), and "you know" or "I mean" as fillers.
 * Changes words, so only for those who ask for it; use on the final text,
 * after gts_format. Returns a new string (release with gts_string_free) or
 * NULL if `text` is NULL or not UTF-8. */
char *gts_clean(const char *text);

/* Punctuation for partial results that settles instead of flickering
 * (English; gts_live_new_with_model for another language). Give it every partial, then the final text; one utterance at a
 * time. A mark is shown once two words follow it and is not taken back
 * while the recognizer keeps the words around it. Words are never changed.
 * gts_live_partial and gts_live_finish calls on one gts_live must not
 * overlap; use one per session. */
typedef struct gts_live gts_live;

gts_live *gts_live_new(void);

/* The same for another language: `model` is the content of a punctuation
 * model file for it (models/punct-es.bin and the like; `len` bytes, copied),
 * `locale` the locale the session recognizes ("es_ES"). The steps that are
 * about English are left out; Spanish gets its opening question and
 * exclamation marks. Returns NULL if the model cannot be read. */
gts_live *gts_live_new_with_model(const uint8_t *model, size_t len, const char *locale);

/* Text to show for this partial result. Returns a new string (release with
 * gts_string_free), or NULL if an argument is NULL or `text` is not UTF-8. */
char *gts_live_partial(gts_live *live, const char *text);

/* Optional: the audio (the same PCM that goes to the session), so that
 * pauses in the speech help place sentence ends and commas. With
 * gts_live_partial the audio must be given as it is spoken; with
 * gts_live_partial_at it may be given at any speed, a whole recording at
 * once included. May be called from the audio thread while another thread
 * calls gts_live_partial. NULL arguments are ignored. */
void gts_live_audio(gts_live *live, const uint8_t *pcm, size_t len);

/* As gts_live_partial, for a partial result that reaches `audio_seconds`
 * into the audio (gts_session_audio_seconds, read in the partial callback):
 * pauses are then matched to the words by their place in the audio, however
 * fast the audio was sent and however late the result arrives. */
char *gts_live_partial_at(gts_live *live, const char *text, double audio_seconds);

/* Text to show for the final result (as GTS_FORMAT_AUTO); `live` is then
 * ready for the next utterance. Same return rules as gts_live_partial. */
char *gts_live_finish(gts_live *live, const char *text);

/* NULL is ignored. */
void gts_live_free(gts_live *live);

/* Release a string returned by this library. NULL is ignored. */
void gts_string_free(char *s);

#ifdef __cplusplus
}
#endif
#endif
